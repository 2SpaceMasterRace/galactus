#!/usr/bin/env bash
# Rebuild the R5 → R6 → R7 chain with pinned manifests, then lineage.
# Usage: demos/08-trace/chain.sh <out dir>   (run from the repository root)
set -euo pipefail
out=$1
bin=target/release/galactus
export GALACTUS_NO_CACHE=1
if [[ -e "$out" ]]; then
    printf 'Choose a fresh output directory: %s already exists\n' "$out" >&2
    exit 1
fi
mkdir -p "$out"
step() { # name, args...
    local name=$1
    shift
    /usr/bin/time -l "$bin" "$@" > "$out/$name.terminal.txt" 2> "$out/$name.time.txt"
    echo "$name: $(awk '/ real / {print $1}' "$out/$name.time.txt") s, rss $(awk '/maximum resident set size/ {print $1}' "$out/$name.time.txt")"
}
run() { find "$out/$1" -mindepth 1 -maxdepth 1 -type d -name 'run-*' | head -1; }
step ingest ingest data/demo/common-crawl/CC-MAIN-2024-51/*-0000[0-9].warc.wet.gz \
    data/demo/common-crawl/CC-MAIN-2024-46/*-0000[0-9].warc.wet.gz "$out/ingest"
step decontaminate decontaminate "$(run ingest)" "$out/decontaminate" --benchmark-dir data/demo/r5
step tokenize tokenize "$(run decontaminate)" "$out/tokenize" \
    --tokenizer data/demo/r7/tokenizer/tokenizer.json
step pack pack "$(run tokenize)" "$out/pack"
step lineage lineage "$(run pack)" "$out/lineage"
