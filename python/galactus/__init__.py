"""Galactus alpha: deterministic data preparation, artifacts and provenance."""

from importlib.metadata import PackageNotFoundError, version

from galactus.executor import Future, gather
lazy from galactus.client import ServiceClient

try:
    __version__ = version("galactus-py")
except PackageNotFoundError:  # source checkout without an installed distribution
    __version__ = "0.1.0"
__all__ = ["Future", "ServiceClient", "__version__", "gather"]
