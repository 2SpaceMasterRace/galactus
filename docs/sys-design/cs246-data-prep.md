# Reference: Data Preparation for LLM Pretraining

Galactus is designed around this lecture: Ruiyang Wang (Anthropic), Stanford
CS246, 12 March 2026,
[slides](https://web.stanford.edu/class/cs246/slides/20-guest.pdf). The PDF
does not extract through web fetch; this page records its content in our words.
Scope: English web text. Code, math, multilingual and books use separate
pipelines with similar cleaning principles.

## Pipeline

Raw web (Common Crawl) → text extraction → dedup → heuristic filters → model
filters → data mix → tokenizer → pack and format. Every major lab converges on
roughly this order. Sources: FineWeb, Llama 3, DeepSeek V3, Qwen 2.5/3, Gopher, C4.

## Extraction

- WARC plus trafilatura beats Common Crawl's WET text. WET keeps navigation,
  cookie banners, share links and footers. FineWeb re-extracted from WARC with
  trafilatura and measured better model performance.
- Llama 3 uses custom HTML parsers that keep alt text for math. Qwen OCRs PDFs
  with Qwen2.5-VL.

## Dedup

Scale (DeepSeek V1, Table 1): about 22% of a single dump is duplicate, about
90% across all 91 dumps.

| Dumps | 1 | 2 | 6 | 12 | 16 | 22 | 41 | 91 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Dedup % | 22.2 | 46.7 | 55.7 | 69.9 | 75.7 | 76.3 | 81.6 | 89.8 |

Three levels:

1. **URL:** hash the URL and keep the latest version. Cheap, done during extraction.
2. **Document:** MinHash + LSH for near-duplicates (same article, minor edits, many sites).
3. **Line (Llama 3):** split the corpus into 30M-document buckets, count exact
   line occurrences, and remove lines that appear more than 6 times. Catches
   cookie notices and navigation templates.

### MinHash + LSH (FineWeb)

- Word 5-gram shingles; 112 hash functions; signature = the minimum per hash,
  112 × 4 bytes = 448 bytes per document. 15B documents ≈ 6 TB of signatures.
- `Pr[sig_h(A) = sig_h(B)] = Jaccard(A, B)`.
- 14 bands × 8 rows, targeting about 75% Jaccard. A shared band hash makes a
  candidate pair. `P(candidate) = 1 − (1 − s^r)^b`. FineWeb (Appendix E.1):
  s = 0.70 → 56%, 0.75 → 77%, 0.80 → 92%, 0.85 → 98.8%.
- RefinedWeb uses 450 bands × 20 rows (9,000 hashes): a steeper curve for more
  compute and storage. FineWeb chose 112 hashes as the cost/quality trade-off.
- Banding as MapReduce: map emits `((band, hash(chunk)), doc_id)` 14 times per
  document; reduce emits all pairs in each bucket. Documents are never compared
  directly.
- Transitive closure with union-find: A∼B and B∼C put A, B, C in one cluster.
  FineWeb keeps one randomly chosen document per cluster. **Candidate pairs go
  straight into union-find with no Jaccard check; the banding is trusted.**

## Heuristic filters

- Gopher table (FineWeb's default): duplicate line fraction ≤ 0.30, duplicate
  paragraph fraction ≤ 0.30; top 2/3/4-gram character fraction ≤ 0.20/0.18/0.16;
  duplicate 5…10-gram character fraction ≤ 0.15, 0.14, 0.13, 0.12, 0.11, 0.10;
  plus word count range, mean word length, non-alphabetic word fraction, lines
  ending in an ellipsis, and a stop-word check. All within-document.
- New heuristics (FineWeb's method): take a high-quality set (per-dump dedup) and
  a low-quality set (global dedup), compute statistics, plot histograms, cut
  where the distributions diverge. Example: drop documents where fewer than 12%
  of lines end in terminal punctuation.
- Llama 3 adds a duplicated n-gram coverage detector, dirty-word counts that
  block whole domains, and token-distribution KL divergence to catch base64,
  logs and hex dumps.

## Decontamination

Find benchmark text in training data, remove it, and report what was found.
13-gram overlap (GPT-3, Llama 2); 8-gram overlap (Llama 3, n chosen
empirically); n-gram plus LCS ≥ 13 tokens and ≥ 60% coverage (Qwen 2/2.5).

## Model filters

- Cascade: cheap first, expensive only on survivors. URL blocklists and dedup →
  heuristics → fastText (~1M parameters, CPU, language ID and topic) →
  DistilRoBERTa-size classifiers (82M) → large LLMs for annotation only (70B).
- Distillation pattern: an expensive LLM labels a small sample; a cheap
  classifier trained on it runs at scale. FineWeb-Edu: 460K documents scored 0–5
  by Llama 3 70B, Snowflake-Arctic-Embed (110M) vectors, linear regression,
  keep ≥ 3: 15T → 1.3T tokens for about 6,000 H100-hours.

## Mix, tokenizer, packing

- Mix ratios come from small-model scaling experiments. Llama 3: 15T tokens,
  50% web, 25% math, 17% code, 8% multilingual.
- Tokenizers are BPE or variants: pre-tokenize with regex (merges never cross
  boundaries), start from bytes, merge the most frequent pair until the target
  vocabulary. Vocabularies grow: 32K (Llama 2) → 128K (Llama 3) → 256K (Gemma 2).
- Packing: best-fit bin packing to cut padding ("Fewer Truncations Improve
  Language Modeling", 2024; used by DeepSeek). Code adds fill-in-the-middle on
  about 10% of tokens.

## Principles

1. Data quality beats quantity.
2. Every step is a trade-off, and every decision needs an ablation (FineWeb ran
   80K H100-hours of them).
3. This is engineering: iterate, measure, make judgment calls.
4. Build a funnel, cheap to expensive.
5. Extraction quality is the foundation: WARC beats WET.

## Where Galactus differs today

- R2 paragraph mode cuts a line on its second occurrence; Llama 3 removes lines
  seen more than 6 times per 30M-document bucket.
- The R3 plan in [`system-design.md`](../system-design.md) checks exact Jaccard
  before union and keeps the first member; FineWeb trusts the bands and keeps a
  random member.
- R5 decontaminates by 13-gram overlap (GPT-3's n) of question + answer
  records, keeping digits as written, and drops a document on any hit; it does
  not cut a window around the match.
- R7 packs online with at most 256 open sequences (best fit in input order)
  instead of sorting every document first as Best-Fit-Decreasing does. On
  the R5 survivors at L = 4096 that costs 0.43% more sequences than the
  minimum, which BFD reaches, and keeps memory at K × L tokens instead of
  every token. Documents longer than L are cut the Ding way in both.
- R8 adds provenance to the packed corpus: `galactus lineage` verifies the
  run chain and checks document and token conservation; `galactus trace`
  follows a sequence to its source documents and decisions, or a document
  back to its sequences. Text byte ranges refer to the text as tokenized.
  For unchanged UTF-8 WET text, they also identify bytes in the source
  record's decompressed block, retrievable by its gzip member offset.
- Text extraction from WARC (R9) comes last; earlier milestones use FineWeb
  (already extracted with trafilatura) or WET.
