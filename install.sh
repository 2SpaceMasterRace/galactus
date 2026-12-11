#!/bin/sh
# Install the latest galactus release binary.
#
#   curl --proto '=https' --tlsv1.2 -sSf https://github.com/2SpaceMasterRace/galactus/releases/latest/download/install.sh | sh
#
# Overrides: GALACTUS_VERSION (a release tag such as v0.2.0),
# GALACTUS_INSTALL_DIR (default ~/.local/bin).
set -eu

REPO="${GALACTUS_REPO:-2SpaceMasterRace/galactus}"
INSTALL_DIR="${GALACTUS_INSTALL_DIR:-$HOME/.local/bin}"

fail() {
    echo "error: $*" >&2
    exit 1
}

command -v curl >/dev/null 2>&1 || fail "curl is required"
command -v tar >/dev/null 2>&1 || fail "tar is required"

os=$(uname -s)
arch=$(uname -m)
case "$os-$arch" in
    Linux-x86_64) target="x86_64-unknown-linux-gnu" ;;
    Linux-aarch64 | Linux-arm64) target="aarch64-unknown-linux-gnu" ;;
    Darwin-x86_64) fail "no prebuilt binary for macOS x86_64; install with: cargo install galactus-cli" ;;
    Darwin-arm64) target="aarch64-apple-darwin" ;;
    MINGW*-x86_64 | MSYS*-x86_64 | CYGWIN*-x86_64) target="x86_64-pc-windows-msvc" ;;
    *) fail "no prebuilt binary for $os-$arch; install with: cargo install galactus-cli" ;;
esac

version="${GALACTUS_VERSION:-}"
if [ -z "$version" ]; then
    version=$(curl -fsSL "https://api.github.com/repos/$REPO/releases/latest" \
        | sed -n 's/.*"tag_name": *"\([^"]*\)".*/\1/p' | head -n 1)
    [ -n "$version" ] || fail "could not determine the latest release tag"
fi

case "$target" in
    *windows*) asset="galactus-$version-$target.zip" ;;
    *) asset="galactus-$version-$target.tar.gz" ;;
esac
base="https://github.com/$REPO/releases/download/$version"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT INT TERM

echo "Downloading $asset ($version) ..."
curl -fsSL -o "$work/$asset" "$base/$asset"
curl -fsSL -o "$work/$asset.sha256" "$base/$asset.sha256"

expected=$(awk '{print $1}' "$work/$asset.sha256")
if command -v sha256sum >/dev/null 2>&1; then
    actual=$(sha256sum "$work/$asset" | awk '{print $1}')
elif command -v shasum >/dev/null 2>&1; then
    actual=$(shasum -a 256 "$work/$asset" | awk '{print $1}')
else
    fail "sha256sum or shasum is required to verify the download"
fi
[ "$actual" = "$expected" ] || fail "checksum mismatch: expected $expected, got $actual"

mkdir -p "$work/unpacked"
case "$asset" in
    *.zip) tar -xf "$work/$asset" -C "$work/unpacked" || { command -v unzip >/dev/null 2>&1 || fail "unzip is required for .$asset"; unzip -q "$work/$asset" -d "$work/unpacked"; } ;;
    *) tar -xzf "$work/$asset" -C "$work/unpacked" ;;
esac

binary=$(find "$work/unpacked" -name 'galactus' -o -name 'galactus.exe' | head -n 1)
[ -n "$binary" ] || fail "the archive does not contain a galactus binary"

mkdir -p "$INSTALL_DIR"
install -m 755 "$binary" "$INSTALL_DIR/galactus"
echo "Installed galactus $version to $INSTALL_DIR/galactus"
case ":$PATH:" in
    *":$INSTALL_DIR:"*) ;;
    *) echo "Add $INSTALL_DIR to your PATH to run galactus:"; echo "  export PATH=\"$INSTALL_DIR:\$PATH\"" ;;
esac
