# Design and developer walkthrough

## Data flow

`Source → ingest → exact_dedup → dedup → score → select → decontaminate → mix → train_tokenizer → tokenize → pack`

The tokenizer is a separate artifact consumed by tokenization and packing. Every
stage receives references and immutable parameters and returns a Future of a new
reference. The orchestrator has one worker, so earlier submitted dependencies are
resolved without worker-pool starvation. Reference computation stays in pure
functions; file handling and event persistence belong to drivers.

## Reading order

1. `types.py`: frozen, slotted, keyword-only values, distinct identifier NewTypes,
   keep/drop decisions, segment coverage invariants and tagged event variants.
2. `_reference/`: exact byte-text dedup, seeded MinHash/LSH components, byte BPE and
   streaming packing. `ops/` defines pure scorers and the safe selection DSL.
3. `_ingest.py`: strict JSONL parsing, bounded UTF-8 records, HTML extraction,
   disk-backed duplicate-ID checks and source-byte offsets.
4. `_store.py`: Arrow batches, checksum manifests, write/fsync/rename commits,
   a DuckDB run/event catalog and a process-level writer lock.
5. `client.py`: future composition, canonical stage identities, cache verification,
   reference/native selection, writing decision rows and run lifecycle handling.
6. `lineage.py`: dependency traversal, sequence lookups, document histories, cluster
   membership and reverse references. Queries stay next to the files.
7. `events.py`, `server/`: FIFO transports, durable cursors and replay, typed HTTP
   edges, paginated analytical rows and proposed API schemas.
8. `recipe.py`, `cli.py`, `examples/demo.py`: validated external configuration and
   a runnable end-to-end recipe. `benchmark.py` measures and checks the exact oracle.

## Determinism and decisions

The ID is SHA-256 of canonical JSON containing operation name, version, parameters
and ordered input IDs. JSON keys are sorted, nonfinite numbers are rejected, and
UTF-8 is explicit. Backend identity is part of parameters. Source parameters
include both the resolved path and SHA-256 of file bytes; moving a source therefore
changes its identity. Row IDs incorporate that source identity and the original ID.
Duplicate explicit IDs are errors. Missing IDs use a separate line-number namespace.

Exact dedup keeps the first identical text. MinHash uses casefolded Unicode word
shingles, independent SHA-256-derived 64-bit hashes, deterministic LSH buckets and
exact Jaccard verification of candidates. Clusters are transitive connected
components; first input member wins. LSH can miss pairs, so near-dedup is not
exhaustive all-pairs similarity. Short nonempty documents form one shingle. Two
empty shingle sets have Jaccard one. The default 16 bands × 4 rows has candidate
probability `1 - (1 - s**4)**16`; it is a draft operating point, not a tuned claim.

Quality scorers are user-selected pure callables. Cacheable scorers must be frozen
attrs instances carrying an explicit version. Their class path, version and state
enter the identity. Authors must bump versions when implementations change. A
callable depending on a clock or external mutable state violates the contract.
Selection accepts only numeric comparisons, boolean constants and and/or/not.
It never calls eval or exposes SQL.

Decontamination rejects any normalized word n-gram shared with a local benchmark
record. No n-gram crosses benchmark record boundaries. Fewer than n words cannot
match. Benchmark content hashes enter the operation ID. Mixing concatenates
sources in order and uses SHA-256 of seed/source/document to make a deterministic
retention decision. Weights are probabilities in [0,1], not target proportions;
oversampling is not implemented. Repeated document identities are collapsed.

BPE starts with byte IDs 0..255 and reserves PAD=256, EOS=257. Pair ties use numeric
lexicographic order. Pairs never cross documents during training. Sampling stops
after max_train_bytes. Encoding preserves every UTF-8 byte and produces half-open
byte offsets. A token boundary may fall inside a Unicode code point. Decode whole
documents; individual pieces of a split character need not be valid UTF-8.

Packing preserves input order and splits long documents. Segments cover every
non-padding token exactly once. EOS is attributed to its document at token offset
len(document.tokens). Padding is a suffix of token 256; valid_tokens defines the
attention mask. No artificial segment represents padding. Dropped final tails are
counted in the manifest. Exact boundaries never create an extra empty sequence.

## Persistence and recovery

Each stage writes to a private pending directory containing output rows, decision
rows or sequence segments, plus metadata. Parquet batches flush after 128 records
or 1 MB serialized content. Files and directories are fsynced before atomic rename.
Only committed directories are caches. Checksums are verified before reuse.
Corrupt outputs are quarantined and regenerated. Completed artifacts are immutable.

Runs and ordered event envelopes live in DuckDB. A failed stage does not publish
its output. On restart, abandoned pending directories are deleted and unfinished
runs become interrupted. Repeating the recipe resumes at the artifact boundary,
reusing earlier verified stages. A crash between artifact commit and catalog/event
recording leaves a reusable artifact; the next execution repairs the run reference.
There is no mid-stage checkpoint or exactly-once delivery acknowledgment.

The local EventStream uses durable storage and an in-process condition variable,
with an independent cursor per consumer. InProcessBus is a bounded FIFO transport;
RedisBus uses Redis Streams with an explicit cursor. SSE IDs are global monotonically
increasing integers, resume strictly after max(after, Last-Event-ID), and never
delete records. Network delivery is replayable; consumers should deduplicate by ID.

## Known engineering limits

- JSON payload columns simplify this reviewable alpha but are slower and less
  query-friendly than typed Arrow columns. Arrow FFI ownership and PyO3 exception
  translation need the actual native bindings.
- Reference MinHash is corpus-bounded rather than constant-memory. BPE's simple
  algorithm is deliberately an oracle. Do not publish its timing as Rust speed.
- Provenance stores full document snapshots at stages; it trades disk space for
  easy review. Compact shared text storage is future work.
- System memory is the process lifetime peak RSS from getrusage, and CPU is
  cumulative process CPU seconds, not instantaneous CPU utilization.
- Analytical table pages cap previews at 240 characters and omit full token arrays.
  Explicit document/sequence detail endpoints can return larger requested items.
- File locking is POSIX-only; Windows and network filesystems are unverified.
- Remote object storage, WARC, distributed execution, deletion/GC, access control
  for remote serving and the Perspective/Mosaic integration are not implemented.
