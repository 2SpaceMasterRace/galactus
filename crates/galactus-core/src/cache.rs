//! Content-addressed cache of completed stage runs, plus an invocation history.
//!
//! A stage result is keyed by everything that can change the result: the stage
//! and its semantics version, a checksum of the input, and the normalized
//! options. Options that cannot change the result (read batch size, worker
//! threads, memory budget) are excluded, so equivalent invocations share an
//! entry. A hit is served only after every stored file's SHA-256 verifies;
//! anything unverifiable is a miss and is recomputed.
//!
//! Entries live under `$GALACTUS_CACHE_DIR`, else `$XDG_CACHE_HOME/galactus`,
//! else `~/.cache/galactus`, as one directory per key holding hardlinks to the
//! run's files plus a `cache.json` sidecar. Hardlinking keeps the cache almost
//! free when it shares a filesystem with the run; copies are the fallback.
//! Set `GALACTUS_NO_CACHE` (any value except `0`) to disable the cache.
//!
//! Every completed invocation appends one line to `history.jsonl`: timestamp,
//! stage, key, hit or miss, input, output, elapsed seconds, and working
//! directory. Failed runs are not recorded and never cached; only a published
//! run (one with a manifest) can be stored. Entries are evicted by
//! [`cache_prune`], least frequently and recently used first.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// One cached run, as reported by [`cache_list`].
#[derive(Clone, Debug, Serialize)]
pub struct CacheInfo {
    /// Content-addressed cache key.
    pub key: String,
    /// Stage that produced the run (`ingest`, `exact`, `bloom`, ...).
    pub stage: String,
    /// Directory holding the cached files.
    pub path: PathBuf,
    /// Times this entry was served.
    pub hits: u64,
    /// Unix seconds of the last store or hit.
    pub last_used_unix: u64,
    /// Sum of the stored files' sizes, in bytes.
    pub size_bytes: u64,
}

