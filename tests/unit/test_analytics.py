import json

import pyarrow as pa
import pytest
from fastapi.testclient import TestClient
from galactus.server import create_app
from galactus.server._analytics import _query, _select
from perspective import Client
from starlette.websockets import WebSocketDisconnect


def ingest(service, source):
    with service.run() as data:
        return data.ingest(source).result()


def test_mosaic_json_arrow_and_groups(service, source):
    artifact = ingest(service, source)
    with TestClient(create_app(service)) as client:
        path = f"/v0/artifacts/{artifact.id}"
        assert client.get(path + "/tables").json()["tables"] == [
            "documents",
            "decisions",
        ]
        response = client.post(
            path + "/mosaic",
            json={
                "type": "json",
                "sql": "SELECT count(*) AS n, max(characters) AS longest FROM documents",
            },
        )
        assert response.status_code == 200
        assert response.json()[0]["n"] == 5
        response = client.post(
            path + "/mosaic",
            json={
                "type": "arrow",
                "sql": "SELECT decision, count(*) AS n FROM decisions GROUP BY decision",
            },
        )
        assert pa.ipc.open_stream(response.content).read_all().to_pylist() == [
            {"decision": "kept", "n": 5}
        ]
        filtered = client.post(
            path + "/mosaic",
            json={"type": "json", "sql": "SELECT id FROM documents WHERE characters=0"},
        )
        empty = next(doc for doc in service.documents(artifact) if doc.text == "")
        assert filtered.json() == [{"id": empty.id}]
        assert (
            client.post(
                path + "/mosaic", json={"type": "exec", "sql": "DROP TABLE documents"}
            ).status_code
            == 422
        )
        assert (
            client.post(
                path + "/mosaic", json={"type": "json", "sql": "SELECT * FROM secret"}
            ).status_code
            == 400
        )
        assert (
            client.post(
                path + "/mosaic",
                json={"type": "json", "sql": "SELECT id FROM documents"},
                headers={"Origin": "https://attacker.example"},
            ).status_code
            == 403
        )


@pytest.mark.parametrize(
    "sql",
    [
        "SELECT * FROM read_csv('/etc/passwd')",
        "SELECT * FROM _raw_documents",
        "SELECT * FROM information_schema.tables",
        "SELECT 1; DROP TABLE documents",
        "COPY documents TO '/tmp/attack'",
        "SELECT getenv('HOME')",
        "SELECT * FROM range(100000000000)",
        "INSTALL httpfs",
        "SELECT * INTO other FROM documents",
        "SELECT query('SELECT * FROM secret')",
        "WITH x AS (SELECT * FROM secret) SELECT * FROM x",
        "SELECT (",
    ],
)
def test_unsafe_queries_rejected(sql):
    with pytest.raises(Exception, match="chart"):
        _select(sql, ("documents",))


def test_query_limits_and_invalid_columns(service, source):
    artifact = ingest(service, source)
    with pytest.raises(Exception, match="5000"):
        _query(
            service._store,
            artifact.id,
            "SELECT a.id FROM documents a CROSS JOIN documents b CROSS JOIN documents c CROSS JOIN documents d CROSS JOIN documents e CROSS JOIN documents f",
            "json",
        )
    with pytest.raises(Exception, match="query failed"):
        _query(service._store, artifact.id, "SELECT missing FROM documents", "json")
    assert json.loads(
        _query(
            service._store,
            artifact.id,
            "WITH x AS (SELECT id FROM documents) SELECT count(*) AS n FROM x",
            "json",
        )
    ) == [{"n": 5}]


def test_real_perspective_protocol(service, source):
    artifact = ingest(service, source)
    with (
        TestClient(create_app(service)) as http,
        http.websocket_connect(f"/v0/artifacts/{artifact.id}/perspective") as socket,
    ):

        def send(message):
            socket.send_bytes(message)
            client.handle_response(socket.receive_bytes())

        client = Client(send)
        assert client.get_hosted_table_names() == [
            "memory.documents",
            "memory.decisions",
        ]
        table = client.open_table("memory.documents")
        assert table.size() == 5
        view = table.view(
            columns=["id", "characters"],
            filter=[["characters", ">", 0]],
            sort=[["characters", "desc"]],
        )
        rows = view.to_records(start_row=0, end_row=2)
        assert len(rows) == 2
        assert rows[0]["characters"] >= rows[1]["characters"]
        assert (
            pa.ipc.open_stream(view.to_arrow(start_row=0, end_row=1))
            .read_all()
            .num_rows
            == 1
        )
        view.delete()
        view = table.view(
            group_by=["source"],
            columns=["characters"],
            aggregates={"characters": "sum"},
        )
        assert view.num_rows() >= 1
        view.delete()


def test_web_build_and_origin(service, tmp_path):
    with TestClient(create_app(service)) as client:
        assert client.get("/", follow_redirects=False).headers["location"] == "/docs"
    (tmp_path / "index.html").write_text("<main>Teammate build fixture</main>")
    (tmp_path / "app.js").write_text("const fixture = true;")
    with TestClient(
        create_app(service, web_dir=tmp_path, dev_origins=("http://localhost:5173",))
    ) as client:
        assert "Teammate build fixture" in client.get("/runs/abc").text
        assert client.get("/app.js").status_code == 200
        assert client.get("/missing.js").status_code == 404
        assert client.get("/v0/missing").status_code == 404
        assert (
            client.get("/v0/runs", headers={"Origin": "http://localhost:5173"}).headers[
                "access-control-allow-origin"
            ]
            == "http://localhost:5173"
        )
        with (
            pytest.raises(WebSocketDisconnect),
            client.websocket_connect(
                "/v0/tables", headers={"Origin": "https://attacker.example"}
            ),
        ):
            pass
    with pytest.raises(Exception, match=r"index\.html"):
        create_app(service, web_dir=tmp_path / "missing")


def test_measured_metrics(service, source):
    artifact = ingest(service, source)
    with TestClient(create_app(service)) as client:
        run_id = client.get("/v0/runs").json()[0]["id"]
        metrics = client.get(f"/v0/runs/{run_id}/metrics").json()
        assert len(metrics) >= 2
        assert all(row["peak_rss_bytes"] > 0 for row in metrics)
        assert metrics[0]["cpu_percent"] is None
        assert metrics[-1]["cpu_percent"] >= 0
        assert metrics[-1]["cpu_seconds"] >= metrics[0]["cpu_seconds"]
        assert (
            client.get(f"/v0/runs/{run_id}/metrics?limit=1&offset=1").json()
            == metrics[1:2]
        )
        assert client.get("/v0/runs/missing/metrics").status_code == 404
        assert artifact.count == 5
