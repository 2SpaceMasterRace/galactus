# R7: pack documents into training sequences

Input: the R5 survivors (590,898 raw Common Crawl documents), encoded with
OpenAI's `o200k_harmony` tokenizer (`openai/gpt-oss-20b` at revision
`6cee5e81ee83917806bbde320786a8fb61efebee`, `tokenizer.json` SHA-256
`0614fe83…07d3`) through `galactus tokenize --tokenizer`. 1,328,553,190
tokens; token IDs match `tiktoken` on 2,000 of 2,000 sampled documents
(`crosscheck.py`). Run from the repository root:

```sh
cargo build --release --locked -p galactus-cli
target/release/galactus tokenize data/demo/r5/runs/run-1qOWxH data/demo/r7/encoded \
  --tokenizer data/demo/r7/tokenizer/tokenizer.json
target/release/galactus pack data/demo/r7/encoded/run-3QQplU data/demo/r7/packed
```

```text
Documents     590,898
Tokens        1,328,553,190
Sequences     325,903 × 4,096
Padding       5,754,600 tokens, 0.4311%
Over minimum  1,404 sequences above ⌈valid / L⌉ = 324,499
Split         61,505 documents
Lost context  415,300,693 tokens, 31.2459%
Length ρ      -0.0114 packed, +0.0011 shuffled
Shuffle       13 buckets, 5145.0 MiB spilled
Files         2252.8 MiB sequences, 6.1 MiB spans
```

## Rules

- **EOS.** `<|endoftext|>` (199999) after every document, inside its span:
  590,898 tokens, 0.044%. The model learns to predict it; the attention
  boundary hides the step from it into the next document.
- **Padding.** Only at the tail, with the file's own `pad_token`
  `<|endoftext|>`; never inside `cu_seqlens`, position 0.
- **Oversized documents** (Ding et al. 2024). A document plus EOS longer
  than L is cut from its start into L-token pieces, each a sequence of its
  own; the remainder packs like any document. No truncation or cap.
- **Packing.** Online best fit in input order with at most K = 256 open
  sequences: a piece goes into the open sequence with the least room it
  fits; when none fits and K are open, the fullest is emitted.
- **Shuffle.** Sequence `i` gets key `xxh3_64(i, seed)`; output is sorted
  by key through range-partitioned spill buckets. The bytes of
  `sequences.parquet` and `spans.parquet` are identical at 13, 50 and 128
  buckets (512, 128 and 32 MiB) and with 1 or 10 threads.

Outputs: `sequences.parquet` (`sequence_id`, `tokens` of exactly L,
`valid_tokens`, `cu_seqlens`, `position_ids`) and `spans.parquet`
(`sequence_id`, `doc_id`, `doc_offset`, `seq_offset`, `length`; zero-based,
half-open, EOS counted as its document's last token).

## Why online best fit, K = 256, L = 4096

Simulated on the real lengths before building (`sim.py`, `sim.jsonl`):
padding falls from 14% at K = 1 to 0.43% at K = 256 and does not improve
past it (0.429% at K ≥ 1,024). L = 4096 is the main pretraining length of
DeepSeek-V3, Qwen3 and GLM-4.5.

## Strategies on the same tokens

`bench.sh`, `runs.jsonl`: three runs each, Apple M5 (4 performance + 6
efficiency cores), all cores, cache off, `/usr/bin/time -l`.

| Strategy | Sequences | Padding | Split docs | Lost context | Over ⌈T/L⌉ | Wall (3 runs) | Tokens/s | Peak footprint |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| best-fit, K = 256 | 325,903 | 0.4311% | 61,505 | 31.25% | 1,404 | 29.6–38.7 s | 40.7 M | 0.76 GB |
| bfd | 324,499 | 0.0003% | 61,505 | 31.25% | 0 | 42.0–46.0 s | 30.7 M | 5.73 GB |
| ffd | 324,499 | 0.0003% | 61,505 | 31.25% | 0 | 42.6–42.8 s | 31.1 M | 5.73 GB |
| chunk | 324,499 | 0.0003% | 222,988 | 52.68% | 0 | 30.1–30.8 s | 44.0 M | 0.74 GB |

Each strategy's three runs wrote byte-identical files. BFD and FFD reach the
minimum but hold every token (5.7 GB footprint, growing with the corpus).
Concatenation also reaches it, by splitting 3.6× as many documents.

## Checks

- **Exact optimum.** OR-Tools CP-SAT (120 s per sample) on seeded samples
  of 200 real documents (`cpsat.py`, `cpsat.jsonl`). BFD and FFD equal the
  lower bound ⌈T/L⌉, so are optimal, in 6 of 8 samples, and equal the best
  CP-SAT solution in the other 2; online best-fit is 0–2 sequences above.
  Chunk always meets the lower bound by splitting documents.
- **Hugging Face TRL.** `pack_dataset(strategy="bfd_split")` on the same
  590,898 lengths (EOS included) gives 324,499 sequences, equal to `bfd`
  here and to the minimum (`trl_compare.py`). TRL's default `bfd` truncates
  documents longer than L instead.
- **Planted cases** (`crates/galactus-kernels/tests/pack.rs`): exact tiles
  give zero padding for all four strategies; one L + 1 document splits once;
  a document of 2L tokens leaves a lone EOS piece.
- **Against reference packers** under `proptest`: every strategy matches a
  linear-scan implementation exactly, covers every token once, reassembles
  every document from its spans, and never goes below ⌈T/L⌉.
- **Independent check of the real output** (`check_output.py`, no Galactus
  code): all 325,903 sequences have L tokens, padding only at the tail,
  `cu_seqlens` equal to the span starts, `position_ids` restarting per span;
  every document's spans are contiguous and total n + 1; 2,000 sampled
  documents reassemble exactly from the sequences.
- **Shuffle.** Spearman ρ between a sequence's mean document length and its
  position: BFD's packing order −0.809 (longest first), after the shuffle
  −0.002; best-fit −0.011 before and +0.001 after.

| Sample | Lower bound | CP-SAT optimum | best-fit | bfd | ffd | chunk |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 0 | 161 | 161 (OPTIMAL) | 163 | 161 | 161 | 161 |
| 1 | 88 | 89 (FEASIBLE) | 90 | 89 | 89 | 88 |
| 2 | 113 | 113 (OPTIMAL) | 114 | 113 | 113 | 113 |
| 3 | 100 | 100 (OPTIMAL) | 101 | 100 | 100 | 100 |
| 4 | 101 | 102 (FEASIBLE) | 102 | 101 | 101 | 101 |
| 5 | 114 | 115 (FEASIBLE) | 116 | 114 | 114 | 114 |
| 6 | 105 | 106 (FEASIBLE) | 106 | 106 | 106 | 105 |
| 7 | 117 | 118 (FEASIBLE) | 119 | 118 | 118 | 117 |

## Limits

- **Single-threaded hot path.** Packing and the Parquet writer run on one
  thread: 1 and 10 threads take the same time. The rest of the wall time is
  zstd and spill I/O (5.1 GB written and read back).
- **31% of tokens lose earlier context** at L = 4096: half of all tokens are
  in the 10.4% of documents longer than L. A longer L or a long-context
  stage is the fix, not the packer.
- **BFD and FFD memory** is 4 bytes per token; over the 8 GB budget past
  about 1.5 billion tokens.
