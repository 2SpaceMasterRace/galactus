"""Galactus alpha: deterministic data preparation, artifacts and provenance."""

from galactus.executor import Future, gather
lazy from galactus.client import ServiceClient

__version__ = "0.1.0a2"
__all__ = ["Future", "ServiceClient", "__version__", "gather"]
