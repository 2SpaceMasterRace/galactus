# R1: exact deduplication

With `galactus` on your `PATH`, pass the run directory printed by
[R0](../00-ingest/README.md). Exact dedup creates a fresh run under the
destination and prints its path. To install from this checkout, run
`cargo install --locked --path crates/galactus-cli`.

```sh
galactus dedup exact data/demo/r0/run-YXUnRw data/demo/r1/
```

The stage keeps the first row for each byte-identical text, in input order.
Whitespace, case, and Unicode bytes are significant. `documents.parquet` holds
the survivors; `decisions.parquet` holds one row per input document. Dropped
rows carry `exact_duplicate` and the retained document's ID. The run also
includes `stats.json`, `events.jsonl`, and the completion manifest.

The xxHash index stores row positions instead of copies of the text. Hash
matches are compared against the representative's original bytes. A match
from an older batch may require a Parquet lookup, so distributions with many
scattered repeats can cost more than the FineWeb run below.
`--max-entries` defaults to one million distinct texts. Reaching the limit
stops the run before it publishes a manifest; this implementation does not spill
the index.

## MacBook Air M5, 16 GB

The input was the R0 artifact from FineWeb `sample-10BT` shard `014_00000`.
DuckDB independently selected the first row for each text and compared the
ordered survivor IDs, decisions, and duplicate-to-representative links.
Both runs matched all **281,664 decisions** and **281,657 survivors**. The shard
already went through FineWeb's curation and had seven exact duplicates.

| Batch rows | Kept | Dropped | Stage seconds | Documents/sec | Peak RSS |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 256 (default) | 281,657 | 7 | 2.507 | 112,331 | 104.7 MiB |
| 1,024 | 281,657 | 7 | 2.372 | 118,750 | 281.8 MiB |

Stage time includes decoding, hashing, candidate lookups, and writing and
syncing both Parquet files. RSS is from macOS `/usr/bin/time -l`.
