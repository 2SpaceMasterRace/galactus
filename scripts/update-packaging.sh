#!/usr/bin/env bash
# Regenerate the Homebrew formula and Scoop manifest for a release tag and
# push them to 2SpaceMasterRace/homebrew-galactus and
# 2SpaceMasterRace/scoop-bucket.
#
# Usage: scripts/update-packaging.sh vX.Y.Z
# Env:   GH_TOKEN (contents:write on both packaging repos),
#        PACKAGING_DRY_RUN=1 to print the generated files instead of pushing.
set -euo pipefail

tag="${1:?usage: update-packaging.sh vX.Y.Z}"
version="${tag#v}"
repo="${GALACTUS_REPO:-2SpaceMasterRace/galactus}"

digest() {
    gh release view "$tag" --repo "$repo" --json assets \
        --jq ".assets[] | select(.name == \"$1\") | .digest" | sed 's/^sha256://'
}

mac_arm_sha=$(digest "galactus-$tag-aarch64-apple-darwin.tar.gz")
linux_x86_sha=$(digest "galactus-$tag-x86_64-unknown-linux-gnu.tar.gz")
linux_arm_sha=$(digest "galactus-$tag-aarch64-unknown-linux-gnu.tar.gz")
windows_sha=$(digest "galactus-$tag-x86_64-pc-windows-msvc.zip")
for pair in "macOS arm64:$mac_arm_sha" "Linux x86_64:$linux_x86_sha" "Linux arm64:$linux_arm_sha" "Windows:$windows_sha"; do
    [[ "${pair#*:}" =~ ^[0-9a-f]{64}$ ]] || { echo "::error::missing digest for ${pair%%:*} in $tag" >&2; exit 1; }
done

base="https://github.com/$repo/releases/download/$tag"
formula=$(cat <<EOF
class Galactus < Formula
  desc "Clean, filter, deduplicate, and pack text data at very large scale"
  homepage "https://github.com/$repo"
  version "$version"
  license "MIT"

  on_macos do
    on_arm do
      url "$base/galactus-$tag-aarch64-apple-darwin.tar.gz"
      sha256 "$mac_arm_sha"
    end
  end

  on_linux do
    on_intel do
      url "$base/galactus-$tag-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "$linux_x86_sha"
    end

    on_arm do
      url "$base/galactus-$tag-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "$linux_arm_sha"
    end
  end

  def install
    bin.install "galactus"
  end

  test do
    assert_match "galactus", shell_output("#{bin}/galactus --help")
  end
end
EOF
)

manifest=$(cat <<EOF
{
    "version": "$version",
    "description": "Clean, filter, deduplicate, and pack text data at very large scale",
    "homepage": "https://github.com/$repo",
    "license": "MIT",
    "architecture": {
        "64bit": {
            "url": "$base/galactus-$tag-x86_64-pc-windows-msvc.zip",
            "hash": "$windows_sha"
        }
    },
    "bin": "galactus.exe",
    "checkver": {
        "github": "https://github.com/$repo"
    },
    "autoupdate": {
        "architecture": {
            "64bit": {
                "url": "https://github.com/$repo/releases/download/v\$version/galactus-v\$version-x86_64-pc-windows-msvc.zip"
            }
        },
        "hash": {
            "url": "\$baseurl/galactus-v\$version-x86_64-pc-windows-msvc.zip.sha256"
        }
    }
}
EOF
)

if [[ "${PACKAGING_DRY_RUN:-}" == "1" ]]; then
    echo "--- Formula/galactus.rb ---"
    echo "$formula"
    echo "--- bucket/galactus.json ---"
    echo "$manifest"
    exit 0
fi

push_file() {
    local repo_name="$1" path="$2" content="$3" message="$4"
    local encoded sha
    encoded=$(printf '%s\n' "$content" | base64 -w0)
    sha=$(gh api "repos/$repo_name/contents/$path" --jq '.sha' 2>/dev/null || true)
    if [[ -n "$sha" ]]; then
        gh api -X PUT "repos/$repo_name/contents/$path" \
            -f message="$message" -f content="$encoded" -f sha="$sha" >/dev/null
    else
        gh api -X POST "repos/$repo_name/contents/$path" \
            -f message="$message" -f content="$encoded" >/dev/null
    fi
    echo "updated $repo_name/$path"
}

push_file "2SpaceMasterRace/homebrew-galactus" "Formula/galactus.rb" "$formula" "galactus $tag"
push_file "2SpaceMasterRace/scoop-bucket" "bucket/galactus.json" "$manifest" "galactus $tag"
