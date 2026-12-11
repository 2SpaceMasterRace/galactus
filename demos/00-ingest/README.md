# R0: ingest a FineWeb shard

Run the library and CLI tests without downloading a dataset:

```sh
cargo test --locked -p galactus-core -p galactus-cli
```

Run from the repository root with the
[FineWeb shard](https://huggingface.co/datasets/HuggingFaceFW/fineweb/resolve/9bb295ddab0e05d785b879661af7260fed5140fc/sample/10BT/014_00000.parquet)
at `data/demo/fineweb/014_00000.parquet`:

```sh
cargo build --release --locked -p galactus-cli
/usr/bin/time -lp target/release/galactus ingest \
  data/demo/fineweb/*.parquet data/demo/r0/
```

The last path is the destination parent. The command ingests the input paths in
argument order and prints the new `run-*` directory. It writes
`documents.parquet`, `stats.json`, and `events.jsonl` there. `manifest.json`
appears when the run is complete. Earlier single-file commands with `--output`
still work when an exact run directory is needed.

`--limit 35208` runs the first eighth of this shard. `--batch-rows 1024`
increases the read batch from the default of 256.

## MacBook Air M5, 16 GB

Input: 574,962,194 bytes of Snappy Parquet, SHA-256
`7168f92a680b3e28155a6b654ebf235b19bf4d2ab35f91dbab3fb47cbd629a8e`.
All five full runs wrote 281,664 documents and 862,623,969 UTF-8 text bytes.
DuckDB compared all nine source columns against the original in row order and
checked each `doc_id` and `source_row`: zero mismatches in any run.

| Rows | Batch rows | Ingest seconds | Documents/sec | CLI wall seconds | Peak RSS |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 281,664 | 1,024 | 2.492 | 113,025 | 3.20 | 263.6 MiB |
| 281,664 | 256 | 2.454 | 114,792 | 2.69 | 102.8 MiB |
| 35,208 | 256 | 0.312 | 112,771 | 0.55 | 80.2 MiB |
| 281,664 | 1,024 | 2.449 | 114,989 | 2.69 | 264.4 MiB |
| 281,664 | 256 | 2.416 | 116,581 | 2.65 | 103.0 MiB |
| 281,664 | 256 (default) | 2.985 | 94,370 | 3.76 | 105.4 MiB |

Ingest time includes Parquet decoding, adding row IDs, Zstd encoding, and
syncing the output data. The command hashes the full source separately
(0.218–0.378 seconds in these runs), including for a prefix. Peak RSS is from
macOS `/usr/bin/time -l`. The 256-row batch used about 60% less peak RSS than
the 1,024-row batch on this shard.

## Raw Common Crawl

The format comes from the extension. `.warc.wet.gz` gives one row per
conversion record, with `text`, `id`, `url`, `date` and `language`.
`.warc.gz` gives one row per HTTP response, with the raw payload in `body` and
its `content_type`; turning HTML into text is R9's job. One format per run.

| Input | Rows | Content | Stage seconds | Peak RSS |
| --- | ---: | ---: | ---: | ---: |
| 1 WET file, `CC-MAIN-2024-51` `00000` | 29,385 | 239.4 MiB | 1.13 | 84 MiB |
| 20 WET files, `CC-MAIN-2024-51` and `-46` `00000`–`00009` | 590,913 | 4,700.9 MiB | 23.75 | not measured |
| 1 WARC file, `CC-MAIN-2024-51` `00000` | 30,051 | 4,658.7 MiB | 11.92 | 1,034 MiB |