#[derive(Serialize, Deserialize)]
struct EntryMeta {
    key: String,
    stage: String,
    created_unix: u64,
    last_used_unix: u64,
    hits: u64,
    files: BTreeMap<String, String>,
    size_bytes: u64,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

static DISABLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Disable the cache for this process, as `--no-cache` does.
pub fn disable() {
    DISABLED.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Cache root directory, or `None` when caching is disabled.
pub(crate) fn root() -> Option<PathBuf> {
    if DISABLED.load(std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    match std::env::var("GALACTUS_NO_CACHE") {
        Ok(value) if value != "0" => return None,
        _ => {}
    }
    if let Ok(dir) = std::env::var("GALACTUS_CACHE_DIR")
        && !dir.is_empty()
    {
        return Some(PathBuf::from(dir));
    }
    if let Ok(xdg) = std::env::var("XDG_CACHE_HOME")
        && !xdg.is_empty()
    {
        return Some(PathBuf::from(xdg).join("galactus"));
    }
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache").join("galactus"))
}

/// SHA-256 over length-prefixed parts, so part boundaries cannot collide.
pub(crate) fn fingerprint(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part.as_bytes());
    }
    hex(&hasher.finalize())
}

/// Streaming SHA-256 of one file.
pub(crate) fn sha256_file(path: &Path) -> Result<String> {
    let mut file = File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .with_context(|| format!("read {}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex(&hasher.finalize()))
}

/// Identity of a completed run's documents and provenance.
pub(crate) fn documents_fingerprint(run: &Path) -> Result<String> {
    run_fingerprint(run, &run.join("documents.parquet"))
}

/// A hit publishes the original manifest, including its input path. Include
/// that path and its manifest so equal payloads cannot substitute a chain.
pub(crate) fn run_fingerprint(run: &Path, artifact: &Path) -> Result<String> {
    let path = run.as_os_str().as_encoded_bytes();
    let path_digest = hex(&Sha256::digest(path));
    let manifest = sha256_file(&run.join("manifest.json"))?;
    let payload = sha256_file(artifact)?;
    Ok(fingerprint(&[&path_digest, &manifest, &payload]))
}

fn hex(digest: &[u8]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A verified cache hit: the entry directory and its `stats.json` text.
pub(crate) struct Hit {
    pub path: PathBuf,
    pub stats_json: String,
}

/// Look up `key`, verifying every stored file's checksum. Any failure is a miss.
pub(crate) fn lookup(root: &Path, key: &str) -> Option<Hit> {
    let dir = root.join(key);
    let meta: EntryMeta = serde_json::from_slice(&fs::read(dir.join("cache.json")).ok()?).ok()?;
    if meta.key != key || meta.files.is_empty() {
        return None;
    }
    for (name, expected) in &meta.files {
        if sha256_file(&dir.join(name)).ok().as_ref() != Some(expected) {
            return None;
        }
    }
    let stats_json = fs::read_to_string(dir.join("stats.json")).ok()?;
    // Refresh frecency bookkeeping; a failed rewrite does not void the hit.
    let mut meta = meta;
    meta.hits += 1;
    meta.last_used_unix = unix_now();
    let _ = write_meta(&dir, &meta);
    Some(Hit {
        path: dir,
        stats_json,
    })
}

/// A verified hit with its stats decoded, or `None` to compute.
pub(crate) fn hit_as<T: serde::de::DeserializeOwned>(
    root: &Path,
    key: &str,
) -> Option<(PathBuf, T)> {
    let hit = lookup(root, key)?;
    let stats = serde_json::from_str(&hit.stats_json).ok()?;
    Some((hit.path, stats))
}

/// Canonical JSON of a stage's options minus keys that cannot change the
/// result (batch size, threads, memory budget), for use in a cache key.
pub(crate) fn canonical_options<T: Serialize>(options: &T, exclude: &[&str]) -> String {
    let mut value = serde_json::to_value(options).unwrap_or(serde_json::Value::Null);
    if let serde_json::Value::Object(map) = &mut value {
        for key in exclude {
            map.remove(*key);
        }
    }
    value.to_string()
}

fn write_meta(dir: &Path, meta: &EntryMeta) -> Result<()> {
    let tmp = dir.join("cache.json.tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(meta)?)
        .with_context(|| format!("write {}", tmp.display()))?;
    fs::rename(&tmp, dir.join("cache.json")).with_context(|| format!("publish {}", dir.display()))
}

fn link_or_copy(from: &Path, to: &Path) -> Result<()> {
    fs::hard_link(from, to)
        .or_else(|_| fs::copy(from, to).map(|_| ()))
        .with_context(|| format!("store {} into the cache", from.display()))
}

/// Store a completed run under `key`, replacing any previous entry.
pub(crate) fn store(root: &Path, key: &str, stage: &str, run: &Path) -> Result<()> {
    let mut files = BTreeMap::new();
    let mut size_bytes = 0u64;
    for entry in fs::read_dir(run).with_context(|| format!("read {}", run.display()))? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        if !path.is_file() || name == "events.jsonl" {
            continue;
        }
        files.insert(name, sha256_file(&path)?);
        size_bytes += fs::metadata(&path)?.len();
    }
    ensure_stored(run, &files)?;
    let dir = root.join(key);
    if dir.exists() {
        fs::remove_dir_all(&dir)
            .with_context(|| format!("replace cache entry {}", dir.display()))?;
    }
    fs::create_dir_all(&dir).with_context(|| format!("create cache entry {}", dir.display()))?;
    for name in files.keys() {
        link_or_copy(&run.join(name), &dir.join(name))?;
    }
    let now = unix_now();
    write_meta(
        &dir,
        &EntryMeta {
            key: key.to_owned(),
            stage: stage.to_owned(),
            created_unix: now,
            last_used_unix: now,
            hits: 0,
            files,
            size_bytes,
        },
    )
}

fn ensure_stored(_run: &Path, files: &BTreeMap<String, String>) -> Result<()> {
    anyhow::ensure!(
        files.contains_key("manifest.json"),
        "refusing to cache an unpublished run"
    );
    anyhow::ensure!(
        files.contains_key("stats.json"),
        "refusing to cache a run without stats"
    );
    Ok(())
}

/// Copy a cache entry's files into `dest` (used by single-file ingest, whose
/// caller names the exact output directory).
pub(crate) fn materialize(entry: &Path, dest: &Path) -> Result<()> {
    fs::create_dir(dest).with_context(|| format!("create new run directory {}", dest.display()))?;
    for item in fs::read_dir(entry)? {
        let item = item?;
        let name = item.file_name();
        if name == "cache.json" {
            continue;
        }
        link_or_copy(&item.path(), &dest.join(name))?;
    }
    Ok(())
}

/// Append one invocation record to `history.jsonl`. Best effort by design:
/// history is an index for humans, never on the correctness path.
pub(crate) fn record(
    root: &Path,
    stage: &str,
    key: &str,
    hit: bool,
    input: &str,
    output: &Path,
    elapsed: f64,
) {
    let _ = fs::create_dir_all(root);
    let line = serde_json::json!({
        "unix": unix_now(),
        "stage": stage,
        "key": key,
        "hit": hit,
        "input": input,
        "output": output.display().to_string(),
        "elapsed_seconds": elapsed,
        "cwd": std::env::current_dir().map_or_else(|_| String::new(), |p| p.display().to_string()),
    });
    if let Ok(mut file) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join("history.jsonl"))
    {
        let _ = writeln!(file, "{line}");
    }
}

fn entries(root: &Path) -> Vec<(PathBuf, EntryMeta)> {
    let Ok(dirs) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for dir in dirs.flatten() {
        let path = dir.path();
        if path.is_dir()
            && let Ok(meta) = serde_json::from_slice::<EntryMeta>(
                &fs::read(path.join("cache.json")).unwrap_or_default(),
            )
        {
            out.push((path, meta));
        }
    }
    out
}

/// List cache entries, most recently used last.
pub fn cache_list() -> Result<Vec<CacheInfo>> {
    let Some(root) = root() else {
        return Ok(Vec::new());
    };
    let mut list: Vec<_> = entries(&root)
        .into_iter()
        .map(|(path, meta)| CacheInfo {
            key: meta.key,
            stage: meta.stage,
            path,
            hits: meta.hits,
            last_used_unix: meta.last_used_unix,
            size_bytes: meta.size_bytes,
        })
        .collect();
    list.sort_by_key(|e| e.last_used_unix);
    Ok(list)
}

/// Evict least frequently/recently used entries until the cache fits in
/// `max_bytes`. Returns the number of entries removed.
pub fn cache_prune(max_bytes: u64) -> Result<usize> {
    let Some(root) = root() else {
        return Ok(0);
    };
    let mut entries = entries(&root);
    let mut total: u64 = entries.iter().map(|(_, m)| m.size_bytes).sum();
    entries.sort_by_key(|(_, m)| (m.hits, m.last_used_unix));
    let mut removed = 0;
    for (path, meta) in &entries {
        if total <= max_bytes {
            break;
        }
        fs::remove_dir_all(path).with_context(|| format!("evict {}", path.display()))?;
        total -= meta.size_bytes;
        removed += 1;
    }
    Ok(removed)
}
