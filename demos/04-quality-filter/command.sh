#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
cargo build --release --locked -p galactus-cli
exec data/demo/r4/.venv/bin/python demos/04-quality-filter/validate.py \
  --output "${1:?pass a new validation output directory}"
