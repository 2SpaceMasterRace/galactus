//! `galactus update`: check for, and install, the latest release binary.
//!
//! Standalone binaries (curl installer or manual download) update in place.
//! Cargo and Nix installs cannot replace themselves — the Nix store is
//! read-only and Cargo owns its copy — so those print the right upgrade
//! command instead.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use sha2::{Digest, Sha256};

const REPO: &str = "2SpaceMasterRace/galactus";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Clone, Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

/// Outcome shown to the user after an update check or install.
pub(crate) struct UpdateInfo {
    pub current: String,
    pub latest: String,
    pub status: String,
}

/// How this binary was installed, which decides how it can be updated.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Channel {
    Cargo,
    Nix,
    Homebrew,
    Scoop,
    Standalone,
}

pub(crate) fn channel(exe: &Path) -> Channel {
    let path = exe.to_string_lossy();
    if path.contains("/nix/store/") {
        Channel::Nix
    } else if path.contains("/.cargo/bin/") {
        Channel::Cargo
    } else if path.contains("/Cellar/") {
        Channel::Homebrew
    } else if path.contains("/scoop/apps/") {
        Channel::Scoop
    } else {
        Channel::Standalone
    }
}

/// Release asset suffix for this platform, e.g. `x86_64-unknown-linux-gnu`.
pub(crate) fn target() -> Result<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Ok("x86_64-unknown-linux-gnu"),
        ("linux", "aarch64") => Ok("aarch64-unknown-linux-gnu"),
        ("macos", "aarch64") => Ok("aarch64-apple-darwin"),
        ("windows", "x86_64") => Ok("x86_64-pc-windows-msvc"),
        (os, arch) => bail!(
            "no prebuilt binary for {os}-{arch}; update with: cargo install galactus-cli --force"
        ),
    }
}

pub(crate) fn asset_name(tag: &str, target: &str) -> String {
    if target.contains("windows") {
        format!("galactus-{tag}-{target}.zip")
    } else {
        format!("galactus-{tag}-{target}.tar.gz")
    }
}

fn select_asset<'a>(release: &'a Release, target: &str) -> Option<&'a Asset> {
    let name = asset_name(&release.tag_name, target);
    release.assets.iter().find(|asset| asset.name == name)
}

/// Compare dotted numeric versions (`v0.10.0` newer than `0.9.9`).
pub(crate) fn is_newer(current: &str, tag: &str) -> bool {
    fn parts(version: &str) -> Vec<u64> {
        version
            .trim_start_matches('v')
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|part| part.parse().ok())
            .collect()
    }
    parts(tag) > parts(current)
}

