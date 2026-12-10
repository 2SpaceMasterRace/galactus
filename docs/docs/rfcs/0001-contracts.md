# RFC 0001 — proposed standalone Python contracts

**Status: DRAFT, not reviewed or approved.** No shared repository or authoritative
Python PRD accompanied the engineering PDFs. The SDK signatures explicitly shown
in the Python PDF are retained; added types, methods, algorithms and wire contracts
here require team review before merge. Nothing has been pushed or merged.

## SDK

`with ServiceClient(root, backend="reference") as svc`, then `with svc.run(name) as data`.
The `DataClient` signatures for ingest, dedup, score, select, decontaminate,
train_tokenizer and pack follow the PDF. `exact_dedup`, `tokenize`, and `mix` extend
that surface. `Future` is concurrent.futures.Future and `gather(*futures)` returns
a tuple. Completed references and futures are both accepted for dependencies.

Additional parameters: Source supports jsonl/text/html; all are local UTF-8 files.
Text means one line per document; HTML means one file per document. Scores are
frozendict[str, Scorer]. Numeric selection uses a parsed comparison language.
Mix weights are retention probabilities, with no oversampling.

Expected errors: ConfigError for invalid settings, StageError for processing or
I/O failures, ArtifactNotFound for missing/corrupt artifacts, IntegrationUnavailable
for missing native bindings. All derive from GalactusError. Document rejection is
Kept or Dropped data. Runs fail even when a submitted failure is never awaited.

Determinism and performance guarantees, including bounded-reference exceptions,
are specified in `../design.md`. Examples are in `../../examples/`.

## Proposed Rust ABI v1

`_core.pyi` is the precise proposed stub; there is **no _core.py impersonating Rust**.
Required bindings: ABI_VERSION, exact, deduplicate, train, encode and pack. Every
operation must agree exactly with its reference on supported inputs, ordering,
UTF-8 normalization, pair tie-breaking, cluster representative, EOS and padding.
Tests in `tests/integration/test_native.py` are ready to compare the two.

The stub uses Python iterables and domain objects for a first reviewable boundary.
It does not claim zero-copy Arrow interchange. The native owner must supply the
actual PyO3 interface, Arrow ownership/lifetime contract, error mapping, GIL-release
behavior and build manifest before this can be finalized. Wheel compatibility
across regular and free-threaded ABIs must be demonstrated, not assumed.

## Proposed REST/SSE surface

All endpoints are under `/v0`, read-only and locally served:

| Endpoint | Purpose |
| --- | --- |
| GET /runs; /runs/{run_id} | Paginated run list and run configuration/status |
| GET /runs/{run_id}/stages | Ordered stage statistics and artifact IDs |
| GET /artifacts/{artifact_id} | Checksummed metadata and dependency IDs |
| GET /artifacts/{artifact_id}/graph | Dependency-first artifact graph |
| GET /artifacts/{artifact_id}/runs | Run backlinks including cache reuse |
| GET /artifacts/{artifact_id}/rows | Server-side row-ID filtering and pagination |
| GET /artifacts/{artifact_id}/sequences/{index} | Packed sequence with segments |
| GET /artifacts/{artifact_id}/documents/{doc_id} | Ancestor decisions and source metadata |
| GET /artifacts/{artifact_id}/documents/{doc_id}/references | Packed-sequence backlinks |
| GET /artifacts/{artifact_id}/clusters/{cluster_id} | Paginated cluster members |
| GET /compare?run_ids=...&run_ids=... | Configuration differences and stage metrics |
| GET /benchmarks | Actual persisted benchmark records |
| GET /events | SSE replay and optional live following |
| WS /tables | Draft bounded paging messages; **not Perspective-compatible** |

`limit` is 1..500; offset is nonnegative. SQL templates are fixed and parameters
bound. Paths never come directly from a request. Missing objects return 404;
domain configuration errors return 400 and request validation errors 422, all with
`code` and `message`. Every event has a discriminating tag and validated payload.
`schemas/` is generated and checked for drift. The demo can export fixtures for the
frontend without pretending this draft was approved.

SSE supports `after`, `run_id`, `follow=false`, and Last-Event-ID. Cursor values are
global, persistent and monotonically increasing. Reads return strictly later IDs.
Heartbeat comments every 15 seconds are transport heartbeats, not fake metrics.

## Outstanding contract decisions

1. Confirm actual native APIs, Arrow data layout and supported wheel targets.
2. Agree cluster semantics, hash family, short-document behavior and thresholds.
3. Agree BPE pretokenization/special tokens and sequence EOS provenance.
4. Decide mix retention vs fixed target weights and oversampling lineage.
5. Replace or approve v0 endpoints against the missing authoritative PRD.
6. Add the real Perspective DuckDB virtual server and Mosaic query contract.
7. Agree source formats, retention policy, byte-level previews and authentication.

Review is required **before merge**, not before running or reviewing this standalone
implementation. No approval is claimed by the presence of code or passing tests.
