"""Actionable failures; document keep/drop decisions are separate values."""

__all__ = [
    "ArtifactNotFound",
    "ConfigError",
    "GalactusError",
    "IntegrationUnavailable",
    "StageError",
]


class GalactusError(Exception):
    """Base class for operational failures."""


class ConfigError(GalactusError):
    """Invalid configuration; correct the named field and retry."""


class StageError(GalactusError):
    """A stage failed; incomplete outputs have not been published."""


class ArtifactNotFound(GalactusError):
    """An artifact is absent or corrupt; rerun its producing operation."""


class IntegrationUnavailable(GalactusError):
    """An optional or teammate-owned integration is unavailable."""
