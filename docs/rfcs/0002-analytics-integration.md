# RFC 0002 — Python analytics and frontend integration

Status: proposed; implemented for local verification, not approved or merged.

Keep the existing v0 API compatible. Add artifact-scoped analytical connections:

- GET `/v0/artifacts/{id}/tables`: available table names and Perspective socket URL.
- WS `/v0/artifacts/{id}/perspective`: Perspective 5.12 binary protocol backed by
  its DuckDB virtual server. Tables are `memory.documents`, `memory.decisions`,
  or `memory.segments`, as applicable. Each connection has its own DuckDB catalog.
- POST `/v0/artifacts/{id}/mosaic`: Mosaic HTTP connector envelope `{type, sql}`;
  `type` is `json` or `arrow`. Only a validated SELECT over the advertised tables
  is supported. `exec`, arbitrary functions, file readers and catalog access fail.

Parquet remains on disk. Views expose bounded previews, lengths, scores and lineage
identifiers. Queries can filter/group/order over the full artifact, but Mosaic
responses are limited to 5,000 rows and 8 MiB. Queries time out after 10 seconds;
DuckDB has a 128 MiB memory budget and spills into a connection-owned temporary
folder. Perspective expressions and derived tables are intentionally disabled.
Its upstream implementation may materialize a view in temporary storage; the
backend does not claim zero-copy execution or a universal latency guarantee.

The Python server accepts an optional compiled frontend directory and serves its
assets with SPA fallback; /v0 and /docs are never shadowed. Missing builds fail
clearly. No TypeScript implementation is included. Explicit development origins
can be allowed; other cross-origin browser requests are rejected.

The existing artifact format and operation identities stay unchanged. Analytical
views are derived data. Errors are ConfigError/ArtifactNotFound with HTTP 400/404;
invalid boundary input is HTTP 422. Clients must close views and sockets.

Tests must use an actual Perspective Client, Arrow decode, filtering and grouping,
malicious SQL rejection, disconnect cleanup, and existing cache compatibility.

GET `/v0/runs/{id}/metrics` adds paginated real CPU/peak-RSS samples. It does not
change the existing event union or claim retroactive samples for previous runs.
