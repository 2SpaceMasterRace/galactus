"""Run a focused mutation check in a temporary layout supported by mutmut.

Mutmut recognizes root/src/source import roots, but not the mandated python/ root.
Copying the code into a temporary conventional layout preserves the project layout
and prevents the misleading all-no-tests result caused by the import-path mismatch.
"""

import os
import shutil
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory


def main() -> None:
    """Check the BPE merge primitive; this is a focused check, not full mutation coverage."""
    root = Path.cwd()
    with TemporaryDirectory(prefix="galactus-mutation-") as directory:
        workspace = Path(directory)
        shutil.copytree(
            root / "python/galactus",
            workspace / "galactus",
            ignore=shutil.ignore_patterns("__pycache__"),
        )
        shutil.copytree(
            root / "tests",
            workspace / "tests",
            ignore=shutil.ignore_patterns("__pycache__"),
        )
        config = (
            (root / "pyproject.toml")
            .read_text()
            .replace('pythonpath = ["python"]\n', "")
        )
        config = config.replace(
            'source_paths = ["python/galactus"]', 'source_paths = ["galactus"]'
        )
        config = config.replace(
            'only_mutate = ["python/galactus/_reference/*"]',
            'only_mutate = ["galactus/_reference/*"]',
        )
        config = config.replace(
            'also_copy = ["tests", "schemas"]', 'also_copy = ["tests"]'
        )
        (workspace / "pyproject.toml").write_text(config)
        environment = dict(os.environ)
        environment.pop("PYTHONPATH", None)
        tool = Path(sys.executable).parent / "mutmut"
        result = subprocess.run(
            [
                str(tool),
                "run",
                "galactus._reference.bpe.x__merge__mutmut*",
                "--max-children",
                "2",
            ],
            cwd=workspace,
            env=environment,
            check=False,
        )
        if result.returncode:
            raise SystemExit(result.returncode)
        report = subprocess.run(
            [str(tool), "results"],
            cwd=workspace,
            env=environment,
            capture_output=True,
            text=True,
            check=True,
        )
        relevant = [
            line for line in report.stdout.splitlines() if "x__merge__mutmut" in line
        ]
        if any("killed" not in line and "timeout" not in line for line in relevant):
            sys.stderr.write(
                "Some selected mutations survived or were untested:\n"
                + "\n".join(relevant)
                + "\n"
            )
            raise SystemExit(1)


if __name__ == "__main__":
    main()
