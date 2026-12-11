# R4: quality filters on uncurated Common Crawl text

Run from the repository root:

```sh
cargo build --release --locked -p galactus-cli
target/release/galactus filter \
  data/demo/r0-cc/run-UNilTH data/demo/r4/runs \
  --recipe fineweb-quality-v1
```

Replace `data/demo/r0-cc/run-UNilTH` with any completed Galactus text run. The
output is a fresh `run-*` directory. `documents.parquet` preserves each
survivor's complete input row and order. `decisions.parquet` has one row per
input, with a versioned first-rejection reason and its exact numerator and
denominator. Kept rows have no rejection reason. `stats.json` includes the
ordered funnel, and `manifest.json` publishes the run and records the cutoffs.
For replay, use the run's `events.jsonl` (for example,
`data/demo/r4/validation-new/2024-51/fineweb/run-*/events.jsonl` after validation).

Select exactly one `--recipe` or `--rules`. For instance, `--rules
dup-line-frac-v1` applies just the repeated-line rule to a code, book, or other
text run without enabling any English-language rules. Rule IDs appear in the
table below and the recipe manifest. Use `--audit` on a bounded sample to
record all chosen rule scores in `rule_scores`, even after a rejection. The
funnel still counts only first failures. A null audit score is inapplicable
because its denominator is zero.

## Repeat the validation

