"""Export actual demo run data for the frontend to replay without a running backend."""

import json
from pathlib import Path

from fastapi.testclient import TestClient
from galactus.client import ServiceClient
from galactus.server import create_app
from galactus.server.models import EventEnvelope


def main() -> None:
    """Read the completed demo and write validated event and API fixtures."""
    destination = Path("fixtures")
    destination.mkdir(exist_ok=True)
    with (
        ServiceClient(".demo", backend="reference") as service,
        TestClient(create_app(service)) as api,
    ):
        runs = api.get("/v0/runs").json()
        if not runs:
            raise SystemExit("Run examples/demo.py before exporting fixtures")
        run_id = runs[0]["id"]
        stages = api.get(f"/v0/runs/{run_id}/stages").json()
        artifact_id = stages[-1]["artifact_id"]
        sequence = api.get(f"/v0/artifacts/{artifact_id}/sequences/0").json()
        doc_id = sequence["segments"][0]["doc_id"]
        fixtures = {
            "runs": runs,
            "stages": stages,
            "sequence": sequence,
            "graph": api.get(f"/v0/artifacts/{artifact_id}/graph").json(),
            "lineage": api.get(
                f"/v0/artifacts/{artifact_id}/documents/{doc_id}"
            ).json(),
            "table": api.get(f"/v0/artifacts/{artifact_id}/rows?limit=10").json(),
            "benchmarks": api.get("/v0/benchmarks").json(),
        }
        for name, value in fixtures.items():
            (destination / f"{name}.json").write_text(
                json.dumps(value, indent=2) + "\n"
            )
        with (destination / "events.jsonl").open("w") as output:
            for seq, payload, created in service._store.query(
                "SELECT seq,payload,created FROM events ORDER BY seq"
            ):
                event = EventEnvelope.model_validate(
                    {"seq": seq, "created": created, "event": json.loads(str(payload))}
                )
                output.write(event.model_dump_json() + "\n")


if __name__ == "__main__":
    main()
