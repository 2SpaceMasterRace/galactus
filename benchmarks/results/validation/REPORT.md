# Galactus competitor validation report

**All four competitor adapters passed this scoped validation.** All 15 engine/fixture
cases passed: five engines on a 10,000-document input, an empty input, and eight edge
records. Each case had one correctness-checked warmup and seven measured repetitions.
No output mismatches occurred. This does not complete full-pipeline benchmarking.

## Task and results

The operation is **nonempty ASCII document filtering**. Inputs are empty strings
or ASCII alphanumeric words separated by a single space. The independent oracle
keeps a record if its text is nonempty. Every decision at every input position is
compared exactly on each repetition, not just the aggregate kept count.

The main input has 3,716,269 bytes and 10,000 records. All engines
kept **8,571** and dropped **1,429**. The edge input includes empty text, one letter,
a numeric token, multiple words, a 10,000-character word, and duplicate text. All
engines kept seven of its eight records. Empty datasets returned zero decisions.

| Engine | Version | Validation | Kept | Median batch time, ms | Population SD, ms | Peak process RSS, MiB |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| galactus-reference | 0.1.0a2 source | Pass | 8,571 | 107.373 | 7.024 | 30.3 |
| datatrove | 0.10.1 | Pass | 8,571 | 6.189 | 0.904 | 64.3 |
| dolma | 1.2.1 | Pass | 8,571 | 10.248 | 2.369 | 97.3 |
| data-juicer | 1.6.3 | Pass | 8,571 | 36.340 | 7.415 | 238.3 |
| nemo-curator | 1.4.0 | Pass | 8,571 | 15.945 | 0.969 | 156.9 |

Timings measure the complete 10,000-record adapter call. Imports, toolkit setup,
and JSON input parsing are excluded. Document/batch construction and scoring are
included. Peak RSS includes interpreter and import overhead and is not an
incremental memory cost for the filter.

## What the timings mean

These adapters have equivalent keep/drop outputs on this restricted domain but do
**different amounts of work**: Galactus computes word counts and constructs frozen
domain documents; DataTrove executes a length predicate; Dolma produces character
length spans; Data-Juicer computes batched length statistics; NeMo scores word counts.
The numbers characterize these calls. They do not rank the libraries as complete
data pipelines, measure Rust throughput, or support a production speedup claim.
Galactus runs Python 3.15.2; competitors run Python 3.11.18.

## Execution conditions

- CPU: INTEL(R) XEON(R) PLATINUM 8573C; each process pinned to CPU 0.
- Platform: Linux-6.18.64-x86_64-with-glibc2.41.
- Timed runs execute sequentially, with common BLAS/OpenMP thread settings of one.
- Each competitor uses a separate virtual environment with exact installed-version
  snapshots in `ENGINE.requirements.txt`; package sets are checked before and after
  execution to detect automatic dependency changes.
- Each process uses Linux user/network namespaces. The host has no Docker runtime.
  There is no Docker image digest or cgroup memory cap, so this is a documented
  local validation fallback rather than the specification's final Docker experiment.
- NeMo uses CPU-only PyTorch; no GPU or model inference is involved.

## Dependency fixes and warnings

DataTrove's filter package required regex beyond its base dependencies. Data-Juicer's
base imports needed Ray; this was installed before final measurement and is frozen
in its environment snapshot. No competitor source or algorithm was replaced.
Dolma emits an NLTK resource-download warning during import. The character-length
adapter needs no such resource, completed offline, and passed all cases. The
warning is retained in stderr logs; no proxy-security setting was weakened.

## Integrity

Main input SHA-256:
`7cc27e4af5840c1c57b5c1e82d8062ae0677b7f77b3987af88ea30d7cdfebc76`

Shared decision-vector SHA-256:
`5a724d02cbb62f4f6cfab1d21dc047dffa075c5fa5a47184bc07c256b2215b7a`

`summary.json` contains all 15 records, raw repeat durations, process memory,
software versions, input/output hashes and limitations. The worker, runner, inputs,
logs and environment snapshots are included. The runner independently recomputes
the expected decision hash. Two regression tests for actual-output hashing, empty
inputs and rejection of out-of-domain input passed; Ruff and strict ty also passed.

## Reproduction

Use the updated `benchmarks/README.md`. Restore each competitor snapshot into its
own Python 3.11 environment; the NeMo snapshot requires the official PyTorch CPU
index. Keep Galactus on Python 3.15. On Linux run:

```sh
PYTHONPATH=python uv run python benchmarks/run_validation.py --count 10000 --repeats 7
```

For the final prescribed container setup, use `benchmarks/run_containers.py` with
built images pinned by digest. Those Docker runs have not been claimed as executed.

## Remaining benchmark work

The completed work validates the four installed filtering adapters. It does not
validate equivalent deduplication, contamination, tokenization or packing pipelines,
large real corpora, scaling across core counts, or Galactus's native Rust performance.
Those experiments need aligned semantics and, for native comparisons, the connected
Rust core. The Rust teammate's integration and CI/CD work has not been modified.
