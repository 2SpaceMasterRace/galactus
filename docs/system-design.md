---
orphan: true
---

# Galactus system design

**Status: proposal.** Build Galactus bottom-up: Rust processes the data, Python
orchestrates the run, and the TypeScript dashboard explains the result. Each Rust
milestone must stand on its own: run it from a terminal on a real shard, inspect
the result, and save the evidence before moving on.

## Architecture

```text
TypeScript dashboard · Solid 2 · Effect 4 · Kobalte
  runs, funnels, charts, tables, dedup clusters, lineage, benchmarks
    │  typed events (replay / SSE), read-only HTTP queries,
    │  Perspective WebSocket and Arrow IPC query results
    ▼
Python · pipeline API, recipes, Local / Slurm / Ray, CLI, server
    │  PyO3 + Arrow C Data Interface for in-process batch exchange
    ▼
Rust library · readers, stages, runtime, checkpoints, lineage, events
    │                  ▲
    │                  └─ thin Rust CLI uses the same library
    ▼
Storage · local disk first; object_store for S3, GCS, R2, MinIO later
  raw files → Parquet shards, tokenizer artifact, lineage, events, manifests
```

Four decisions make the layers independently useful:

1. **Library first, thin CLI.** Argument parsing, progress bars (`indicatif`) and
   terminal formatting belong in the binary. The library owns computation,
   artifact I/O and stage execution. Python calls the same library.
2. **Arrow in memory, Parquet on disk.** Pass typed Arrow record batches between
   stages and persist sharded Parquet, initially with zstd. The Arrow C Data
   Interface can share compatible in-process buffers with pyarrow if lifetimes
   and release callbacks are correct. Parquet decoding, transformations and
   crossing a network still cost work. Serve projections and aggregates to the
   browser instead of loading entire Parquet artifacts into it.
3. **Emit typed JSON Lines from R0.** One versioned event envelope makes the same
   run replayable and streamable. Record durable progress and outcomes even when
   nobody is watching. Tabular lineage is the source for per-document detail.
4. **Give every document a stable ID.** Preserve that ID through transformations,
   record why rows were dropped, and write the mapping from packed tokens to
   source documents as part of packing.

### Repository fit

| Area | In this checkout | Proposed work |
| --- | --- | --- |
| Rust | [`galactus-kernels`](../crates/galactus-kernels/) is a pure-kernel scaffold; [`galactus-py`](../crates/galactus-py/) has an extension entry point and Arrow scaffolding. | Keep pure algorithms in `galactus-kernels`. Add `galactus-core` for schemas, readers/writers, stages, runtime, checkpoints, lineage, events and metrics when R0 needs them. Add `galactus-cli` as the native entry point. Core depends on kernels; CLI and PyO3 depend on core. |
| Python | [`client.py`](../python/galactus/client.py) has `ServiceClient`/`DataClient`, and [`cli.py`](../python/galactus/cli.py) has the Typer CLI. The reference pipeline, local store and API work without native stages. | Build `Pipeline`, block wrappers and `RunHandle` over the existing client where practical; extend `recipes.py`, `executor/`, `server/` and the existing benchmark harness. Keep Python-free execution available. |
| Web | [`web/src`](../web/src/) has Overview, Compare, Lineage and Stage features, a Benchmarks placeholder, and synthetic replay. | Keep `domain/`, `schema/generated/`, `services/`, `state/`, `features/`, `data-tools/` and `ui/`. Add production replay/live adapters and fill out the views in those layers. |
| Evidence | [`fixtures/`](../fixtures/) holds API fixtures; [`benchmarks/`](../benchmarks/) holds the comparison harness and limited validation. | Add the curation fixture and `demos/NN-name/` as milestones land. A `justfile` could bundle stable dev/run/test/bench commands later. |

[The Python design](design.md) documents the implementation that exists today,
including artifact-level resume and reference algorithms. The native ABI and
analytics interfaces are proposed in [RFC 0001](rfcs/0001-contracts.md) and
[RFC 0002](rfcs/0002-analytics-integration.md); see [integration](integration.md)
for actual server entry points. Native packing, typed Parquet, per-shard resume,
distributed workers and live end-to-end dashboard integration are targets.
Scope changes such as normalized exact dedup, Hugging Face BPE or best-fit
packing need explicit stage versions and updated parity cases: the reference
implementation currently uses byte-exact matching, its own byte BPE, and
order-preserving packing.

