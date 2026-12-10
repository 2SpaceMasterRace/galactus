"""Read-only local API, persisted SSE replay and bounded analytical pages."""

import asyncio
import json
from collections.abc import AsyncIterator
from pathlib import Path as FilePath
from typing import Annotated, override
from urllib.parse import urlsplit

from fastapi import (
    FastAPI,
    Header,
    Path,
    Query,
    Request,
    WebSocket,
    WebSocketDisconnect,
)
from fastapi.exceptions import RequestValidationError
from fastapi.responses import JSONResponse, RedirectResponse, Response
from fastapi.staticfiles import StaticFiles
from sse_starlette.sse import EventSourceResponse
from starlette.exceptions import HTTPException
from starlette.middleware.cors import CORSMiddleware
from starlette.types import Scope

from galactus import __version__
from galactus._convert import canonical
from galactus.client import ServiceClient
from galactus.errors import ArtifactNotFound, ConfigError, GalactusError
from galactus.lineage import LineageClient
from galactus.server.models import (
    ArtifactModel,
    ErrorModel,
    EventEnvelope,
    JsonValue,
    MetricModel,
    MosaicRequest,
    PageModel,
    RunModel,
    StageModel,
    TableRequest,
    TablesModel,
    _json_list,
    _json_text,
    _json_value,
)
from galactus.types import ArtifactId, DocId, ShardsRef

__all__ = ["create_app"]


