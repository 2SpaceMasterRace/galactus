"""Measure cold/warm indexed lookup on APFS and repeated lineage builds."""

import argparse
import ctypes
import json
import math
import os
import random
import shutil
import subprocess
import tempfile
from pathlib import Path


def manifest(run):
    """Read a run's commit manifest."""
    return json.loads((run / "manifest.json").read_text())


def percentiles(values):
    """Return nearest-rank p50 and p99."""
    ordered = sorted(values)
    return {f"p{p}": ordered[math.ceil(len(ordered) * p / 100) - 1] for p in (50, 99)}


def lookup(binary, lineage, out, count):
    """Time paired lookups on newly cloned and previously read sidecars."""
    # APFS clonefile creates separate file identities without reading the
    # Parquet data into the page cache. Fail instead of falling back to copying.
    clonefile = ctypes.CDLL(None, use_errno=True).clonefile
    clonefile.argtypes = [ctypes.c_char_p, ctypes.c_char_p, ctypes.c_int]
    clonefile.restype = ctypes.c_int
    pack = Path(manifest(lineage)["chain"][-1]["path"])
    sample = random.Random(8).sample(range(manifest(pack)["rows"]), count)
    cold, warm = [], []
    for seq in sample:
        with tempfile.TemporaryDirectory(dir=out) as directory:
            copy = Path(directory)
            for name in ("lineage.parquet", "spans.parquet"):
                if clonefile(os.fsencode(lineage / name), os.fsencode(copy / name), 0):
                    err = ctypes.get_errno()
                    raise OSError(err, os.strerror(err), copy / name)
            shutil.copyfile(lineage / "manifest.json", copy / "manifest.json")
            command = [binary, "trace", copy, str(seq), "--json", "--preview", "0"]
            cold.append(json.loads(subprocess.check_output(command))["io"])
            warm.append(json.loads(subprocess.check_output(command))["io"])
    print(
        json.dumps(
            {
                "lookup_sequences": count,
                "seed": 8,
                "cold_ms": percentiles([row["seconds"] * 1000 for row in cold]),
                "warm_ms": percentiles([row["seconds"] * 1000 for row in warm]),
                "parquet_bytes": percentiles([row["parquet_bytes"] for row in warm]),
                "parquet_reads": percentiles([row["reads"] for row in warm]),
            }
        ),
        flush=True,
    )


def rebuild(binary, lineage, out):
    """Rebuild lineage in three fresh directories and compare sidecar digests."""
    pack = Path(manifest(lineage)["chain"][-1]["path"])
    sidecars = ("lineage.parquet", "spans.parquet")
    for i in range(3):
        dest = Path(tempfile.mkdtemp(prefix=f"rebuild-{i + 1}-", dir=out))
        result = subprocess.run(
            ["/usr/bin/time", "-l", binary, "lineage", pack, dest, "--no-cache"],
            capture_output=True,
            text=True,
            check=True,
        )
        (dest / "terminal.txt").write_text(result.stdout)
        (dest / "time.txt").write_text(result.stderr)
        [run] = dest.glob("run-*")
        files = manifest(run)["files"]
        expected_files = manifest(lineage)["files"]
        if any(files[name] != expected_files[name] for name in sidecars):
            raise ValueError(f"rebuild {i + 1} changed the sidecar checksums: {files}")
        wall_seconds = float(result.stderr.split()[0])
        peak_rss = next(
            int(line.split()[0])
            for line in result.stderr.splitlines()
            if "maximum resident set size" in line
        )
        stats = json.loads((run / "stats.json").read_text())
        print(
            json.dumps(
                {
                    "rebuild": i + 1,
                    "wall_seconds": wall_seconds,
                    "peak_rss_bytes": peak_rss,
                    "verify_seconds": stats["verify_seconds"],
                    "build_seconds": stats["build_seconds"],
                    "write_seconds": stats["write_seconds"],
                    "files": {name: files[name] for name in sidecars},
                }
            ),
            flush=True,
        )


def main():
    """Measure lookup latency and repeat lineage builds."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("lineage", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=Path("target/release/galactus"))
    parser.add_argument("--lookups", type=int, default=200)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    lookup(args.binary, args.lineage, args.out, args.lookups)
    rebuild(args.binary, args.lineage, args.out)


if __name__ == "__main__":
    main()
