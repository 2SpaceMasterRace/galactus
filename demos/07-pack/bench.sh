#!/usr/bin/env bash
# R7 measurements: 4 strategies x 3 runs, then invariance runs on real data.
# Usage: bench.sh <repo> <encoded run> <out dir>
set -euo pipefail
repo=$1
input=$2
out=$3
bin=$repo/target/release/galactus
mkdir -p "$out"
results=$out/runs.jsonl
: > "$results"

measure() { # name, extra args...
    local name=$1
    shift
    local dest=$out/$name
    rm -rf "$dest"
    mkdir -p "$dest"
    /usr/bin/time -l "$bin" pack "$input" "$dest" --no-cache "$@" > "$dest.terminal.txt" 2> "$dest.time.txt"
    local run
    run=$(find "$dest" -mindepth 1 -maxdepth 1 -type d | head -1)
    local rss
    rss=$(awk '/maximum resident set size/ {print $1}' "$dest.time.txt")
    local footprint
    footprint=$(awk '/peak memory footprint/ {print $1}' "$dest.time.txt")
    local real
    real=$(awk '/ real / {print $1}' "$dest.time.txt")
    local seq_sha spans_sha
    seq_sha=$(shasum -a 256 "$run/sequences.parquet" | cut -c1-16)
    spans_sha=$(shasum -a 256 "$run/spans.parquet" | cut -c1-16)
    python3 -I -c '
import json, sys
name, stats_path, rss, footprint, real, seq_sha, spans_sha, results = sys.argv[1:]
stats = json.load(open(stats_path))
row = dict(name=name, max_rss=int(rss), peak_footprint=int(footprint), wall=float(real),
           sequences_sha=seq_sha, spans_sha=spans_sha, **stats)
open(results, "a").write(json.dumps(row) + "\n")
' "$name" "$run/stats.json" "$rss" "$footprint" "$real" "$seq_sha" "$spans_sha" "$results"
    echo "$name done: ${real}s rss=$rss"
}

for strategy in best-fit bfd ffd chunk; do
    for rep in 1 2 3; do
        measure "$strategy-$rep" --strategy "$strategy"
        # Keep the first run of each strategy for inspection; drop the rest.
        if [[ $rep != 1 ]]; then rm -rf "$out/$strategy-$rep"; fi
    done
done
measure best-fit-threads-1 --threads 1
measure best-fit-memory-128 --memory-mib 128
measure best-fit-batch-1024 --batch-rows 1024
rm -rf "$out/best-fit-threads-1" "$out/best-fit-memory-128" "$out/best-fit-batch-1024"
echo all done
