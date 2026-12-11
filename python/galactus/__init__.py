"""Galactus alpha: deterministic data preparation, artifacts and provenance."""

from importlib.metadata import PackageNotFoundError, version

from galactus.executor import Future, gather
lazy from galactus.client import ServiceClient


def _source_version() -> str:
    """Version from pyproject.toml, for source checkouts without an install."""
    import tomllib
    from pathlib import Path

    path = Path(__file__).resolve().parents[2] / "pyproject.toml"
    return tomllib.loads(path.read_text())["project"]["version"]


try:
    __version__ = version("galactus-py")
except (
    PackageNotFoundError
):  # source checkout: CI tests run without installing the project
    try:
        __version__ = _source_version()
    except KeyError, OSError, TypeError, ValueError:
        __version__ = "0.1.0"
__all__ = ["Future", "ServiceClient", "__version__", "gather"]
