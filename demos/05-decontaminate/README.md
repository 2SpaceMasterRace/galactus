# R5: decontamination against MMLU, GSM8K and HellaSwag

Input: the R3 run of 20 raw Common Crawl WET files (`CC-MAIN-2024-51` and
`CC-MAIN-2024-46`, 590,913 documents, 4.93 GB of text). Run from the
repository root:

```sh
scripts/fetch-benchmarks
cargo build --release --locked -p galactus-cli
target/release/galactus decontaminate data/demo/r0-cc/run-UNilTH data/demo/r5/runs
```

```text
Read          590,913
Kept          590,898
Dropped            15
Contaminated       15
Matches            52
N-gram       13 words
Index        1,345,791 n-grams

Benchmark  Split       Records  Too short  Matched  Documents
mmlu       dev             285         32        1          1
mmlu       validation    1,531        174        6          5
mmlu       test         14,042      1,585       25         11
gsm8k      test          1,319          0        0          0
hellaswag  validation   10,042          4        2          3
```

## What it does

1. **Benchmark records.** One text per record: question, a space, then the
   correct answer (MMLU `choices[answer]`, GSM8K `answer`, HellaSwag
   `endings[label]`). N-grams run from question into answer but never across
   records. The files are pinned by Hugging Face revision and SHA-256
   (`scripts/fetch-benchmarks`); the stage refuses any other bytes.
2. **Words.** R3's normalization (lowercase, punctuation to spaces, accents
   stripped) except that digits are kept as written. Each word keeps its byte
   span in the source text.
3. **Index.** Every 13-word run containing a letter is hashed with xxh3-64
   into a table of hash → records: 1,345,791 (n-gram, record) pairs, about
   32 MB. Records under 13 words (1,795 here) have none and can never match.
4. **Match.** Each document's 13-word runs are looked up; hits are merged
   into maximal byte spans per record. A document with any hit is dropped
   (`--keep-contaminated` keeps it, still tagged).

Outputs: `documents.parquet` (survivors, rows unchanged), `decisions.parquet`
(one row per input; reason `contaminated` and `matched_records`), and
`matches.parquet` (`doc_id`, `benchmark`, `split`, `record` = row in the split
file, half-open UTF-8 byte `start`/`end` into the document text).
`stats.json` holds the per-split table and the first five matches with text.

## Why 13 words, digits kept

Measured on the same corpus before choosing (records = question + answer):

| n | Documents | Records |
| --- | ---: | ---: |
| 8 | 2,162 | 874 |
| 10 | 183 | 85 |
| 13 | 15 | 34 |
| 20 | 6 | 14 |

At n = 8 the hits include generic phrases ("which of the following is an
example of", "will send you an email to reset your password"). At 13 every
hit is a quotation: a 39-word HellaSwag ending, a Paine quote, the
Constitution's enacting clause. Digits→0 (datatrove's MinHash rule) turned
numeric tables into `0 0 0 …` and matched 21,616 documents at n = 8; keeping
digits and requiring a letter in each n-gram removes that class.

## Is it right

- **Brute force.** `crates/galactus-kernels/tests/decon.rs` compares the index
  against a string-by-string comparison of every window of every record, with
  random documents and records (proptest), including span merging and
  numbers-only windows.
- **Planted text.** `crates/galactus-core/tests/decontaminate.rs` plants
  GSM8K test record 0 in a run: an upper-cased, re-punctuated quote and a
  question-to-answer run are dropped with their exact byte spans; a 12-word
  quote and one with a changed number are kept; batch sizes 1, 3 and 256
  agree.
- **Independent harness.** A separate measurement tool written before this
  stage (same normalization, question + answer field) found the same 15
  documents and 34 records at n = 13, split by split.

## Cost

Apple M5 (10 cores), release build, `--no-cache`, four runs: 22.3, 25.0, 25.9
and 32.9 s (about 26,500 documents/s at best); peak RSS 368–375 MB; about 100
CPU-seconds per run, so roughly four cores busy. The index is a small part of
memory: it grows at about 24 bytes per (n-gram, record) pair, capped by
`--max-ngrams` (20 million, about 480 MB).