fn curl(url: &str) -> Result<Vec<u8>> {
    let output = Command::new("curl")
        .args(["-fsSL", "-A", "galactus", url])
        .output()
        .context("run curl to contact GitHub (is curl installed?)")?;
    if !output.status.success() {
        bail!(
            "download from {url} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(output.stdout)
}

fn latest_release() -> Result<Release> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let body = curl(&url).with_context(|| format!("fetch the latest release from {url}"))?;
    serde_json::from_slice(&body).context("parse the latest release from GitHub")
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Replace the running executable with `new_binary` (same directory).
fn replace_executable(exe: &Path, new_binary: &Path) -> Result<()> {
    let staging = exe.with_file_name(".galactus-update");
    fs::copy(new_binary, &staging)
        .with_context(|| format!("stage the new binary next to {}", exe.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&staging, fs::Permissions::from_mode(0o755))
            .context("make the new binary executable")?;
    }
    #[cfg(windows)]
    {
        // A running executable cannot be overwritten; move it aside first.
        let backup = exe.with_extension("old");
        let _ = fs::remove_file(&backup);
        fs::rename(exe, &backup).context("move the running binary aside")?;
        if let Err(error) = fs::rename(&staging, exe) {
            let _ = fs::rename(&backup, exe);
            return Err(error).context("install the new binary");
        }
        let _ = fs::remove_file(&backup);
    }
    #[cfg(not(windows))]
    fs::rename(&staging, exe).context("install the new binary")?;
    Ok(())
}

fn install_from(asset: &Asset, exe: &Path) -> Result<()> {
    let work = std::env::temp_dir().join(format!("galactus-update-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).with_context(|| format!("create {}", work.display()))?;
    let result = (|work: &Path| -> Result<()> {
        let archive = work.join(&asset.name);
        let bytes = curl(&asset.browser_download_url)
            .with_context(|| format!("download {}", asset.name))?;
        let digest_url = format!("{}.sha256", asset.browser_download_url);
        let sidecar = curl(&digest_url)
            .with_context(|| format!("download the checksum for {}", asset.name))?;
        let expected = String::from_utf8_lossy(&sidecar);
        let expected = expected.split_whitespace().next().unwrap_or_default();
        let actual = sha256_hex(&bytes);
        anyhow::ensure!(
            actual == expected,
            "checksum mismatch for {}: expected {expected}, got {actual}",
            asset.name
        );
        fs::write(&archive, &bytes).with_context(|| format!("write {}", archive.display()))?;
        let unpacked = work.join("unpacked");
        fs::create_dir_all(&unpacked)?;
        let mut tar = Command::new("tar");
        if asset.name.ends_with(".zip") {
            tar.args(["-xf"]).arg(&archive);
        } else {
            tar.args(["-xzf"]).arg(&archive);
        }
        let status = tar
            .arg("-C")
            .arg(&unpacked)
            .status()
            .context("run tar to unpack the release")?;
        anyhow::ensure!(status.success(), "unpacking {} failed", asset.name);
        let binary = find_binary(&unpacked)
            .with_context(|| format!("find galactus inside {}", asset.name))?;
        replace_executable(exe, &binary)
    })(&work);
    let _ = fs::remove_dir_all(&work);
    result
}

fn find_binary(dir: &Path) -> Option<PathBuf> {
    for entry in fs::read_dir(dir).ok()? {
        let path = entry.ok()?.path();
        if path.is_dir() {
            if let Some(found) = find_binary(&path) {
                return Some(found);
            }
        } else if path
            .file_name()
            .is_some_and(|name| name == "galactus" || name == "galactus.exe")
        {
            return Some(path);
        }
    }
    None
}

/// Check for the latest release and, unless `check_only`, install it.
pub(crate) fn run(check_only: bool) -> Result<UpdateInfo> {
    let current = env!("CARGO_PKG_VERSION").to_owned();
    let exe = std::env::current_exe().context("locate the running galactus binary")?;
    let release = latest_release()?;
    let latest = release.tag_name.clone();
    let info = |status: String| UpdateInfo {
        current: current.clone(),
        latest: latest.clone(),
        status,
    };
    if !is_newer(&current, &latest) {
        return Ok(info("up to date".to_owned()));
    }
    match channel(&exe) {
        Channel::Cargo => {
            return Ok(info(
                "update available: run `cargo install galactus-cli`".to_owned(),
            ));
        }
        Channel::Nix => {
            return Ok(info(
                "update available: run `nix profile upgrade galactus` (or reinstall the flake)"
                    .to_owned(),
            ));
        }
        Channel::Homebrew => {
            return Ok(info(
                "update available: run `brew upgrade galactus`".to_owned(),
            ));
        }
        Channel::Scoop => {
            return Ok(info(
                "update available: run `scoop update galactus`".to_owned(),
            ));
        }
        Channel::Standalone => {}
    }
    if check_only {
        return Ok(info("update available: run `galactus update`".to_owned()));
    }
    let target = target()?;
    let asset = select_asset(&release, target)
        .with_context(|| format!("find the {target} asset in release {latest}"))?
        .clone();
    install_from(&asset, &exe).with_context(|| format!("install galactus {latest}"))?;
    Ok(info(format!("updated to {latest}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str) -> Release {
        Release {
            tag_name: tag.to_owned(),
            assets: [
                "galactus-v0.2.0-x86_64-unknown-linux-gnu.tar.gz",
                "galactus-v0.2.0-x86_64-pc-windows-msvc.zip",
            ]
            .iter()
            .map(|name| Asset {
                name: (*name).to_owned(),
                browser_download_url: format!("https://example.invalid/{name}"),
            })
            .collect(),
        }
    }

    #[test]
    fn selects_the_platform_asset() {
        let release = release("v0.2.0");
        let linux = select_asset(&release, "x86_64-unknown-linux-gnu").unwrap();
        assert_eq!(
            linux.name,
            "galactus-v0.2.0-x86_64-unknown-linux-gnu.tar.gz"
        );
        let windows = select_asset(&release, "x86_64-pc-windows-msvc").unwrap();
        assert!(windows.name.ends_with(".zip"));
        assert!(select_asset(&release, "aarch64-apple-darwin").is_none());
    }

    #[test]
    fn compares_versions_numerically() {
        assert!(is_newer("0.1.0", "v0.2.0"));
        assert!(is_newer("0.9.9", "v0.10.0"));
        assert!(is_newer("0.1.0", "v1.0.0"));
        assert!(!is_newer("0.1.0", "v0.1.0"));
        assert!(!is_newer("0.2.0", "v0.1.0"));
    }

    #[test]
    fn detects_install_channels_from_paths() {
        assert_eq!(
            channel(Path::new("/home/u/.cargo/bin/galactus")),
            Channel::Cargo
        );
        assert_eq!(
            channel(Path::new("/nix/store/abc-galactus-0.1.0/bin/galactus")),
            Channel::Nix
        );
        assert_eq!(
            channel(Path::new(
                "/opt/homebrew/Cellar/galactus/0.1.1/bin/galactus"
            )),
            Channel::Homebrew
        );
        assert_eq!(
            channel(Path::new(
                "/home/u/scoop/apps/galactus/current/galactus.exe"
            )),
            Channel::Scoop
        );
        assert_eq!(
            channel(Path::new("/home/u/.local/bin/galactus")),
            Channel::Standalone
        );
    }
}