## A run from input to packed sequences

The order below is a representative recipe. Recipe order and policy are part
of run identity; swapping filters and dedup can change which documents survive.

```text
[Python] galactus run pipeline.py → plan a stage/partition graph → select executor
                                         │
[Rust]  read → extract if needed → language ID → exact dedup → Bloom dedup
           → MinHash → LSH shuffle → verify pairs → merge clusters → choose survivors
           → quality filters → [Python, optional] custom block → decontaminate
           → mix → sample/train BPE → encode → best-fit pack
                                         │
          tokenizer.json + packed Parquet + decisions/spans + events + manifests
                                         │
[Python] read-only server → [TypeScript] run views, charts, tables and trace
```

| Stage | Input and output | Decisions and evidence |
| --- | --- | --- |
| Read | Local paths initially; object-store URIs later. FineWeb Parquet, JSONL (plain/compressed), WET or WARC become typed raw batches. | Shard by stable file order, row group or supported record range. Split compressed input only at a verified record boundary; otherwise use whole-file shards. |
| Extract | WARC response records → decoded main text, URL, crawl date and source locator. FineWeb and WET already supply text. | Strip HTTP framing, reject non-HTML WARC responses, and record malformed, empty or short records according to policy. Compare boilerplate removal against a Python `trafilatura` baseline; use a Python extraction block if quality warrants it. |
| Language ID | Text → language and confidence. FineWeb can reuse source annotations when recipe semantics allow it. | Keep the scores and record wrong-language or low-confidence decisions when filtering. |
| Exact dedup | Text → representative of each equality class, first in canonical input order by default. | Use xxh3-128 to narrow candidates and verify equality on bytes. Default to original bytes for reference parity; offer explicit, versioned normalization of case, whitespace or punctuation if wanted. Record `exact_duplicate` and the representative. |
| Bloom dedup | URL, document or paragraph keys → first-seen items under a fixed budget. | A positive is a probable repeat. In approximate mode, record `bloom_duplicate` and its scope. Removing a paragraph modifies a document; only a rejected document reduces the document funnel. |
| Near dedup | Word or character shingles → MinHash signatures → band buckets → candidate pairs → verified edges → connected components. | Make shingle length, seed, bands and rows configurable. Keep the first member initially; optional score-based or seeded selection needs stable tie-breaking. Record `near_duplicate`, cluster and representative. |
| Quality filters | Text and metadata → rule scores, tags and survivors. | Version FineWeb rule sets and thresholds; demonstrate Gopher repetition/quality and C4-style rules where the chosen recipe calls for them. Record the rule and measured value, e.g. `dup_line_frac=0.41`. Decide whether to tag all rules or stop at the first failure. |
| Custom block | An opt-in Python filter or map receives an Arrow batch and returns a conforming batch and decisions. | Preserve IDs for retained rows and supply reason codes for rejects. Normal native stages do not need to move document bodies through Python. |
| Decontaminate | Text + versioned benchmark n-gram index (e.g. MMLU, GSM8K, HellaSwag) → tagged or accepted text. | Record benchmark ID and matched spans with a declared coordinate system. Cap or spill the index and do not form n-grams across benchmark records. |
| Mix | Multiple sources → one reproducible stream. | Phase 1 may use seeded per-source retention. Target proportions, upsampling with repetition caps and a token budget are separate semantics; define whether the budget uses estimated lengths or actual tokens after encoding. |
| Train and encode | Deterministic, bounded sample → Hugging Face `tokenizers` BPE `tokenizer.json`; reuse that artifact for parallel encoding. | Document pretokenizer and special tokens. Compare vocabulary usage and tokens per UTF-8 byte on held-out data. Keep offsets against the exact text version encoded. |
| Best-fit pack | Variable-length encoded documents → fixed-length sequences, counts and token spans. | Set EOS and padding rules and an explicit split/drop policy for oversized documents. Measure padding, dropped tokens and split rate against an order-preserving baseline. |

Further recipes (FineWeb-Edu, standalone C4 and Gopher, OpenWebText and RefinedWeb),
LSHBloom and suffix-array substring dedup are later work. Start with readable
implementations and a fixture oracle before specializing a kernel.

