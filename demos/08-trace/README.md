# R8: trace packed tokens to Common Crawl

This run follows twenty Common Crawl WET files through
`ingest → decontaminate → tokenize → pack → lineage`. It accounts for all
590,913 ingested documents: 590,898 packed and 15 dropped by decontamination.
The packed output contains 325,903 sequences and 730,110 spans covering
1,329,144,088 valid tokens, including one EOS per packed document.

## Reproduce

From the repository root, put the following twenty archives under
`data/demo/common-crawl/<snapshot>/`. The full paths are listed in each
snapshot's `wet.paths.gz` at `https://data.commoncrawl.org/crawl-data/<snapshot>/`.

| Snapshot | WET file names |
| --- | --- |
| `CC-MAIN-2024-51` | `CC-MAIN-20241201162023-20241201192023-00000` through `00009`, `.warc.wet.gz` |
| `CC-MAIN-2024-46` | `CC-MAIN-20241101184224-20241101214224-00000` through `00009`, `.warc.wet.gz` |

The archives total 1,833,146,540 bytes. In the order above, the ingest manifest's
SHA-256 over the concatenated hexadecimal file digests is
`107cb0498e5a242c8cf2e5112314a400dd99f0c5e3ad0f038bc5b057cc8f6582`.
Use the [R7 tokenizer](../07-pack/README.md) at
`data/demo/r7/tokenizer/tokenizer.json` (SHA-256
`0614fe83cadab421296e664e1f48f4261fa8fef6e03e63bb75c20f38e37d07d3`).

```sh
scripts/fetch-benchmarks
cargo build --release --locked -p galactus-cli
demos/08-trace/chain.sh data/demo/r8/repro
lineage=$(find data/demo/r8/repro/lineage -name 'run-*' -type d)
target/release/galactus trace "$lineage" 0 --source
target/release/galactus trace "$lineage" \
  --doc sha256:ecb385aed979a7eb8139d7b07e6d6732d189cf471e7e09ec4d5ffaa06b2a545d:7501
```

Sequence `0` covers the first 4,096 tokens (bytes `0..9818`) of that document.
Its `decontaminate` decision is `kept`; the reverse trace returns sequences
`0` and `246516`. `--source` seeks to compressed byte `23967739` of the recorded
WET archive and compares the record's 16,408-byte text with the tokenize
input. Follow a duplicate's `representative_doc_id` with a second `--doc`
lookup to find its representative's sequences.

## Independent checks

```sh
uv venv --python 3.15 data/demo/r8/.venv
uv pip install --python data/demo/r8/.venv/bin/python \
  duckdb==2.0.1 warcio==1.8.2 pyarrow==26.0.1 tokenizers==0.23.3
py=data/demo/r8/.venv/bin/python
"$py" demos/08-trace/check_traces.py "$lineage"
"$py" demos/08-trace/check_decode.py "$lineage"
"$py" demos/08-trace/bench.py "$lineage" data/demo/r8/measurements
```

- DuckDB materialized both whole sidecars and matched indexed CLI results for
  1,000 seeded sequence traces, including order, byte offsets, decisions, and
  source locators. A separate full-scan join against the upstream pack and
  decision tables matched 100 of those sequences and 238 reverse lookups.
- Hugging Face Python `tokenizers` decoded every sequence's valid tokens.
  All 325,903 decoded strings matched their UTF-8 source slices plus EOS.
  Padding is excluded. The check applies lossy UTF-8 decoding after assembling
  the slices because a byte-level token boundary can split a character.
- `warcio` sought to the stored gzip offset for 2,237 distinct WET records
  and matched each compressed length, record ID, and text block.
- The Rust fixture covers a near-duplicate's representative, a split document,
  a decontaminated drop, a document's sequence rebuild list, and failure to
  publish a run after a checksum mismatch or a missing pin.

## Lookup latency

Apple M5, 16 GiB RAM, macOS 27.2.1, release binary. Each of 200 sequence IDs
(seed 8) ran in a fresh CLI process with `--preview 0` and without `--source`.
Cold means the first read of fresh APFS clones of the two Parquet sidecars;
warm repeats the same lookup immediately on those files. Upstream manifests
and lower-level storage caches are shared. Times are wall time inside `trace`,
including manifest open, before JSON serialization.

| Lookup | p50 | p99 |
| --- | ---: | ---: |
| Cold sidecars | 21.85 ms | 44.50 ms |
| Warm sidecars | 14.62 ms | 35.26 ms |

Parquet bytes read: 7.10 MiB at p50 and 17.17 MiB at p99 (980 and 2,902
read calls). A sequence that touches many documents makes more lookups;
the page indexes and footers are loaded separately for each of those lookups.

## Repeated lineage builds

Three cache-disabled builds from the same R7 pack, with default 256-row
batches and the default Rayon worker limit, hashed 8,179,589,022 bytes per
build. Wall time and peak RSS are from macOS `/usr/bin/time -l`.

| Run | Wall | Verify | Build | Write | Peak RSS |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 30.64 s | 1.34 s | 27.50 s | 0.61 s | 682.5 MiB |
| 2 | 31.99 s | 1.13 s | 28.99 s | 0.64 s | 638.6 MiB |
| 3 | 82.01 s | 1.43 s | 77.91 s | 1.09 s | 601.1 MiB |

All three wrote byte-identical sidecars. The third run took substantially
longer in the build phase; the measurements do not isolate the cause.
See [measurements.jsonl](measurements.jsonl) for the raw values and SHA-256
checksums, [stats.json](stats.json) for the first rebuild, and
[terminal.txt](terminal.txt) for the CLI example.

## Artifacts and limits

`lineage.parquet` is 48.7 MiB, sorted by document ID. `spans.parquet` is
11.0 MiB, sorted by sequence and token offset. Lookups use row-group ranges,
document Bloom filters, and Parquet page indexes. Each lookup still needs
metadata and some additional index reads per document. `TraceIo` counts
Parquet bytes returned to the reader, regardless of the OS cache. The run's
`events.jsonl`, `stats.json`, and manifest record progress, totals, SHA-256
digests, and absolute run paths. Reproduce the event log at
`data/demo/r8/repro/lineage/run-*/events.jsonl` with `chain.sh`.

Builds keep a ledger of the corpus's document IDs, decision summaries and
spans in memory; they stream token data and verify the sequence and document
token ranges against one another. Runs created before manifest checksums
must be rebuilt. `trace` depends on the original chain's artifacts and,
when requested, source files. Stage-specific scores and match details
remain in their original artifacts.

Byte ranges refer to the exact text passed to tokenization. They also match
the decompressed record block for unchanged UTF-8 WET documents. Lossy or
edited text has no original-byte map. Multi-record gzip members can still
be ingested; their rows have no member locator.