The validation reads the matching `00000` WET and WARC archives from
[`CC-MAIN-2024-51`](https://data.commoncrawl.org/crawl-data/CC-MAIN-2024-51/index.html)
and the `00000` WET archive from
[`CC-MAIN-2024-46`](https://data.commoncrawl.org/crawl-data/CC-MAIN-2024-46/index.html).
See the [paths and SHA-256 values](validate.py). Place the archives in the
named `data/demo/common-crawl/CC-MAIN-*` directories. For the token counts,
save the [pinned GPT-2 tokenizer](https://huggingface.co/openai-community/gpt2/resolve/607a30d783dfa663caf39e06633721c8d4cfcd7e/tokenizer.json)
as `data/demo/r4/gpt2-tokenizer.json`. The validator checks these pins.

```sh
uv --no-config venv --python 3.13 data/demo/r4/.venv
uv --no-config pip install --python data/demo/r4/.venv/bin/python \
  -r demos/04-quality-filter/requirements.txt
bash demos/04-quality-filter/command.sh data/demo/r4/validation-new
```

The validation directory must be new. For each crawl it contains CLI stdout
with the funnel, the two recipes' run artifacts, DataTrove mismatch tables,
isolated real boundary examples, and the IDs and GPT-2 tokens recovered by
disabling each FineWeb-specific rule. `blind-review.json` contains text and
opaque review IDs only; `review-key.json` contains the decisions, reasons,
and sample groups. Review the former first. These are local crawl excerpts;
the repository records aggregate results separately.

The validator uses lowest `SHA-256(doc_id)` to select 2,000 documents per
shard for audit. A rule recovers a document if it is the *only* rejection on
that document. For each threshold side, it takes the closest observed score
within one percentage point for fractions, 0.1 characters for mean lengths,
or one item for counts. It independently recomputes the score and invokes
the same native CLI and configured DataTrove with just that rule. `untested`
means the shard did not provide an example on that side within the tolerance.
Both recipes rerun at batch sizes 256 and 1,024. The FineWeb-quality replay
also compares every audit score at both sizes.

For extraction, it hashes matched WARC record IDs to select 256 captures.
The WET `WARC-Refers-To` value joins to the raw response `WARC-Record-ID`.
`trafilatura` runs with precision preferred, comments excluded, and its
deduplication enabled. Failed extractions are listed separately from paired
decision changes.

## Rules

`gopher-v1` runs quality, then repetition. `fineweb-quality-v1` runs
repetition, quality, then the FineWeb-specific rules. Within each block the
order is the one below. All IDs in the table take the `-v1` suffix.

| Block | Rule ID(s), in order | Reject when |
| --- | --- | --- |
| Quality | `min-words`, `max-words`, `min-word-length`, `max-word-length` | Word count `< 50` or `> 100000`; mean word length `< 3` or `> 10`. The denominator excludes tokens made entirely of DataTrove punctuation. |
| Quality | `hash-frac`, `ellipsis-frac` | `#` occurrences, or `...` plus `…` occurrences, per token `> 0.10`. |
| Quality | `bullet-line-frac`, `ellipsis-line-frac` | Lines starting with `•` or `-` after left trim `> 0.90`; lines ending in `...` or `…` after right trim `> 0.30`. |
| Quality | `alpha-word-frac`, `min-stop-words` | Tokens containing a Unicode letter `< 0.80` of all tokens; distinct exact matches from `the be to of and that have with` `< 2`. |
| Repetition | `empty-text`, `dup-para-frac`, `dup-para-char-frac`, `dup-line-frac`, `dup-line-char-frac` | Empty text, then paragraph count/character fractions `> 0.30/0.20`, then line count/character fractions `> 0.30/0.20`. |
| Repetition | `top-2-gram` through `top-4-gram` | Characters in the most frequent space-joined n-gram `> 0.20/0.18/0.16`; ties go to the earliest n-gram. |
| Repetition | `dup-5-gram` through `dup-10-gram` | Greedy non-overlapping repeat characters `> 0.15/0.14/0.13/0.12/0.11/0.10`; keys concatenate tokens without separators. |
| FineWeb | `fineweb-nonblank-lines`, `fineweb-line-punct-frac`, `fineweb-short-line-frac`, `fineweb-dup-line-char-frac` | No nonblank line; nonblank lines ending in `.?!` `< 0.12`; nonblank lines shorter than 30 code points `≥ 0.67`; duplicate nonblank-line characters over all non-LF characters `≥ 0.10`. |

Words are runs of Unicode 18 letters, marks, and numbers. Other non-whitespace
code points form individual tokens; spelling and case are preserved. Gopher
repetition counts occurrences after the first and uses raw document code
points for character-fraction denominators. It splits untrimmed lines on
one or more LFs and trimmed paragraphs on two or more LFs. Gopher quality
uses Python `splitlines()` boundaries. FineWeb splits on LF, ignores blank
and whitespace-only lines, and scores the remaining lines as supplied.

The [Gopher paper](https://arxiv.org/html/2112.11446v2#A1.T1) supplies the
repetition thresholds. The [CS246 lecture](https://web.stanford.edu/class/cs246/slides/20-guest.pdf#page=15)
uses strict `< 0.12` punctuation; the [FineWeb paper](https://arxiv.org/html/2406.17557v2#S3.SS6)
states `≤ 0.12` for its final ablation. This recipe uses the lecture's
punctuation cutoff and the paper's other two cutoffs. DataTrove's default
duplicate-character cutoff is `> 0.01` and its default tokenizer is English
spaCy. The oracle sets the same cutoffs and compares an independent
implementation of the native token boundaries. Where Python's `isalpha()`
and Unicode 18 disagree, the oracle supplies Unicode 18 letter membership.
On the fixed audit sample, a second comparison keeps the cutoffs fixed and
uses DataTrove's spaCy tokenizer and Python alphabetic check. This recipe does
not include DataTrove's additional newline/token rule or C4's text edits.
No scores here establish a downstream training-quality benefit.

## Local observations

| WET crawl | Input | Gopher kept | FineWeb-quality kept |
| --- | ---: | ---: | ---: |
| `2024-51` | 29,385 | 4,192 | 1,247 |
| `2024-46` | 29,800 | 4,191 | 1,262 |

Configured DataTrove agreed on the first rejection and survivor membership
for both recipes on both shards. Using spaCy and the host Python alphabetic
check instead changed FineWeb-quality's keep/drop decisions on 14 and 16 of
the 2,000 sampled documents, and Gopher's on 80 and 94, respectively.
See [terminal output](terminal.txt) and [validation statistics](stats.json).

In the 2,000-document sample per crawl, disabling one FineWeb rule at a time
returned the following documents and GPT-2 tokens. These are sample totals.

| Disabled rule | `2024-51` docs / tokens | `2024-46` docs / tokens |
| --- | ---: | ---: |
| No nonblank lines | 0 / 0 | 0 / 0 |
| Terminal punctuation | 18 / 32,633 | 20 / 90,580 |
| Short lines | 57 / 116,808 | 47 / 59,996 |
| Duplicated line characters | 3 / 12,423 | 1 / 1,681 |

Each shard supplied 63 of 84 requested threshold-side checks. For instance,
neither had a document within one word of the 100,000-word cutoff. In the
paired extraction sample, six of 256 captures produced no extracted text.
Among the other 250, 23 changed from drop to keep, three changed from keep
to drop, and 155 had a different first-rejection reason or outcome.

Inspecting the `2024-51` examples shows the trade-off. The punctuation rule
dropped a trademark terminology page (source row `7963`, `4/51` lines end
in terminal punctuation); the short-line rule dropped a page with a winery
article embedded among menu lines (`11673`, `27/40` short lines). The
duplicate-character rule dropped a blog post with repeated page furniture
(`26152`, `214/1842` duplicated line characters). The recipe kept both a
technology article (`20599`) and a default WordPress welcome post (`8369`).
These are spot checks; the review files support a separate blinded review.