## Runtime, storage and the laptop budget

The initial reference machine is the fanless [13-inch MacBook Air M5](https://support.apple.com/126320):
10 CPU cores (4 super, 6 efficiency), 16 GB unified memory, 512 GB SSD and
153 GB/s advertised memory bandwidth. Target **at most 8 GB for the pipeline
processes** and **about 100 GB or less of local raw inputs**; reserve separate
space for artifacts and scratch. These are design budgets. The 8 GB target
requires byte accounting and measurement; macOS does not enforce it by default.

- **Concurrency.** Start with a single local process and use Rayon work stealing
  for CPU-bound chunks, small enough for mixed-speed cores. Set the worker limit
  once and avoid nested pools that oversubscribe the CPU. Measure steady-state
  throughput after warm-up; fanless peak burst numbers are a poor baseline.
- **Batching.** Start R0 with a synchronous reader → stage → writer path. Define
  `Stage` around typed batches and outputs; add channels when overlapping
  reading, CPU work and writing pays off. For streaming edges, bound queued
  **bytes** as well as batch counts, with a max record size. Account for retained
  Arrow buffers and per-worker scratch, Parquet row groups and compression,
  queued events, and any in-flight output. Backpressure makes upstream wait.
- **Global work.** The same batch kernels and partition rules run on disk
  locally or in a shuffle across workers. Represent shuffle, reduction and
  finalize steps explicitly in the graph; a single per-batch `Stage` interface
  cannot express all their barriers. Corpus-wide exact dedup needs a partitioned
  index or an external sort by hash and a stable representative across shards.
  Corpus-wide Bloom checks also need an ordered owner per key partition (or
  another defined ordering); merging filters after workers already made their
  decisions cannot retroactively remove duplicates.
- **Disk.** Work out scratch space from uncompressed rows and spill amplification,
  including merges. Bound open files, track bytes spilled and peak scratch use,
  and report an actionable error when disk capacity is insufficient.

| Work | Memory strategy and limits |
| --- | --- |
| Bloom | Size from distinct keys and target false-positive rate. The ideal sizing at 1% is about 9.6 bits/key with about 7 hash probes. A 1 GB bit array fits roughly 830 million distinct keys at that rate (about 895 million for 1 GiB), before overhead. Use a smaller configured budget for the demo. Fixed allocation caps memory; above the design capacity the false-positive rate rises. Report estimated occupancy and measure against known-new keys. |
| MinHash + LSH | `14 × 8 = 112` 32-bit values are 448 bytes per document, or 4.48 GB at 10 million documents. Compute the signature in a worker and immediately spill `(band, bucket_hash, doc_ordinal)`. With band implicit in the file name and two 64-bit fields, 10 million rows are 160 MB per band before overhead. Sort/merge by `(band, bucket_hash)` with a byte budget; partition by both band and bucket on a cluster so workers need not own an entire band. |
| Candidate verification and clustering | Candidate probability at Jaccard similarity `s` is approximately `1 - (1 - s^rows)^bands` under the usual independence assumptions. Show the curve for the chosen settings, and verify candidates with actual Jaccard before union. A bucket of `m` documents has up to `m(m-1)/2` pairs, so spill alone cannot guarantee linear time. Deduplicate candidate edges externally, preserve or reload the data needed for verification, and measure candidate count and bucket skew. Publish any bucket caps and their recall impact. |
| Connected components | Union by rank/size and path compression work on dense ordinals; two `u32` arrays for 10 million documents are about 80 MB before ID maps, sort buffers and overhead. Merge verified edges across all bands because a component can span multiple bands. Dense union-find grows with corpus size: set a checked domain limit for the demo, then add a disk-backed or partitioned global merge before claiming bounded memory for arbitrary corpus sizes. |
| Tokenizer training | Sample deterministically across shards and cap training bytes, documents and concurrency. A few GB of sampled text can require much more RAM to train on; choose the actual cap from measured trainer peak RSS and held-out quality. |
| Best-fit packing | Keep at most `K` open sequences in a sorted map keyed by remaining capacity and stable bin ID. Choose the tightest eligible bin in `O(log K)` per placement. When full and no bin fits, flush a deterministically chosen bin; specify flush order at shard end. Carry only bounded bins, spans and input buffers. Fix packing partitions if output must match across executors, since assigning different documents to a partition can change the packing. |

### Executor and checkpoint contract

```text
driver (Rust CLI in Phase 1; Python in Phase 2)
  ├─ plan shard tasks, partition exchanges and finalize barriers
  ├─ submit ready work through Local / Slurm / Ray
  └─ collect committed manifests and events
        │
        └─ worker: read → bounded batch work → write → commit manifest
                   Parquet shards, decisions, shuffle parts, events and metrics
```

Local runs jobs in one process initially. Slurm submits job arrays over shard
ranges, with logs and resource options per task; Ray schedules shard tasks and
can use coordinators for global steps. Global reductions cover exact dedup
representatives, LSH bucket exchange and connected components, and the sample
merge before training a single tokenizer. Shard-local stages can overlap only
where their dependencies allow it. Dataproc and Kubernetes via KubeRay are later
executor adapters.

Commit one manifest per completed stage shard or global partition. Its identity
includes ordered input artifact IDs, source snapshot and partition definition,
stage and schema versions, parameters and seed. It names output and lineage files
and records counts and checksums. A worker writes attempt-scoped files first,
then publishes an authoritative manifest last. On local disk, fsync and atomic
publish can follow the reference store's pattern; for object stores use immutable
objects and a conditional manifest create to resolve racing attempts. A file
without a valid manifest is not a checkpoint. Resume verifies committed
outputs, skips valid work and reruns incomplete work, including global tasks
whose inputs have changed. Committed counters come from manifests so retries
do not inflate totals.

Define determinism with fixed input snapshots, logical shard boundaries, stage
versions, seeds and stable ordering. Check canonical rows, sequence spans and
tokenizer output after an interrupted run. Check byte-identical Parquet too when
writer version, encoding settings, metadata and row group boundaries are fixed.
Events, metrics and wall-clock timestamps are expected to differ on resume.

## Data, lineage and event contracts

| Record | Proposed logical fields |
| --- | --- |
| Document | `doc_id`, UTF-8 `text`, nullable `url`, dataset/crawl, source object and record locator, typed language/scores where shared, extensible metadata and tags. Preserve the upstream ID separately. |
| Decision or edit | `doc_id`, stage occurrence, outcome (`kept`, `dropped`, `tagged`, `edited`), reason code and typed detail such as rule/value, matched span or representative. |
| Cluster member | `cluster_id`, `doc_id`, `representative_doc_id`, `kept`. Cluster identifiers should not depend on which union-find parent won a race. |
| Packed sequence and spans | `sequence_id`, token IDs, valid token count, and span rows with `doc_id`, document token offset, sequence offset and length. Offsets are zero-based and half-open. Cover every valid token exactly once under the declared EOS rule; padding has no document span. |
| Checkpoint | Stage/partition identity, input dependencies, counts, checksums and committed file references. |

Keep public IDs opaque and serialize as strings, consistent with the reference
SDK and safe in JavaScript. Derive document IDs from stable source identity and
an upstream record ID or locator; identical text may belong to different source
documents. Compact `u64` or dense ordinals are useful inside shuffle files and
kernels if their mapping is explicit. Scope a sequence ID to its packed artifact.

Write decisions, cluster members and spans as compact Parquet sidecars rather
than re-copying text through each stage. Keep source locators or a durable
snapshot/lookup of source text, since a URL alone may change. Use the artifact
dependency graph, partitioned/sorted sidecars and lookup indexes when needed
for `sequence → documents → decisions` and `document → sequences`. Inline a
small preview or retrieve the source on demand. Token-to-document trace comes
from the span table; exact attribution to original byte ranges after HTML
extraction or paragraph edits requires an explicit offset map across those
transformations. If that map is missing, show the document and coordinate
system the stored offsets actually describe.

### Events and live integration

Record `RunStarted`, `StageStarted`, `Progress`, `Dropped`, `ShardCheckpointed`,
`System`, `StageFinished`, `RunFinished` and `Error` as typed event variants.
Those names describe the intended information, not new wire literals. Include
run/stage/shard identity where relevant, cursor, schema version and timestamp.
Progress carries documents in/out, bytes and elapsed time; batch drop counts by
reason and keep full `doc_id` and reason records on disk. A small diagnostic
sample can carry document IDs. Sample system metrics roughly once a second:
CPU percent over the interval, current RSS, peak RSS and thread count, with
worker identity and units. Use per-core metrics only when actually collected;
current Python metrics are process-wide. An event sink can assign durable
cursors to committed events and serve replay or live data without making the
dashboard part of the pipeline's critical path. Reconnect resumes after the
last applied cursor; consumers tolerate duplicate deliveries.

The checkout has a Python `/v0/events` **SSE** endpoint, while the web adapter
targets draft `/api/events` via `EventSource`. Align path **and** envelope first;
use the same decoder for replay and live. Keep the versioned JSON Schema in
[`schemas/`](../schemas/) as the wire contract and generate Effect schemas
with `pnpm gen:schemas`. A Rust enum can drive schema generation once ownership
is agreed; `ts-rs` alone would produce TypeScript types without runtime decoding.
A WebSocket for events is a later transport option if needed. The artifact
Perspective WebSocket already has its own binary protocol; the analytics
contract also offers a Mosaic HTTP endpoint for bounded JSON or Arrow IPC
queries. Neither needs a new generic `/api/tables` socket.

### Example: follow one document

In an illustrative run, a WARC record becomes `doc_id=81723` (“How to bake bread…”).
Language ID scores it `en` at 0.97; exact dedup sees a new text; Bloom removes one
repeated paragraph and records the edit. It joins cluster `5521` with three
neighbors and survives under a configured score-based policy. The quality
filter records `dup_line_frac=0.08` against a 0.30 threshold. No benchmark n-gram
matches. Encoding yields 812 text tokens, which appear at offsets
`[1904, 2716)` in sequence `40210`, with any EOS separately attributable under
the declared rule. The Trace view follows that span back to the source and its
decisions. The Drops view shows the other cluster members as `near_duplicate`,
with links back to the representative.

## Delivery plan

Build two things in parallel: recipes tailored to FineWeb-style web data, and
general stages that work on any pretraining dataset. A stage takes its inputs
and parameters from configuration, never from FineWeb's schema.

### Phase 1 — Rust, one independently demoable milestone at a time

**Build in Rust → run on a real shard → inspect and save the demo → commit → next.**

| Milestone | Build | Demo and acceptance evidence |
| --- | --- | --- |
| R0 | Workspace entries, small `Stage` interface, local Parquet reader/writer, CLI progress, first events and stable source IDs. Ingest raw Common Crawl WET and WARC as well as FineWeb Parquet. | Read and write one FineWeb shard. Print document/byte counts and docs/sec; check typed round-trip, stable IDs across batch sizes and bounded buffers. |
| R1 | Exact dedup with xxh3-128, stable representative, decision rows. | Print rate and wall time; fixture checks same-text duplicates across batch/shard boundaries, different text and canonical order. Report the scope if the first version is shard-local. |
| R2 | Implement a small fixed-budget Bloom filter for URL/document/paragraph mode. | Chart allocated memory and measured false-positive rate for several sizes; known inserted keys must never report absent. Show paragraph edits separately from document drops. |
| R3 | MinHash, LSH partition/shuffle, verification and union-find; parallelize proven hot work with Rayon. | Show the five largest near-duplicate clusters side by side. Planted cross-shard and transitive matches land in the expected clusters; report candidate counts, spill and skew, and identical membership across worker counts. |
| R4 | FineWeb and Gopher quality rules with versioned thresholds and reasons. | Show a per-rule funnel and example accepts/rejects; use WET to exercise rules on text that was not prefiltered by FineWeb. |
| R5 | N-gram decontamination against a local benchmark set. | Count matched documents and print benchmark IDs and spans; fixtures cover exact normalized matches, nonmatches and record boundaries. |
| R6 | Sample, train and encode with Hugging Face `tokenizers`. | Save `tokenizer.json`, show vocabulary size and held-out tokens per byte; rerun with the fixed sample and settings. |
| R7 | Bounded best-fit packing and sequence spans. | Compare padding waste with naive/order-preserving packing on the same tokens and EOS policy. Report splits, drops and token conservation; check span coverage including partial bins. |
| R8 | Native `galactus trace <sequence_id>` for a chosen packed artifact. | Walk from sequence to source documents and per-stage decisions; verify document-to-sequence lookup and a drop's representative. |
| R9 | WARC reading, content decoding and HTML extraction. | Raw crawl to clean text. Compare representative pages against `trafilatura` and record the extraction quality/throughput trade-off. |

Use FineWeb first so extraction cannot block dedup, filtering, packing or
lineage. Mixing and language ID can start with fixed/reference inputs or source
annotations and gain native stages when a demo needs them. Run milestones
through the native `galactus` binary (`dedup`, `filter`, `pack`, `trace`, `stats`,
plus I/O as it lands). While the Rust binary and installed Python script share
a name, examples should use a cargo invocation or explicit binary path.

**Data and evidence.**

- Pin a [FineWeb `sample-10BT`](https://huggingface.co/datasets/HuggingFaceFW/fineweb)
  Parquet shard by dataset revision and checksum to start. Use a few shards
  totaling roughly 1–3 million documents for full pipeline, lineage and dashboard
  demos. Record actual counts; the entire `sample-10BT` split is much larger.
- Use about 20 [Common Crawl](https://commoncrawl.org/get-started) WET files from
  two crawl snapshots for uncurated extracted text, duplicate clusters and
  cross-crawl rates. Use two or three WARC files (roughly 1 GB compressed each,
  verify sizes) for the extraction demo.
- Use a roughly 1,000-document slice from the pinned FineWeb shard and a
  hand-made duplicate fixture with known results for fast tests. Include
  unrelated lookalikes, transitive chains, repeated paragraphs and cross-shard
  duplicates. Record source and attribution for redistributed data; keep bulky
  raw shards, outputs and spill files out of Git.
- Save `demos/NN-name/command.sh`, `terminal.txt` and `stats.json`, plus a replay
  log or a reference to it. Capture input revisions/checksums, counts and bytes,
  Git revision, config/seed, hardware, worker limit, elapsed time, throughput,
  peak RSS, spill and output checksums as applicable. Include a bounded artifact
  sample or immutable pointer if the demo needs tables as well as events.

**Claude Code workflow.** One milestone per session; use plan mode first,
approve the scope, then implement. Example:

> We are on R3. Read `AGENTS.md`, `docs/system-design.md`, and the current Rust
> crates. Plan MinHash + LSH + union-find: batch inputs, shingle size, seed, bands
> and rows, shuffle and merge, emitted events, and drop records. The planted
> duplicate fixture must cluster correctly across shards. Plan a
> `galactus dedup --minhash` command that runs on a Parquet shard and shows the
> five largest clusters side by side. Wait for approval before writing code.

Run the command on the pinned shard after implementation, inspect the displayed
clusters and save the evidence before starting the next milestone.

### Phase 2 — Python orchestration

- Use PyO3 and maturin (`uv sync`) for thin native block wrappers. Agree on the
  actual Arrow ABI with the existing `_backend.py` and `_core.pyi` contracts;
  test buffer ownership and release across the boundary, GIL behavior, exception
  mapping with stage/shard context, and reference parity where semantics match.
- Propose `Pipeline([...blocks]).run()` for a blocking call and `submit()` for
  a `RunHandle` with status, result, an awaitable interface and async events.
  Add `run.trace(sequence_id)` and `run.why(doc_id)` over shared lineage queries.
  Keep recipes as ordinary versionable Python. Provide `@g.filter`, `@g.map` and
  custom reader/writer interfaces with the same schema and decision contract.
- Ship Local first; use the same task descriptors and artifact contract for
  Slurm and Ray. Demonstrate a notebook running the shard pipeline and showing
  Arrow/pandas results, then run the same recipe on a real cluster.
- Extend the existing read-only Python server with aligned run history, stage
  stats, events, table projections, trace and benchmark endpoints. Commands such
  as `galactus run pipeline.py`, `galactus ui`, `galactus trace` and
  `galactus bench` describe the proposed UX; the current CLI uses JSON recipes
  and commands including `serve`, `lineage` and `benchmark`.
- Extend comparisons against DataTrove, Data-Juicer, Dolma and NeMo Curator using
  the same input and documented equivalent work. The
  [current benchmark report](../benchmarks/results/validation/REPORT.md) covers
  nonempty-document filtering only.

### Phase 3 — TypeScript dashboard

Start with recorded Rust `events.jsonl` and read-only projections of Parquet
outputs. Some views need an R8 artifact or a small exported projection as well
as the log. Keep synthetic fixtures labeled separately from recorded demos.
Add live delivery after replay validates the schemas and the interaction flow.

| UI area | Planned behavior |
| --- | --- |
| Services and state | Effect services for event replay at selectable pace, reconnect/backoff/resume, API lookups and Perspective. Features consume state atoms; data-tool adapters own third-party chart/table integrations. Reuse Solid 2, Effect 4 and Kobalte UI. |
| Runs and live view | Past/live status, durations, config and totals; uPlot for throughput and resource time series; keep/drop funnel (Mosaic/Observable Plot where useful); shard grid showing checkpoint progress. |
| Tables and explorers | Perspective for filter/sort/pivot over server-side projections, with bounded results even when artifacts contain millions of rows. Show largest duplicate clusters side by side, highlight differences, and summarize drops by stage/rule with examples. |
| Trace and compare | Navigate sequence spans to documents, their decisions and source links; follow reverse references. Compare executions and plot benchmark time, memory and throughput. |

The dashboard reads artifacts and events. For the live demo, open an active run,
show the funnel, throughput, CPU and memory, then click a packed sequence and
trace it to source documents.

## What the demo proves

| Property | Evidence to collect |
| --- | --- |
| Correctness | Known-answer dedup, filter and decontamination fixtures; verify counts, survivors, cluster membership and token span coverage. |
| Efficiency | Steady-state throughput, wall time, peak RSS and CPU time. Report docs/sec and the configured worker count; include docs per CPU-second or docs/sec per allocated core with the denominator stated. These numbers are specific to the workload and machine. |
| Bounded memory | Run 1×, 2×, 4× and 8× distinct input partitions at fixed memory settings. Measure worker and total pipeline memory across the run, with spill and disk usage alongside it. Doubling the same rows changes dedup rates and can hide state growth. Exercise skew separately. |
| Scaling behavior | Plot runtime as input grows, with drain time, bytes shuffled and candidate counts. Look for near-linear behavior on the chosen data; skewed buckets, external sorts and training have their own costs. |
| Recovery | Kill a process after a completed checkpoint and during an unfinished write. Restart, check which shards were skipped, and compare canonical outputs with a clean run. |
| Traceability | Walk from a packed span to source/decisions and back. Verify a removed cluster member links to the survivor. |
| Portability | Run the same recipe with fixed logical partitions through Local, Ray and Slurm as they land. A laptop Ray run validates the executor path; a multi-node run measures shuffle network traffic, skew, global barriers, storage bandwidth and retry overhead. |

### Ten-minute interview runbook

1. **Live pipeline (3 min).** Start a preflighted FineWeb slice that completes in
   minutes. Watch throughput, retention and recorded CPU/RSS. Keep the full
   roughly one-million-document run as a prepared recording.
2. **Raw-crawl dedup (2 min).** Show clusters from the WET runs and cross-crawl
   duplicate rates, with the denominator and crawl membership visible.
3. **Scale (1 min).** Show the prepared 1×/2×/4×/8× chart, including peak memory,
   scratch use and time, with measured values.
4. **Recover (1 min).** On a disposable run, send `kill -9` after the first
   checkpoint, restart, and show skipped work and the output comparison.
5. **Trace (1 min).** Click a sequence, then a document, and explain the decisions
   or edits it went through.
6. **Compare (1 min).** Show precomputed Galactus versus DataTrove MinHash
   numbers on the same files and machine. Record input order, worker count,
   shingle/banding settings, verification and representative policy,
   output overlap, wall time and peak RSS. Call out semantic differences.
7. **Ray (1 min).** Show the same recipe through a local `ray start --head`
   session and, if available, show separately labeled real multi-node results.

Pre-bake the expensive runs and keep a replay plus matching table projections as
a fallback. Plug in power, close competing applications, record the worker count
and repeat runs after warm-up. If a result exceeds the 8 GB target or shows a
nonlinear section, show where and why; the plot is evidence, rather than a
promise.

**Interview takeaway:** The laptop demonstrates correctness, recovery and
measured resource use. The same partitioned computation can run on more
machines; a real cluster run shows what shuffles, skew and global reductions
cost at that scale.
