"""Optional local FastAPI server with a proposed, explicitly versioned contract."""

lazy from galactus.server.app import create_app

__all__ = ["create_app"]
