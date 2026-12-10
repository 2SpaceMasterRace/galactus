# Implementation and integration report

## Update 0.1.0a2

The Rust teammate owns component connection and CI/CD setup; the user will push
when that repository is ready. No push or CI/CD configuration has been performed.
This update stays within Python and supplies integration contracts for review.

New work: real Perspective 5.12 binary WebSockets over isolated DuckDB virtual
servers; bounded Mosaic HTTP JSON/Arrow queries; measured process CPU and peak-RSS
samples; static frontend-build hosting with SPA routing; root-to-docs redirect;
explicit development origins; native export/ABI checks; real Redis replay and
live HTTP/SSE/WebSocket tests. See integration.md and RFC 0002.

A 100,000-document scale attempt correctly encountered the existing 50,000-document
reference corpus limit. It is recorded as a failed attempt, not a successful benchmark.
Profiling identified per-document cattrs converter creation as avoidable overhead.
The subsequent 50,000-document test succeeded, producing 25,000 unique documents
in about 11.6 seconds for ingest/exact-dedup/score/select plus aggregation. This is
a small controlled scale check, not native or full-pipeline performance.
Writers/readers now reuse explicitly owned converters; property tests enforce byte
identity and no shared mutable converter is introduced. The scale harness validates
its input size against that reference limit.

## Executive summary

This is a working standalone Python 3.15 alpha, built from the attached Python and
frontend engineering PDFs and pasted implementation brief. It implements a local
SDK, complete reference pipeline, persistent artifacts/provenance, draft HTTP/SSE
API, CLI, tests and documentation. The shared project was not attached: no Git
repository, AGENTS.md, AI_POLICY.md, Cargo workspace, Rust bindings, approved REST
PRD, schemas or existing lockfile were available to preserve or inspect.

The package is not represented as the completed production system. Integration
boundaries and operational limits are documented below. No teammate code was
changed, no messages sent, and no push, merge, deployment or publication performed.

## Implementation and file inventory

The exact inventory is `../evidence/file-inventory.txt` (relative to the project root,
`evidence/file-inventory.txt`). The package follows `python/galactus/` with the
prescribed types, client, ops, executor, lineage, events, server, reference algorithms,
central conversions, CLI and native stub. Extra modules isolate storage, ingestion,
external recipes, errors and benchmarks. Tests are separated into unit, integration,
tidy and typing. Runnable fixtures and recipes are in examples; schemas are generated.

The architecture and developer walkthrough are in `design.md`. Each stage returns
a reference whose ID hashes the operation contract. It streams inputs where possible,
records every keep/drop decision, and commits artifact files before reporting success.

## Public APIs

- ServiceClient: context manager; run, events, documents, tokenizer, close.
- DataClient: ingest, exact_dedup, dedup, score, select, decontaminate, mix,
  train_tokenizer, tokenize, pack. Computational calls return concurrent futures.
- Future and gather: familiar concurrent.futures behavior, deterministic result order.
- LineageClient: ancestors, sequence, document, references, runs, cluster.
- EventBus/EventStream: send, recv, recv_timeout; bounded local FIFO and optional Redis.
- Scorer/Operator protocols and WordCount/AlphaRatio built-ins.
- Immutable domain types and GalactusError exception hierarchy.
- create_app(service), strict Recipe, execute_recipe and Typer CLI.

The exact signatures are in code and the generated API docs. The RFC distinguishes
PDF-defined signatures from additional proposed behavior.

## Requirements compliance matrix