def create_app(
    service: ServiceClient,
    *,
    web_dir: FilePath | None = None,
    dev_origins: tuple[str, ...] = (),
) -> FastAPI:
    """Build the draft API over an existing service; caller owns its lifecycle.

    Examples:
        An empty service returns an empty list from GET /v0/runs.
    """
    app = FastAPI(
        title="Galactus proposed API",
        version=__version__,
        description="Draft contract, pending Python/Rust/frontend owner review.",
    )
    if dev_origins:
        app.add_middleware(
            CORSMiddleware,
            allow_origins=list(dev_origins),
            allow_methods=["GET", "POST"],
            allow_headers=["Content-Type", "Last-Event-ID"],
        )

    def origin_allowed(origin: str | None, host: str) -> bool:
        return (
            origin is None
            or origin in dev_origins
            or (
                urlsplit(origin).scheme in ("http", "https")
                and urlsplit(origin).netloc == host
                and urlsplit(origin).hostname in ("localhost", "127.0.0.1", "::1")
            )
        )

    store = service._store
    lineage = LineageClient(service)

    @app.exception_handler(GalactusError)
    async def domain_error(_request: Request, error: GalactusError) -> JSONResponse:
        status = 404 if isinstance(error, ArtifactNotFound) else 400
        return JSONResponse(
            status_code=status,
            content=ErrorModel(
                code=type(error).__name__, message=str(error)
            ).model_dump(),
        )

    @app.exception_handler(RequestValidationError)
    async def validation_error(
        _request: Request, error: RequestValidationError
    ) -> JSONResponse:
        return JSONResponse(
            status_code=422,
            content=ErrorModel(code="ValidationError", message=str(error)).model_dump(),
        )

    def read_run(identifier: str) -> RunModel:
        rows = store.query(
            "SELECT id,name,status,config,started,finished,error FROM runs WHERE id=?",
            [identifier],
        )
        if not rows:
            raise ArtifactNotFound("run not found; list /v0/runs for valid identifiers")
        row = rows[0]
        return RunModel.model_validate(
            dict(
                zip(
                    ("id", "name", "status", "config", "started", "finished", "error"),
                    (*row[:3], json.loads(str(row[3])), *row[4:]),
                    strict=True,
                )
            )
        )

    @app.get("/v0/runs")
    def runs(
        limit: Annotated[int, Query(ge=1, le=500)] = 100,
        offset: Annotated[int, Query(ge=0)] = 0,
    ) -> list[RunModel]:
        return [
            read_run(str(row[0]))
            for row in store.query(
                "SELECT id FROM runs ORDER BY started DESC,id LIMIT ? OFFSET ?",
                [limit, offset],
            )
        ]

    @app.get("/v0/runs/{run_id}")
    def run(run_id: str) -> RunModel:
        return read_run(run_id)

    @app.get("/v0/runs/{run_id}/stages")
    def stages(run_id: str) -> list[StageModel]:
        read_run(run_id)
        return [
            StageModel.model_validate(
                {
                    "run_id": run_id,
                    "artifact_id": row[0],
                    "operation": row[1],
                    "stats": json.loads(str(row[2])),
                    "ordinal": row[3],
                }
            )
            for row in store.query(
                "SELECT artifact_id,operation,stats,ordinal FROM stages WHERE run_id=? ORDER BY ordinal",
                [run_id],
            )
        ]

    @app.get("/v0/artifacts/{artifact_id}")
    def artifact(artifact_id: str) -> ArtifactModel:
        return ArtifactModel.model_validate(store.manifest(artifact_id))

    @app.get("/v0/artifacts/{artifact_id}/graph")
    def graph(artifact_id: str) -> list[ArtifactModel]:
        return [
            ArtifactModel.model_validate(store.manifest(identifier, verify=False))
            for identifier in lineage.ancestors(artifact_id)
        ]

    @app.get("/v0/artifacts/{artifact_id}/runs")
    def artifact_runs(artifact_id: str) -> tuple[str, ...]:
        return lineage.runs(artifact_id)

    @app.get("/v0/artifacts/{artifact_id}/rows")
    def rows(
        artifact_id: str,
        limit: Annotated[int, Query(ge=1, le=500)] = 100,
        offset: Annotated[int, Query(ge=0)] = 0,
        row_id: str | None = None,
    ) -> PageModel:
        records = store.preview(artifact_id, limit=limit, offset=offset, row_id=row_id)
        return PageModel(
            items=_json_list(records),
            offset=offset,
            next_offset=offset + limit if len(records) == limit else None,
        )

    @app.get("/v0/artifacts/{artifact_id}/sequences/{index}")
    def sequence(artifact_id: str, index: Annotated[int, Path(ge=0)]) -> JsonValue:
        metadata = store.manifest(artifact_id)
        if metadata["kind"] != "shards":
            raise ConfigError("sequence lookup requires a shards artifact")
        ref = ShardsRef(
            id=ArtifactId(artifact_id),
            count=int(str(metadata["count"])),
            sequence_length=int(str(metadata["sequence_length"])),
        )
        return _json_text(canonical(lineage.sequence(ref, index)))

    @app.get("/v0/artifacts/{artifact_id}/documents/{doc_id}")
    def document(
        artifact_id: str,
        doc_id: str,
        limit: Annotated[int, Query(ge=1, le=500)] = 100,
        offset: Annotated[int, Query(ge=0)] = 0,
    ) -> JsonValue:
        return _json_text(
            canonical(
                lineage.document(DocId(doc_id), artifact_id, limit=limit, offset=offset)
            )
        )

    @app.get("/v0/artifacts/{artifact_id}/documents/{doc_id}/references")
    def references(
        artifact_id: str,
        doc_id: str,
        limit: Annotated[int, Query(ge=1, le=500)] = 100,
        offset: Annotated[int, Query(ge=0)] = 0,
    ) -> tuple[str, ...]:
        return lineage.references(
            DocId(doc_id), artifact_id, limit=limit, offset=offset
        )

    @app.get("/v0/artifacts/{artifact_id}/clusters/{cluster_id}")
    def cluster(
        artifact_id: str,
        cluster_id: str,
        limit: Annotated[int, Query(ge=1, le=500)] = 100,
        offset: Annotated[int, Query(ge=0)] = 0,
    ) -> tuple[DocId, ...]:
        return lineage.cluster(artifact_id, cluster_id, limit=limit, offset=offset)

    @app.get("/v0/compare")
    def compare(
        run_ids: Annotated[list[str], Query(min_length=2, max_length=8)],
    ) -> JsonValue:
        selected = [read_run(identifier) for identifier in run_ids]
        keys = sorted({key for item in selected for key in item.config})
        diff = {
            key: [item.config.get(key) for item in selected]
            for key in keys
            if len({item.config.get(key) for item in selected}) > 1
        }
        return _json_value(
            {
                "runs": [item.model_dump() for item in selected],
                "config_diff": diff,
                "stages": [
                    [stage.model_dump() for stage in stages(item.id)]
                    for item in selected
                ],
            }
        )

    @app.get("/v0/benchmarks")
    def benchmarks(
        limit: Annotated[int, Query(ge=1, le=500)] = 100,
        offset: Annotated[int, Query(ge=0)] = 0,
    ) -> list[JsonValue]:
        return [
            json.loads(str(row[0]))
            for row in store.query(
                "SELECT payload FROM benchmarks ORDER BY id LIMIT ? OFFSET ?",
                [limit, offset],
            )
        ]

    @app.get("/v0/events", response_class=EventSourceResponse)
    async def events(
        request: Request,
        after: Annotated[int, Query(ge=0)] = 0,
        run_id: str | None = None,
        last_event_id: Annotated[str | None, Header()] = None,
        follow: bool = True,
    ) -> EventSourceResponse:
        if run_id is not None:
            read_run(run_id)
        cursor = after
        if last_event_id is not None:
            try:
                cursor = max(cursor, int(last_event_id))
                if int(last_event_id) < 0:
                    raise ValueError("negative cursor")
            except ValueError as error:
                raise ConfigError(
                    "Last-Event-ID must be a nonnegative integer"
                ) from error

        async def stream() -> AsyncIterator[dict[str, str]]:
            current = cursor
            while not await request.is_disconnected():
                records = store.query(
                    "SELECT seq,payload,created FROM events WHERE seq>? AND (? IS NULL OR run_id=?) ORDER BY seq LIMIT 100",
                    [current, run_id, run_id],
                )
                for seq, payload, created in records:
                    envelope = EventEnvelope.model_validate(
                        {
                            "seq": seq,
                            "created": created,
                            "event": json.loads(str(payload)),
                        }
                    )
                    current = envelope.seq
                    yield {
                        "id": str(current),
                        "event": envelope.event.tag,
                        "data": envelope.model_dump_json(),
                    }
                if not records:
                    if not follow:
                        return
                    await asyncio.sleep(0.1)

        return EventSourceResponse(stream(), ping=15)

    @app.websocket("/v0/tables")
    async def table_socket(socket: WebSocket) -> None:
        # Local service rejects browser cross-origin WebSocket use.
        origin = socket.headers.get("origin")
        if not origin_allowed(origin, socket.url.netloc):
            await socket.close(code=1008)
            return
        await socket.accept()
        try:
            while True:
                raw = await socket.receive_text()
                if len(raw) > 16_384:
                    await socket.close(code=1009)
                    return
                try:
                    query = TableRequest.model_validate_json(raw)
                    filename = {
                        "documents": "rows.parquet",
                        "decisions": "decisions.parquet",
                        "segments": "segments.parquet",
                    }[query.table]
                    records = await asyncio.to_thread(
                        store.preview,
                        query.artifact_id,
                        filename=filename,
                        limit=query.limit,
                        offset=query.offset,
                        row_id=query.row_id,
                    )
                    page = PageModel(
                        items=_json_list(records),
                        offset=query.offset,
                        next_offset=query.offset + query.limit
                        if len(records) == query.limit
                        else None,
                    )
                    await socket.send_text(page.model_dump_json())
                except (ValueError, GalactusError) as error:
                    await socket.send_text(
                        ErrorModel(
                            code=type(error).__name__, message=str(error)
                        ).model_dump_json()
                    )
        except WebSocketDisconnect:
            return

    @app.get("/v0/runs/{run_id}/metrics")
    def metrics(
        run_id: str,
        after: Annotated[float, Query(ge=0)] = 0,
        limit: Annotated[int, Query(ge=1, le=5000)] = 1000,
        offset: Annotated[int, Query(ge=0)] = 0,
    ) -> list[MetricModel]:
        read_run(run_id)
        keys = (
            "run_id",
            "stage",
            "created",
            "cpu_seconds",
            "peak_rss_bytes",
            "cpu_percent",
        )
        return [
            MetricModel.model_validate(dict(zip(keys, row, strict=True)))
            for row in store.query(
                "SELECT run_id,stage,created,cpu_seconds,peak_rss_bytes,cpu_percent FROM metrics WHERE run_id=? AND created>=? ORDER BY created,stage LIMIT ? OFFSET ?",
                [run_id, after, limit, offset],
            )
        ]

    @app.get("/v0/artifacts/{artifact_id}/tables")
    def analytical_tables(artifact_id: str) -> TablesModel:
        from galactus.server._analytics import _tables

        return TablesModel(
            tables=list(_tables(store, artifact_id)),
            perspective_url=f"/v0/artifacts/{artifact_id}/perspective",
            mosaic_url=f"/v0/artifacts/{artifact_id}/mosaic",
        )

    @app.post("/v0/artifacts/{artifact_id}/mosaic")
    def mosaic(artifact_id: str, query: MosaicRequest, request: Request) -> Response:
        from galactus.server._analytics import _query

        if not origin_allowed(request.headers.get("origin"), request.url.netloc):
            return JSONResponse(
                status_code=403,
                content={"code": "OriginDenied", "message": "Use the local app origin"},
            )
        result = _query(store, artifact_id, query.sql, query.type)
        return Response(
            result,
            media_type="application/vnd.apache.arrow.stream"
            if query.type == "arrow"
            else "application/json",
        )

    @app.websocket("/v0/artifacts/{artifact_id}/perspective")
    async def perspective_socket(socket: WebSocket, artifact_id: str) -> None:
        from perspective import VirtualServer

        from galactus.server._analytics import _connection, _deadline, _handler, _tables

        if not origin_allowed(socket.headers.get("origin"), socket.url.netloc):
            await socket.close(code=1008)
            return
        try:
            names = _tables(store, artifact_id)
        except GalactusError:
            await socket.close(code=1008)
            return
        with _connection(store, artifact_id) as db:
            session = VirtualServer(_handler(db, names), name="Galactus DuckDB")
            try:
                await socket.accept()
                while True:
                    message = await socket.receive_bytes()
                    if len(message) > 1_048_576:
                        await socket.close(code=1009)
                        return
                    with _deadline(db):
                        response = await asyncio.to_thread(
                            session.handle_request, message
                        )
                    if len(response) > 8 * 1024 * 1024:
                        await socket.close(code=1009)
                        return
                    await socket.send_bytes(response)
            except WebSocketDisconnect:
                return
            finally:
                session.close()

    if web_dir is None:

        @app.get("/", include_in_schema=False)
        def home() -> RedirectResponse:
            return RedirectResponse("/docs")
    else:
        directory = web_dir.resolve()
        if not (directory / "index.html").is_file():
            raise ConfigError(
                "frontend build missing index.html; build your teammate's web app first"
            )

        class FrontendFiles(StaticFiles):
            @override
            async def get_response(self, path: str, scope: Scope) -> Response:
                if path == "v0" or path.startswith("v0/"):
                    return JSONResponse(
                        status_code=404, content={"detail": "Not Found"}
                    )
                try:
                    return await super().get_response(path, scope)
                except HTTPException as error:
                    if error.status_code != 404 or FilePath(path).suffix:
                        raise
                    return await super().get_response("index.html", scope)

        app.mount("/", FrontendFiles(directory=directory, html=True), name="frontend")

    return app
