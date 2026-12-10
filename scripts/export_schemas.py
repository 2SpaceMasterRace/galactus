"""Generate frontend schemas and OpenAPI, or check committed files for drift."""

import argparse
import json
from pathlib import Path
from tempfile import TemporaryDirectory

from galactus.client import ServiceClient
from galactus.server import create_app
from galactus.server.models import (
    ArtifactModel,
    EventEnvelope,
    MetricModel,
    MosaicRequest,
    PageModel,
    RunModel,
    TableRequest,
    TablesModel,
)
from pydantic import TypeAdapter


def main() -> None:
    """Export the HTTP boundary schemas and OpenAPI contract."""
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    destination = Path("schemas")
    destination.mkdir(exist_ok=True)
    schemas = {
        model.__name__: TypeAdapter(model).json_schema()
        for model in (
            ArtifactModel,
            EventEnvelope,
            PageModel,
            RunModel,
            TableRequest,
            MosaicRequest,
            MetricModel,
            TablesModel,
        )
    }
    with (
        TemporaryDirectory() as temp,
        ServiceClient(temp, backend="reference") as service,
    ):
        schemas["openapi"] = create_app(service).openapi()
    for name, schema in schemas.items():
        output = json.dumps(schema, sort_keys=True, indent=2) + "\n"
        path = destination / f"{name}.json"
        if args.check:
            if not path.exists() or path.read_text() != output:
                raise SystemExit(f"Schema drift: regenerate {path}")
        else:
            path.write_text(output)


if __name__ == "__main__":
    main()
