"""Run already-built, independently pinned toolkit images and preserve failures."""

import argparse
import json
import shutil
import subprocess
from pathlib import Path

__all__: list[str] = []


def _main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "images",
        type=Path,
        help="JSON object: toolkit name -> locally built image digest",
    )
    parser.add_argument("--count", type=int, default=10000)
    parser.add_argument("--repeats", type=int, default=5)
    args = parser.parse_args()
    if shutil.which("docker") is None:
        raise SystemExit("Docker is unavailable; no external benchmark was executed")
    if args.count < 0 or args.repeats < 1:
        raise SystemExit("count must be nonnegative and repeats positive")
    destination = Path("benchmarks/results")
    destination.mkdir(parents=True, exist_ok=True)
    fixture = destination / "input.jsonl"
    with fixture.open("w") as stream:
        for i in range(args.count):
            text = "" if i % 7 == 0 else f"reproducible document number {i} with data"
            stream.write(json.dumps({"id": str(i), "text": text}) + "\n")
    images = json.loads(args.images.read_text())
    expected_hash = None
    for engine in ("datatrove", "dolma", "data-juicer", "nemo-curator"):
        image = images[engine]
        if not isinstance(image, str) or not image.startswith("sha256:"):
            raise SystemExit("use immutable local image IDs from docker image inspect")
        command = [
            "docker",
            "run",
            "--rm",
            "--network=none",
            "--cpus=1",
            "--memory=4g",
            "-v",
            f"{fixture.resolve()}:/data/input.jsonl:ro",
            image,
            engine,
            "/data/input.jsonl",
            "--repeats",
            str(args.repeats),
        ]
        result = subprocess.run(command, capture_output=True, text=True, check=False)
        (destination / f"{engine}.stderr.txt").write_text(result.stderr)
        if result.returncode:
            (destination / f"{engine}.json").write_text(
                json.dumps({"status": "failed", "returncode": result.returncode})
            )
            continue
        # Toolkit logs may precede the worker's final JSON line.
        report = json.loads(result.stdout.splitlines()[-1])
        report["image_digest"] = image
        if expected_hash is None:
            expected_hash = report["output_sha256"]
        if report["output_sha256"] != expected_hash:
            raise SystemExit(
                "cross-engine correctness mismatch; do not compare throughput"
            )
        (destination / f"{engine}.json").write_text(json.dumps(report, indent=2))


if __name__ == "__main__":
    _main()
