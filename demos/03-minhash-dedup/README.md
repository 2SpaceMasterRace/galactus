# R3: MinHash near-duplicate deduplication

Input: 20 raw Common Crawl WET files, the first 10 of `CC-MAIN-2024-51` and
the first 10 of `CC-MAIN-2024-46`, ingested through R0 into one run. Raw
crawl text, not FineWeb, which is already near-deduplicated.

```sh
galactus ingest data/demo/common-crawl/CC-MAIN-2024-51/*.warc.wet.gz \
  data/demo/common-crawl/CC-MAIN-2024-46/*.warc.wet.gz data/demo/r0-cc/
galactus dedup minhash data/demo/r0-cc/run-UNilTH data/demo/r3/
```

```text
MinHash dedup
Read: 590,913
Kept: 559,849
Dropped: 31,064
Clusters: 16,236
Candidates: 128,488
Pairs compared: 849,256
No shingles: 4,058
Largest bucket: 714
Elapsed: 42.59 s (signatures 20.64, verify 11.15)
Throughput: 13,874/s
```

The default threshold is 0.9 until R9's extraction runs ahead of this stage
(see [Choosing the threshold](#choosing-the-threshold)). At 0.75 the same
corpus drops 59,520 documents in 31,182 clusters; the checks and tables below
were run at 0.75 unless they say otherwise.

## What it does

1. **Shingles.** Normalize as datatrove's `simplify_text` does with
   FineWeb's defaults (lowercase, numbers to `0`, punctuation to spaces,
   collapse whitespace, strip accents), split on spaces, hash each run of 5
   words with xxh64. Documents under 5 words have no shingles and are kept,
   as in datatrove.
2. **Signatures.** 112 minimums under seeded multiply-shift hash functions,
   in 14 bands of 8. Each band hashes to one key.
3. **Candidates.** (key, band, document) rows, 16 bytes each, are sorted in
   memory up to `--memory-mib` and spilled as sorted runs past it, then merged.
   Documents sharing a key are unioned.
4. **Exact Jaccard.** Inside each candidate cluster, every pair of distinct
   shingle sets is compared, as Olmo 3 does; identical sets join without a
   comparison. Pairs at or above `--threshold` (default 0.9) are unioned again.
   `--threshold 0` trusts the bands, as FineWeb does.
5. **Keep the smallest `doc_id`** of each final cluster, as Spark pipelines
   do. FineWeb keeps whichever document union-find leaves as root.

`decisions.parquet` gives every clustered row its `cluster_id`; dropped rows
carry `near_duplicate` and the kept row's `representative_doc_id`.
`--sample-pairs N` also writes `pairs.parquet`: N candidate pairs per 0.1
similarity band, with both texts, for choosing the threshold.

Two documents with Jaccard `s` share a band with probability
`1 - (1 - s^8)^14`: 5.3% at 0.5, 56% at 0.7, 77% at 0.75, 92% at 0.8, 99.96%
at 0.9.

## Is it right

**Against the theoretical curve, by brute force.** The first 5,000 documents,
all 12,497,500 pairs, exact Jaccard per pair:

```sh
GALACTUS_SLOW_TESTS=1 GALACTUS_MINHASH_RUN=$PWD/data/demo/r0-cc/run-UNilTH \
  cargo test --release -p galactus-core --test minhash_real -- --nocapture
```

| Jaccard | Pairs | Share a band | Curve | Same final cluster |
| --- | ---: | ---: | ---: | ---: |
| 0.00–0.35 | 12,193,061 | 0 | ≤ 0.0017 | 0 |
| 0.35–0.40 | 63 | 0.0159 | 0.0057 | 0 |
| 0.40–0.45 | 56 | 0 | 0.0143 | 0 |
| 0.45–0.50 | 78 | 0.0897 | 0.0384 | 0 |
| 0.50–0.55 | 89 | 0.0337 | 0.0650 | 0 |
| 0.55–0.60 | 36 | 0.1667 | 0.1571 | 0 |
| 0.60–0.65 | 24 | 0.5000 | 0.2894 | 0 |
| 0.65–0.70 | 31 | 0.6129 | 0.4630 | 0 |
| 0.70–0.75 | 50 | 0.5600 | 0.6869 | 0.4200 |
| 0.75–0.80 | 32 | 0.8125 | 0.8968 | 0.9375 |
| 0.80–0.85 | 17 | 1 | 0.9675 | 1 |
| 0.85–1.00 | 854 | 1 | ≥ 0.9962 | 1 |

Every bucket is within four standard deviations of the curve. Recall at or
above 0.75 is 99.78%. Below 0.75 no pair is clustered by its own similarity;
the 0.70–0.75 pairs that share a cluster got there through a chain of pairs
above it.

**Against datatrove**, FineWeb's MinHash pipeline (`MinhashConfig()`
defaults, spaCy tokenizer), on the same 5,000 documents:

