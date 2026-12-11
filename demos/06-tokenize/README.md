# R6: train and encode a byte-level BPE tokenizer

Input: the R5 run of 20 raw Common Crawl WET files (`CC-MAIN-2024-51` and
`CC-MAIN-2024-46`, 590,898 documents, 4,700 MiB of text). Run from the
repository root:

```sh
cargo build --release --locked -p galactus-cli
target/release/galactus tokenize data/demo/r5/runs/run-1qOWxH data/demo/r6/runs
```

```text
Documents          590,898
Text            4700.1 MiB
Tokens       1,519,097,406
Longest     729,171 tokens
Vocabulary          32,768
Never emitted           18
Sample        128,864 documents, 1024.0 MiB
Held out        5,853 documents, 45.1 MiB
Tokens/byte   0.3074 held out
Round trip    0 failed
Tokens file     2296.0 MiB
Elapsed       667.40 s (sample 3.50, train 247.25, encode 416.63)
```

One run, Apple M5 (10 cores), all cores, cache off. `/usr/bin/time -l`:
667.5 s wall, 3,567 s user, 5.93 GB peak RSS, 10.6 GB peak memory
footprint.

## What it does

1. **Choose documents by `h = xxh3_64(doc_id)`.** Held out when
   `h < 0.01 × 2^64`. The training sample is the rest with the smallest `h`
   whose texts total at most 1 GiB, kept in one pass by a max-heap that holds
   only the sample. Neither depends on input order, batch size or threads.
2. **Train** with Hugging Face `tokenizers` 0.22.2 (`BpeTrainer`, onig regex
   engine as in the Python wheels): Llama 3's pre-tokenizer (GPT-4 split
   regex, numbers in runs of at most three digits, then byte-level), no
   normalizer, one special token `<|endoftext|>`, `min_frequency` 0.
3. **Encode** every document without `<|endoftext|>`; R7 adds it when
   packing. Text that spells `<|endoftext|>` is encoded as its bytes, so a
   web page cannot forge a document boundary.

Outputs: `tokenizer.json` (loads unchanged in Python `tokenizers` and
`transformers`) and `tokens.parquet` (`doc_id`, `tokens: list<u32>`) in
input order. `stats.json` holds the counts above, the held-out bound and the
largest sample hash, which reproduce the sample outside Galactus.
`--tokenizer PATH` skips training and encodes with an existing file.

## Checks

- Every held-out document decodes back to its exact text (0 failures).
- `tokenizer.json` and `tokens.parquet` are identical across 1, 4 and 8
  threads and batch sizes 1, 7 and 4,096
  (`crates/galactus-core/tests/tokenize.rs`).
- Reusing the trained file through `--tokenizer` reproduces the tokens.
- The sample matches brute force (sort by hash, take the prefix that fits)
  under `proptest`.

## Limits

- **Memory.** Training on the 1 GiB default sample peaked at a 10.6 GB
  memory footprint, over the 8 GB laptop budget. The trainer's word and pair
  tables grow with the distinct pre-tokens in the sample, which raw crawl
  has many of. Use a smaller `--sample-mib` on a 16 GB machine.
- **Encode speed.** 11 MiB/s on 10 cores: 3,567 s of CPU in 667 s is about
  five busy cores. Writing `tokens.parquet` (zstd) runs on one thread
  between batches, and one 729,171-token document holds up its batch.
- **Not measured.** Tokens per byte at 64K and 128K, and the GPT-2, DeepSeek
  V4 Pro and Mistral Large 4 tokenizers on the same held-out documents, were
  stopped before they finished.
