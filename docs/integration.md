# Connect the Rust core and frontend

This Python update adds real table transports and a static-build host. It does not
implement either teammate-owned component or claim their contracts are approved.
Use RFC 0001 and RFC 0002 as the reviewable integration proposals.

## Run and upgrade

From the shared repository root, install the locked dependencies without building
the unfinished native backend:

```sh
uv sync --locked --all-extras --no-install-project
PYTHONPATH=python uv run --no-sync python examples/demo.py
PYTHONPATH=python uv run --no-sync python -m galactus.cli serve --root .demo
```

Open `http://127.0.0.1:8000/`. Without a frontend build this redirects to `/docs`.
Existing artifact IDs and Parquet payloads remain compatible; the new metrics
catalog table is created additively when an old store is opened. Old runs have no
retroactive CPU samples. New runs, including cache hits, record measured samples.
Do not run two processes against the same store.

## Frontend build and local development

Once the TypeScript teammate provides a compiled directory containing index.html:

```sh
PYTHONPATH=python uv run --no-sync python -m galactus.cli serve --root .demo --web-dir web/dist --open-browser
```

Routes such as `/lineage` return the built app. Missing assets and `/v0` routes
retain real 404 responses. No frontend source, generated UI, or substitute dashboard
is included. The build directory is explicit, so the server never guesses which
files to expose.

For a separate development server, pass `--dev-origin http://localhost:5173` and
configure its API base URL to `http://127.0.0.1:8000`. The default permits same-origin
browser sockets only. A custom backend port is supported. Keep the service bound
to loopback; this API has no multi-user authentication.

## Perspective tables

1. List runs and stages to obtain an artifact ID.
2. GET `/v0/artifacts/{id}/tables` lists available projections and transport paths.
3. Connect Perspective **5.12.0** to the returned WebSocket path using a `ws://` URL.
4. Open `memory.documents`, `memory.decisions`, or `memory.segments` as advertised.
5. Give the returned Table to `<perspective-viewer>`. Delete views and close the
   client when the component unmounts.

This endpoint uses the actual Perspective binary protocol and upstream DuckDB
virtual server implementation. Sort/filter/group queries execute beside the data;
Parquet is not copied to the browser. Connections have independent temporary
DuckDB databases, a 128 MiB engine memory limit and a 10-second per-message query
deadline. Frames are capped at 1 MiB inbound and 8 MiB outbound. Engine memory is
not total Python-process RSS. The upstream implementation can materialize views
in temporary storage. Expressions and derived tables are disabled in this draft.

Projections include `id`, `text_preview` (240 characters), `characters`, `source`
(512 characters), `decision`, `cluster`, `reason`, `token_count`, `sequence_id`,
`doc_id`, `words`, and `alpha`; irrelevant columns are null. Full document content
and complete token segments remain available through dedicated lineage routes.
The documents projection of a shards artifact contains sequences, not source docs.

## Mosaic chart queries

Point Mosaic's HTTP connector at `/v0/artifacts/{id}/mosaic`. It accepts the standard
`{"type":"json"|"arrow", "sql":"SELECT ..."}` envelope. Example request:

```json
{"type":"json","sql":"SELECT decision, count(*) AS n FROM decisions GROUP BY decision"}
```

Arrow responses use the IPC stream format for decoding in the frontend worker.
Queries may read only advertised projections and CTEs derived from them. SQL is
parsed, checked against table/function allowlists, and run in an isolated DuckDB
connection with external access and extension autoloading disabled. The only
allowed files are that artifact's committed Parquet files. A 5,000-row/8-MiB cap
requires the frontend to aggregate or limit its query. `exec`, file readers,
catalog queries and arbitrary functions are rejected. This deliberately supports
read-only linked-chart queries; Mosaic features that require temporary-table
creation or arbitrary functions need a future reviewed contract.

## Measured metrics

GET `/v0/runs/{id}/metrics?limit=1000&offset=0&after=0` returns samples in timestamp
order. Poll with pagination; `after` is inclusive, so clients should deduplicate
when resuming. Each stage records a first sample, samples every 250 ms while
running, and a final sample. Fields are process-wide CPU seconds, CPU percent over
the preceding interval, and process lifetime peak RSS in bytes. CPU percent can
exceed 100 with multiple active cores; the first sample has null CPU percent.
Cache hits can finish too quickly to have intermediate samples. No smooth chart
values or utilization estimates are invented for periods without measurements.

## Rust handoff

The supplied ABI is still a proposal, not the Rust team's actual API. Integrating
uses the existing `crates/galactus-py` workspace member. The current extension
entry point is a scaffold; required exports in `_core.pyi` are:
`ABI_VERSION="1"`, `exact`, `deduplicate`, `train`, `encode`, and `pack`. They accept
the domain types and deterministic parameter semantics documented in RFC 0001.
A missing function or wrong ABI now fails before creating a store. Errors from
native computation are chained through StageError at the executor boundary.
Reference mode is always explicit. No Python function is labelled a native fast path.

The Maturin manifest already points to `crates/galactus-py/Cargo.toml`. After
reconciling and implementing the real signatures, build/install the wheel and run
`tests/integration/test_native.py` with the compiled module. Verify Arrow ownership, GIL release and exception/lifetime behavior
against that implementation. Those properties cannot be verified from stubs.
The `_backend.py` adapter performs native loading and ABI validation. A successful
wheel import alone does not verify these operations.

## Verification on your machine

```sh
uv run --no-sync pytest --cov=galactus
uv run --no-sync ruff check .
uv run --no-sync ty check
PYTHONPATH=python uv run --no-sync python scripts/export_schemas.py --check
PYTHONPATH=python uv run --no-sync python scripts/smoke_server.py
PYTHONPATH=python uv run --no-sync python scripts/verify_scale.py --documents 50000
```

The smoke check opens port 8765, checks actual HTTP/SSE/Perspective, then closes the
server. The scale check verifies exact deduplication and analytical aggregation on
a generated corpus. It does not claim web-scale or native performance.

For a local Redis installation:

```sh
PYTHONPATH=python uv run --no-sync python scripts/check_redis.py --redis-server redis-server
```

The script starts a temporary loopback server, runs the real integration test and
terminates it. Alternatively set `GALACTUS_REDIS_URL` to an authorized test server,
or `GALACTUS_TEST_CONTAINERS=1` for the existing Docker test. Test streams use unique
names. The local test server disables persistence and deletes its temporary directory.

Full-stack free-threaded execution remains blocked by the absence of a DuckDB 2.0.1
wheel for Python 3.15t in this environment. Pure reference tests are run separately
with `-X gil=0`; that is not a substitute for the full stack or native parity.
