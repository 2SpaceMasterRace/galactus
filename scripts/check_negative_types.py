"""Require ty to reject identifier misuse, without suppressing its diagnostics."""

import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory


def main() -> None:
    """Verify that intentionally invalid SDK examples fail type checking."""
    root = Path.cwd()
    with TemporaryDirectory() as temp:
        for fixture in Path("tests/typing/should_fail").glob("*.py.txt"):
            path = Path(temp) / fixture.stem
            path.write_text(fixture.read_text())
            result = subprocess.run(
                [
                    "uv",
                    "run",
                    "--no-sync",
                    "ty",
                    "check",
                    "--project",
                    str(root),
                    str(path),
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            if result.returncode == 0 or "invalid-argument-type" not in result.stdout:
                raise SystemExit(
                    f"Negative typing check did not fail as expected: {result.stdout}{result.stderr}"
                )


if __name__ == "__main__":
    main()
