import ast
import importlib
import subprocess
import sys
import tomllib
from pathlib import Path

from galactus import __version__


def test_version_and_changelog():
    metadata = tomllib.loads(Path("pyproject.toml").read_text())
    assert metadata["project"]["version"] == __version__
    assert __version__ in Path("CHANGELOG.md").read_text()
    cargo = Path("Cargo.toml")
    if cargo.exists():
        assert (
            tomllib.loads(cargo.read_text())["workspace"]["package"]["version"]
            == __version__
        )


def test_explicit_public_exports_and_docstrings():
    for path in Path("python/galactus").rglob("*.py"):
        if any(
            part.startswith("_") and part not in ("__init__.py",)
            for part in path.relative_to("python/galactus").parts
        ):
            continue
        tree = ast.parse(path.read_text())
        assert ast.get_docstring(tree) is not None, path
        public = [
            node
            for node in tree.body
            if isinstance(node, (ast.FunctionDef, ast.ClassDef))
            and not node.name.startswith("_")
        ]
        module_name = ".".join(
            path.relative_to("python").with_suffix("").parts
        ).removesuffix(".__init__")
        module = importlib.import_module(module_name)
        for node in public:
            assert node.name in module.__all__, (path, node.name)
            assert ast.get_docstring(node) is not None, (path, node.name)


def test_import_time_budget():
    # Locally chosen 100 ms budget; the engineering PDF does not specify a number.
    result = subprocess.run(
        [
            sys.executable,
            "-c",
            "import time; s=time.perf_counter(); import galactus; assert time.perf_counter()-s < 0.1",
        ],
        env=dict(__import__("os").environ, PYTHONPATH="python"),
        capture_output=True,
        text=True,
        check=False,
    )
    assert result.returncode == 0, result.stderr