| Requirement | Status | Evidence or limitation |
| --- | --- | --- |
| Python 3.15 and day-one dependency check | Implemented and verified | CPython 3.15.2; Arrow, DuckDB, FastAPI, attrs install/import |
| uv and lockfile | Implemented and verified | uv.lock; uv sync --all-extras |
| maturin and native wheel | Blocked by absent component | Backend retained; Cargo.toml and Rust source absent |
| Frozen/slotted/keyword-only attrs and frozendict | Implemented | Domain types, validation and serialization tests |
| Pydantic v2 at external boundaries | Implemented | JSONL/config/API models; conversions centralized |
| Strict typing and Ruff | Implemented and verified | All ty rules are errors; no ignore suppressions |
| Future-based SDK and local executor | Implemented and verified | Composed stages and unobserved-failure tests |
| Ingestion/extraction | Implemented and verified | Local JSONL, line text, basic HTML; no remote/WARC adapter |
| Exact/near dedup | Implemented and verified in reference mode | MinHash LSH candidates, exact verification, connected components |
| Quality/filter/decontamination/mix | Implemented and verified | Pure scorers, safe DSL, word n-grams, seeded retention |
| BPE/tokenize/pack | Implemented and verified in reference mode | Byte round-trip properties, tail handling, segment conservation |
| Rust fast paths, parity and Arrow FFI | Blocked by absent component | Proposed stub and parity test; no actual native result claimed |
| Deterministic cache, atomic writes and recovery | Implemented and verified | Source hashes, manifests, checksums, quarantine and restart tests |
| Persistent lineage | Implemented and verified | Source offsets/URLs, decisions, scores, clusters, mixing, token/sequence ranges |
| In-process events and persistent replay | Implemented and verified | Typed events, independent cursors, SSE resume tests |
| Redis Streams | Implemented and locally verified | Real Redis 7.4.2 replay test; Docker path remains optional |
| HTTP runs/artifacts/compare/lineage/benchmarks | Implemented draft | Generated OpenAPI/schema and API tests; not approved contract |
| Large-table WebSocket | Implemented and locally verified | Existing paging plus real Perspective binary transport with filtering/grouping/sorting |
| Perspective virtual server and Mosaic | Implemented and locally verified | Real Perspective binary protocol; restricted read-only Mosaic JSON/Arrow; teammate UI pending |
| Metrics | Implemented and locally verified | Process CPU interval percent, cumulative CPU and lifetime peak RSS samples; no invented current RSS |
| CLI/demo | Implemented and verified | Module commands work; installed entrypoint waits for maturin package |
| Tests/Hypothesis/coverage | Implemented and verified | See evidence/tests.txt and evidence/coverage.json |
| Memory/doctests/type misuse/schema drift | Implemented and verified | Dedicated evidence logs and scripts |
| Free-threaded backend | Compatibility investigation | Interpreter installs; DuckDB source build required; see final log |
| Docs/Sphinx/Furo/MyST/Sybil | Implemented | Build and executable-example logs included |
| Every public function has runnable edge examples | Partial | Public docstrings present; some examples are narrative rather than executable |
| Entry-point scorer discovery | Implemented and verified | Installed galactus.scorers factories; missing/ambiguous names fail explicitly |
| Sentinel feature | No current not-set state requires it | None represents actual nullable source fields; no compatibility shim used |
| Competitor benchmark adapters | Implemented and locally verified | All four real APIs pass restricted nonempty-filter validation; see benchmarks/results/validation |
| Full-pipeline competitor benchmarks | Not implemented/executed | No speedup claims or fabricated results |
| Mutation and CodSpeed | Focused local runs verified | BPE merge: 19 killed, 1 timeout; 1 local benchmark passed; hosted baseline absent |
| Remote object storage/MinIO | Not implemented | No S3 source adapter; no misleading MinIO passing test |
| Ray | Deferred by specification | Executor protocol permits a later implementation |
| CI, Nix, release, OIDC, attestations, SBOM | Not established | No repository/hosting supplied; do not invent badges, owners or release claims |
| RFC-first human review | Draft prepared, not approved | No merge occurred; team must review before shared-repository integration |

## Installation, demo and actual verification

Run the exact commands in the root README. `uv sync --all-extras` succeeds in the
regular Python 3.15 environment. Because the native workspace is absent, dependencies
are synchronized without installing a substitute Python-only package. The documented
PYTHONPATH/module command works without pretending a native wheel was built.

