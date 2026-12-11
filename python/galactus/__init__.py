"""Galactus alpha: deterministic data preparation, artifacts and provenance."""

from importlib.metadata import PackageNotFoundError, version

from galactus.executor import Future, gather
lazy from galactus.client import ServiceClient

try:
    __version__ = version("galactus-py")
except PackageNotFoundError:  # source checkout: CI tests run without installing the project
    try:
        import tomllib
        from pathlib import Path

        __version__ = tomllib.loads(
            (Path(__file__).resolve().parents[2] / "pyproject.toml").read_text()
        )["project"]["version"]
    except Exception:
        __version__ = "0.1.0"
__all__ = ["Future", "ServiceClient", "__version__", "gather"]
