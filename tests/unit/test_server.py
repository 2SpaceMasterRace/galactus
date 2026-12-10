import json

import pytest
from fastapi.testclient import TestClient
from galactus.recipe import Recipe, execute_recipe
from galactus.server import create_app


def test_api_and_sse_replay(service, source):
    result = execute_recipe(service, Recipe(source=source.path, vocab_size=260))
    with TestClient(create_app(service)) as client:
        runs = client.get("/v0/runs").json()
        run_id = runs[0]["id"]
        assert runs[0]["status"] == "completed"
        assert client.get(f"/v0/runs/{run_id}").status_code == 200
        assert len(client.get(f"/v0/runs/{run_id}/stages").json()) == 10
        artifact = client.get(f"/v0/artifacts/{result.id}").json()
        assert artifact["kind"] == "shards"
        assert len(client.get(f"/v0/artifacts/{result.id}/graph").json()) == 10
        seq = client.get(f"/v0/artifacts/{result.id}/sequences/0").json()
        doc_id = seq["segments"][0]["doc_id"]
        assert client.get(f"/v0/artifacts/{result.id}/documents/{doc_id}").json()
        assert client.get(
            f"/v0/artifacts/{result.id}/documents/{doc_id}/references"
        ).json()
        assert client.get(f"/v0/artifacts/{result.id}/runs").json() == [run_id]
        assert (
            client.get(f"/v0/artifacts/{result.id}/rows?limit=1").json()["next_offset"]
            == 1
        )
        assert client.get("/v0/benchmarks").json() == []
        response = client.get("/v0/events?follow=false")
        lines = response.text.splitlines()
        ids = [int(line[4:]) for line in lines if line.startswith("id: ")]
        assert ids == sorted(set(ids))
        payloads = [json.loads(line[6:]) for line in lines if line.startswith("data: ")]
        assert payloads[0]["event"]["tag"] == "StageStarted"
        after = ids[len(ids) // 2]
        replay = client.get(
            "/v0/events?follow=false", headers={"Last-Event-ID": str(after)}
        ).text
        assert [
            int(line[4:]) for line in replay.splitlines() if line.startswith("id: ")
        ] == [i for i in ids if i > after]
        assert (
            client.get(
                "/v0/events?follow=false", headers={"Last-Event-ID": "bad"}
            ).status_code
            == 400
        )
        assert client.get("/v0/runs/missing").status_code == 404
        assert client.get("/v0/runs?limit=99999").status_code == 422
        assert (
            client.get(
                "/v0/compare", params=[("run_ids", run_id), ("run_ids", run_id)]
            ).json()["config_diff"]
            == {}
        )
        with client.websocket_connect("/v0/tables") as socket:
            socket.send_json({"artifact_id": result.id, "limit": 1})
            assert len(socket.receive_json()["items"]) == 1
            socket.send_json({"artifact_id": "../etc/passwd"})
            assert socket.receive_json()["code"] == "ValidationError"
        assert client.get("/openapi.json").status_code == 200


def test_schema_drift(service):
    from pathlib import Path

    assert (
        json.loads(Path("schemas/openapi.json").read_text())
        == create_app(service).openapi()
    )


def test_cluster_query(service, source):
    from galactus.lineage import LineageClient
    from galactus.types import MinHashParams

    with service.run() as data:
        result = data.dedup(data.ingest(source), MinHashParams()).result()
    first = next(service.documents(result))
    assert len(LineageClient(service).cluster(result.id, first.id)) == 2
    with pytest.raises(Exception, match="limit"):
        LineageClient(service).cluster(result.id, first.id, limit=0)
