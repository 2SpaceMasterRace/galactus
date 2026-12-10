import hashlib
import json
import os
import subprocess
import sys
from pathlib import Path


def run_worker(path, *args):
    return subprocess.run(
        [
            sys.executable,
            "benchmarks/worker.py",
            "galactus-reference",
            str(path),
            "--repeats",
            "2",
            *args,
        ],
        env=dict(os.environ, PYTHONPATH=str(Path("python").resolve())),
        text=True,
        capture_output=True,
        check=False,
    )


def test_worker_rejects_out_of_domain_data(tmp_path):
    path = tmp_path / "invalid.jsonl"
    path.write_text(json.dumps({"text": "two  spaces"}) + "\n")
    result = run_worker(path)
    assert result.returncode != 0
    assert "single-space-separated ASCII" in result.stderr
    assert not result.stdout


def test_worker_checks_actual_outputs_and_empty_input(tmp_path):
    path = tmp_path / "input.jsonl"
    path.write_text(
        "".join(json.dumps({"text": text}) + "\n" for text in ["", "a", "0"])
    )
    result = run_worker(path)
    assert result.returncode == 0, result.stderr
    report = json.loads(result.stdout)
    assert (
        report["output_sha256"]
        == hashlib.sha256(bytes([False, True, True])).hexdigest()
    )
    assert report["correctness"] == "exact verified"
    assert report["output_documents"] == 2
    assert report["decisions_checked_per_repeat"] == 3
    assert len(report["runtime_seconds"]) == 2
    path.write_text("")
    report = json.loads(run_worker(path).stdout)
    assert report["input_documents"] == 0
    assert report["output_documents"] == 0
