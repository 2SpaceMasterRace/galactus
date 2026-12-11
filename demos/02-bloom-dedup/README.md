# R2: Bloom, URL and line deduplication

With `galactus` on your `PATH`, pass the run directory printed by
[R0](../00-ingest/README.md). Each command writes a new run under the
destination and prints its path. `decisions.parquet` has one row per input
document.

```sh
galactus dedup bloom data/demo/r0/run-YXUnRw data/demo/r2/
galactus dedup url   data/demo/r0/run-YXUnRw data/demo/r2/
galactus dedup lines data/demo/r0/run-YXUnRw data/demo/r2/
```

## `bloom`: exact text, flat memory

Same job as R1, approximate. A later document whose text the filter has
probably seen is dropped with `bloom_duplicate`. There is no representative
ID: a Bloom filter knows that a text has probably been seen, not where. A
false positive drops a document that was new. `--filter-mib` (default 64) is
the only sizing knob: about 11 bits per distinct document gives 1%.
`--count-false-positives` also keeps an exact set of 128-bit text hashes and
counts the filter's false positives; the set grows with distinct documents,
so it is for sizing, not production.

On the FineWeb shard below, 64 MiB drops 7 documents with no false
positives. A Bloom filter never misses a repeat, so those are exactly R1's
seven duplicates.

## `url`: newest copy of each URL

The same URL crawled twice keeps the copy with the latest `date`, the way
crawl snapshots are merged. Dropped rows carry `url_duplicate` and the kept
copy's `representative_doc_id`. Ties and rows without a date keep the earliest
copy; rows without a URL are kept. Dates are RFC 3339 UTC, as in FineWeb and
Common Crawl, or bare `YYYY-MM-DD`. Two passes: the first builds a map from
URL hash to the newest row, about 100 bytes per distinct URL.

## `lines`: Llama 3 line dedup

Llama 3 removed lines that appear more than 6 times in each bucket of 30
million documents: navigation, cookie banners, share buttons. `--max-repeats`
(default 6) and `--bucket-docs` (default 30,000,000) set those numbers. A line
is a nonblank line without its ending. Each bucket is read twice, once to
count lines by 64-bit hash and once to cut them. Edited rows carry
`duplicate_lines_removed`, rows whose every line was cut are dropped with
`duplicate_lines_only`, and `lines_removed` counts both. Memory grows with
distinct lines per bucket, about 30 bytes each.

FineWeb is already filtered, so the rule has little left to find. Raw Common
Crawl text is another matter:

| Input | Documents | Lines | Lines removed | Edited | Dropped |
| --- | ---: | ---: | ---: | ---: | ---: |
| FineWeb `sample-10BT` shard `014_00000` | 281,664 | 4,379,268 | 47,583 (1.1%) | 23,410 | 0 |
| Common Crawl WET `CC-MAIN-2024-51` file `00000` | 29,385 | 5,493,711 | 1,997,191 (36%) | 28,297 | 134 |

## Time and memory, MacBook Air M5, 16 GB

FineWeb shard as above, 281,664 documents, defaults, three runs each. RSS is
from `/usr/bin/time -l`.

| Run | Stage seconds | Peak RSS |
| --- | ---: | ---: |
| `bloom` | 2.32 – 2.36 | 142 – 146 MiB |
| `bloom --count-false-positives` | 2.36 – 2.45 | 158 – 160 MiB |
| `url` | 2.35 – 2.42 | 156 MiB |
| `lines` | 3.84 – 3.90 | 338 – 351 MiB |

R1 takes 2.4–2.5 s on the same shard, so decoding and writing Parquet dominate
`bloom` and `url`. `lines` reads the text twice and holds 4.27 million
distinct line hashes.

## The filter itself

The kernel is a split-block Bloom filter. Each key touches one 32-byte block,
which is one memory access, where a classic Bloom filter makes about seven
scattered ones. The cost is more bits per key at the same rate: about 11 bits
per key for 1%, against 9.6 for a classic filter. The calibration test inserts
known keys and then queries keys it never inserted:

```sh
cargo test --release -p galactus-kernels --test bloom -- --nocapture
GALACTUS_SLOW_TESTS=1 cargo test --release -p galactus-kernels --test bloom sizes -- --nocapture
```

| Bits per key | Estimated | Measured | Classic Bloom |
| ---: | ---: | ---: | ---: |
| 4 | 32.60% | 32.71% | 14.69% |
| 6 | 9.91% | 9.85% | 5.61% |
| 8 | 3.29% | 3.26% | 2.16% |
| 10 | 1.26% | 1.27% | 0.82% |
| 12 | 0.536% | 0.551% | 0.314% |
| 16 | 0.130% | 0.130% | 0.046% |
| 24 | 0.0163% | 0.0163% | 0.0010% |

At 10 bits per key, the measured rate stays between 1.25% and 1.26% for
filters of 1, 4, 16 and 64 MiB.
