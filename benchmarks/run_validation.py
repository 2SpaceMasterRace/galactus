"""Sequential real-toolkit validation in pinned environments and network namespaces.

This is a local validation fallback, not the spec's Docker image benchmark.
Install the recorded requirements into .bench-envs before running this script.
"""

import argparse
import hashlib
import json
import os
import platform
import shutil
import subprocess
import sys
from pathlib import Path
from typing import cast

__all__: list[str] = []


def _packages(python: Path) -> dict[str, str]:
    command = [
        str(python),
        "-c",
        'import importlib.metadata,json; print(json.dumps({d.metadata["Name"]:d.version for d in importlib.metadata.distributions()}))',
    ]
    return cast(
        "dict[str, str]", json.loads(subprocess.check_output(command, text=True))
    )


def _main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--repeats", type=int, default=7)
    parser.add_argument("--count", type=int, default=10000)
    args = parser.parse_args()
    if args.count < 1 or args.repeats < 1:
        raise SystemExit("count and repeats must be positive")
    if (
        sys.platform != "linux"
        or shutil.which("unshare") is None
        or shutil.which("taskset") is None
    ):
        raise SystemExit(
            "This validation runner requires Linux unshare and taskset; use run_containers.py elsewhere"
        )
    root = Path(__file__).resolve().parent.parent
    destination = root / "benchmarks/results/validation"
    destination.mkdir(parents=True, exist_ok=True)
    inputs = {
        "empty": [],
        "edges": [
            "",
            "a",
            "0",
            "A Z",
            "123 456",
            "x" * 10000,
            "repeat text",
            "repeat text",
        ],
        "main": [
            ""
            if i % 7 == 0
            else (
                "A"
                if i % 11 == 0
                else " ".join(["benchmark", str(i), "sample", "data"] * (1 + i % 32))
            )
            for i in range(args.count)
        ],
    }
    for name, texts in inputs.items():
        (destination / f"{name}.jsonl").write_text(
            "".join(
                json.dumps({"id": str(i), "text": t}) + "\n"
                for i, t in enumerate(texts)
            )
        )
    cpu = min(os.sched_getaffinity(0))
    reports = []
    for engine in (
        "galactus-reference",
        "datatrove",
        "dolma",
        "data-juicer",
        "nemo-curator",
    ):
        python = root / (
            ".venv/bin/python"
            if engine == "galactus-reference"
            else f".bench-envs/{engine}/bin/python"
        )
        before = _packages(python)
        (destination / f"{engine}.requirements.txt").write_text(
            "".join(
                f"{name}=={version}\n"
                for name, version in sorted(before.items(), key=lambda x: x[0].lower())
            )
        )
        for fixture, fixture_rows in inputs.items():
            env = dict(
                os.environ,
                OMP_NUM_THREADS="1",
                OPENBLAS_NUM_THREADS="1",
                MKL_NUM_THREADS="1",
                NUMEXPR_NUM_THREADS="1",
                TOKENIZERS_PARALLELISM="false",
                HF_HUB_OFFLINE="1",
                HF_DATASETS_OFFLINE="1",
                PYTHONPATH=str(root / "python")
                if engine == "galactus-reference"
                else "",
                GALACTUS_BENCH_ISOLATION="separate venv; Linux user/network namespace; one CPU affinity; no Docker image",
            )
            command = [
                "unshare",
                "--user",
                "--map-root-user",
                "--net",
                "taskset",
                "--cpu-list",
                str(cpu),
                str(python),
                str(root / "benchmarks/worker.py"),
                engine,
                str(destination / f"{fixture}.jsonl"),
                "--repeats",
                str(args.repeats),
                "--warmup",
                "1",
            ]
            completed = subprocess.run(
                command,
                capture_output=True,
                text=True,
                env=env,
                timeout=180,
                check=False,
            )
            (destination / f"{engine}.{fixture}.stderr.log").write_text(
                completed.stderr
            )
            (destination / f"{engine}.{fixture}.stdout.log").write_text(
                completed.stdout
            )
            report: dict[str, object] = {
                "engine": engine,
                "fixture": fixture,
                "returncode": completed.returncode,
                "status": "failed",
            }
            if completed.returncode == 0:
                report.update(json.loads(completed.stdout.splitlines()[-1]))
                report["status"] = "passed"
                data = fixture_rows
                expected_hash = hashlib.sha256(bytes(bool(t) for t in data)).hexdigest()
                if report["output_sha256"] != expected_hash or report[
                    "input_documents"
                ] != len(data):
                    raise RuntimeError(f"{engine} cross-engine oracle check failed")
            (destination / f"{engine}.{fixture}.json").write_text(
                json.dumps(report, indent=2) + "\n"
            )
            reports.append(report)
        if _packages(python) != before:
            raise RuntimeError(
                f"{engine} installed packages during measurement; preinstall and repeat"
            )
    summary = {
        "operation": "nonempty ASCII document filtering only",
        "repeats": args.repeats,
        "cpu_affinity": [cpu],
        "platform": platform.platform(),
        "cpu_model": next(
            (
                line.split(":", 1)[1].strip()
                for line in Path("/proc/cpuinfo").read_text().splitlines()
                if line.startswith("model name")
            ),
            "unknown",
        ),
        "isolation": "venvs + Linux network namespaces; Docker unavailable",
        "limitations": [
            "Not full pipelines, deduplication, tokenization, packing or native Rust performance",
            "Imports and setup excluded from timing; process peak RSS includes imports",
            "No Docker image digest or cgroup memory limit; environments frozen by version",
            "Galactus uses Python 3.15; competitors use Python 3.11",
            "Adapters perform different amounts of scoring work despite equal keep/drop semantics",
        ],
        "results": reports,
    }
    (destination / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    failed = [r for r in reports if r["status"] != "passed"]
    if failed:
        raise SystemExit(
            f"{len(failed)} validation cases failed; see individual reports"
        )


if __name__ == "__main__":
    _main()