The deterministic demo exercises ingestion, exact and near dedup, score, select,
decontamination, mixing, tokenizer training, tokenization, packing, artifact persistence,
lineage, repeated execution and cache reuse. `evidence/demo.json` is an actual output.
The example produces 11 packed sequences. `evidence/tests.txt`, `coverage.json`,
`memory.txt`, `doctests.txt`, `ty.txt`, `ruff.txt` and documentation logs are the
authoritative verification records; skipped integrations are not passing tests.

The reference microbenchmark results in `evidence/benchmark.json` are measured on
the provided seven-record fixture, checked against an independent oracle. They
must not be extrapolated to web-scale throughput. All four external competitors were subsequently run on the restricted nonempty-filter task; see benchmarks/results/validation/REPORT.md. This does not cover full-pipeline comparison.
The container harness records package versions, image digest, input/output hashes,
timing scope, repeat variance and real peak RSS before allowing comparison.

Current regular suite: **73 passed, 2 skipped**, **91.20% combined coverage**.
A separate real Redis test passed. Current verification numbers are recorded in `evidence/validation-summary.json` and
its supporting logs. The Redis test and live Perspective test are executed locally;
the full free-threaded stack and Rust parity remain unverified. Mutation/CodSpeed
logs from the initial implementation remain historical results, not fresh claims
about the new integration modules.

## Compatibility and packaging decisions

Python was not downgraded. Starlette's deprecation warning for its old httpx test
client was fixed by adding httpx2, not by suppressing warnings. SQLite connections
are explicitly closed; their transaction context manager alone does not close them.
The free-threaded attempt initially failed while building DuckDB with the compiler
process killed; a lower-parallelism build was then attempted. The lower-parallelism retry was stopped before completion. The pure algorithm
suite passed separately under -X gil=0; the full stack remains unverified. Details are in `evidence/freethreaded-install.txt` and the compatibility summary.

The source requirement that one wheel serve both regular and free-threaded builds
is not asserted as fulfilled. Native ABI compatibility requires actual PyO3 metadata,
build targets and testing. The package build attempt also found no Rust toolchain; maturin
attempted a temporary installation and failed because its proxy transport lacked
socksio. Cargo.toml is independently absent. These are recorded blockers, not a
reason to replace maturin with another build backend.

## Remaining work by priority

**P0 integration:** obtain the real repository, Cargo workspace, PyO3 signatures and
Python PRD; review RFC 0001; reconcile algorithm semantics; enable native packaging;
run exact Rust/reference parity and exception/lifetime tests. The code is ready for
review, not for claiming those integrations already work.

**P1 scalability/frontend:** replace JSON payloads with typed Arrow schemas, implement
native bounded-memory indexes, agree retention/oversampling semantics, test the actual frontend against the Perspective/Mosaic adapters, measure server p95 latency on large stores and integrate
the TypeScript team's generated schema consumer. Add remote/WARC inputs if required.

**P1 verification:** run the Docker variant if required, free-threaded full-stack tests and all four
external Docker benchmark environments; expand the now-validated filtering adapters to benchmarks to equivalent dedup, BPE and pack
algorithms and realistic corpora. Publish no speedup without equivalent outputs.

**P2 engineering (shared infrastructure owned by teammate):** complete per-function executable
examples, compact lineage text storage, define GC/retention, establish reviewed
CI/CODEOWNERS, Nix pins, supply-chain scanning and trusted release infrastructure.

## Suggested pull request and review points

Suggested title: `feat: add deterministic Python reference pipeline and lineage backend`.
Use separate contract and implementation reviews in the actual repository. Explain
source identity, canonical parameter hashing, component semantics, scorer versioning,
BPE special IDs, EOS provenance, process locking and artifact-boundary recovery in
your own words. Review API additions and memory exceptions explicitly. Do not merge
the draft native stub or REST contract as though another owner had approved it.
