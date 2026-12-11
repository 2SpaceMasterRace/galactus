# R2: Bloom filter deduplication

With `galactus` on your `PATH`, pass the run directory printed by
[R0](../00-ingest/README.md). Bloom dedup writes a new run under the
destination and prints its path.

```sh
galactus dedup bloom data/demo/r0/run-YXUnRw data/demo/r2/ --field paragraph --filter-mib 16
```

```text
Bloom dedup (paragraph)
Read: 281,664
Kept: 281,652
Dropped: 12
Edited: 45,534
Paragraphs cut: 107,019
Filter: 16.0 MiB
Bits/key: 31.4
Est. FP: 0.0040%
Elapsed: 2.67 s
Throughput: 105,570/s
```

`--field` picks the key:

- `document`: the full text. Same job as R1, but approximate and with flat memory.
- `url`: the raw URL. Rows with no URL pass through.
- `paragraph`: each nonblank line. FineWeb's text comes from trafilatura,
  which writes one paragraph per line, so this is its paragraph unit. Repeated
  lines are cut from the document. The document is dropped only if every line
  was a repeat.

`decisions.parquet` has one row per input document. Dropped rows carry
`bloom_duplicate`. Edited rows stay in the output and carry
`bloom_paragraph_removed` and a `paragraphs_removed` count, so edits and drops
are counted separately. There is no representative ID: a Bloom filter knows
that a key has probably been seen, not where.

A false positive drops content that was new. `--filter-mib` sets the memory
and is the only sizing knob. `--count-false-positives` also keeps an exact set of 128-bit key
hashes and counts the filter's false positives. That set grows with the number
of distinct keys, so it's for sizing, not for production runs.

## Sizing on FineWeb

Input: the R0 artifact from FineWeb `sample-10BT` shard `014_00000`, with
281,664 documents, 4,379,268 nonblank lines and 4,272,281 distinct lines. The
64 MiB run had no false positives, so its 106,987 cut lines are the true
repeat count.

| Filter | Bits per distinct key | Estimated FP at end | Measured FP | False positives | Lines cut | Docs edited | Docs dropped |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 MiB | 2.0 | 87.2% | 37.2% | 1,589,018 | 1,696,005 | 183,351 | 18,720 |
| 2 MiB | 3.9 | 34.0% | 8.67% | 370,505 | 477,492 | 130,943 | 986 |
| 4 MiB | 7.9 | 3.58% | 0.665% | 28,427 | 135,414 | 61,060 | 65 |
| 8 MiB | 15.7 | 0.144% | 0.0239% | 1,023 | 108,010 | 46,205 | 12 |
| 16 MiB | 31.4 | 0.0040% | 0.00075% | 32 | 107,019 | 45,534 | 12 |
| 64 MiB | 125.7 | 0.000004% | 0 | 0 | 106,987 | 45,513 | 12 |

The estimate describes the filter at the end of the run: the chance that the
next new key reports as seen. The measured rate averages over the whole run,
and early keys met an emptier filter, so the measured rate comes in lower. Size
for the estimate: it's the rate the last documents experience. For this shard,
8 MiB costs about a thousand wrongly cut lines and 16 MiB costs 32.

Document field at 64 MiB dropped 7 rows with no false positives. Since a Bloom
filter never misses a repeat, those are exactly R1's seven duplicates. URL
field dropped 9.

## Time and memory, MacBook Air M5, 16 GB

| Run | Stage seconds (3 runs) | Peak RSS |
| --- | ---: | ---: |
| paragraph, 16 MiB | 2.65 – 2.67 | 92.7 – 97.0 MiB |
| paragraph, 16 MiB, `--count-false-positives` | 3.09 | 332.3 MiB |
| document, 64 MiB, `--count-false-positives` | 2.49 | 151.0 MiB |

That's about 106,000 documents and 1.65 million lines per second. R1 takes
2.4–2.5 s on the same shard, so decoding and writing Parquet dominate both
stages, not the filter. Stage time covers decoding, hashing, editing text, and
writing and syncing both Parquet files. RSS is from `/usr/bin/time -l`. The
exact set adds about 240 MiB for 4.3 million distinct lines.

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