| Galactus | Pairs in both | Only datatrove | Only Galactus |
| --- | ---: | ---: | ---: |
| `--threshold 0` (bands only, like datatrove) | 958 | 48 | 34 |
| `--threshold 0.75` | 922 | 84 | 0 |

With bands only, all 82 disagreements have exact Jaccard between 0.38 and
0.77: the steep part of the curve, where two different hash families decide
by chance. With the Jaccard check, every pair Galactus clusters, datatrove
clusters too; datatrove's extra 84 pairs are 0.41–0.77, nearly all below the
threshold it never checks. The few at 0.75–0.77 differ in tokenization
(spaCy against spaces).

**Planted cases and invariance.** Tests plant exact and normalized copies and
an A→B→C chain (A–B and B–C at 0.82, A–C at 0.66) across row groups, and
check the known clusters; a property test compares the stage with a
brute-force model on random documents; another checks identical decisions
across thread counts, batch sizes and spill budgets. On the full 590,913
documents, `--threads 2 --batch-rows 1000 --memory-mib 16` (8 spilled runs,
125 MiB) gives decisions identical to the defaults.

## Clusters

The five largest, with the least similar pair inside each:

| Size | What | Least similar pair |
| ---: | --- | ---: |
| 713 | `404 Not Found nginx` on generated spam domains | 1.0 |
| 416 | "One moment, please... Loader Please wait while your request is being verified" | 1.0 |
| 403 | The same bot check without "Loader" | 1.0 |
| 232 | Cloudflare email protection pages | 0.794 |
| 191 | phpBB FAQ pages on different forums | 0.668, joined by a chain |

## Choosing the threshold

`--sample-pairs 20` on this corpus, examples per band:

| Jaccard | Pair |
| ---: | --- |
| 1.00 | Two `404 Not Found nginx` pages |
| 0.92 | The same university directory page, crawled twice |
| 0.90 | Two different Yahoo articles under the same block of inline CSS |
| 0.81 | Two different T-shirts in one shop |
| 0.77 | Search results on two different photographers' archives |
| 0.73 | Two different property listings on one real estate template |
| 0.63 | Two Royal LePage listings |

WET text is the crawler's own extraction with every menu and footer kept, so
a shared site template alone reaches 0.7–0.9. FineWeb runs trafilatura
extraction first and only then MinHash. Until R9's extraction runs ahead of
this stage, a threshold here also measures template overlap, and 0.75 drops
some distinct pages built on the same template. The default is 0.9 until then.

## Against datatrove, one WET file

`CC-MAIN-2024-51` file `00000`, 29,385 documents, same settings (5-word
shingles, 14 × 8, seed 1). datatrove's multiprocessing pool fails in this
sandbox, so its four stages ran in one process; compare it with
`--threads 1`.

| Run | Seconds | Peak RSS | Dropped |
| --- | ---: | ---: | ---: |
| datatrove, one process | 174.7 | 1,578 MiB | 1,066 |
| Galactus `--threads 1` | 4.46, 4.46 | 188 MiB | 453 |
| Galactus, all cores | 1.73 | 192 MiB | 453 |
| Galactus `--threshold 0`, all cores | | | 1,099 |

datatrove spends 172.9 of its 174.7 seconds computing signatures in Python
with spaCy tokenization.

Pair by pair, every pair Galactus clusters at 0.9, datatrove clusters too.
datatrove clusters 1,536 more, with exact Jaccard 0.31–0.90 and a median of
0.68: pages that share a template, which it merges because it never checks.
With `--threshold 0` both trust the bands: 3,047 pairs agree, 427 are only
in datatrove's clusters and 561 only in Galactus's. Both sets have a median
near 0.57, the steep part of the curve where the two hash families decide by
chance. The few below 0.4 on either side join through chains of closer
pairs.

## Time and memory, MacBook Air M5, 16 GB (4 performance + 6 efficiency cores)

| Run | Seconds | Peak RSS |
| --- | ---: | ---: |
| defaults | 45.5 – 48.6 | 934 – 937 MiB |
| `--threads 2 --batch-rows 1000 --memory-mib 16` | 66.8 | 1,038 MiB |

Signatures take 24–26 s: normalization and Unicode lookups first, then 112
multiply-shifts per shingle. A fanless Air slows as it heats, so runs spread
by about 10%. Memory is 8.2 million band rows (131 MiB) and the shingle sets
of the 128,488 candidate documents: 143.8 million shingles stored as the top
32 bits of each hash (575 MiB). A false 32-bit match between two sets of
2,600 shingles has a chance of about 0.08% and moves their Jaccard by at most
1/2,600. Verification makes 849,256 comparisons in 12.6 s, including a second
read of the text.
