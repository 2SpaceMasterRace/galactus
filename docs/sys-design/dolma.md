# AllenAI Dolma

**Dolma separates measuring documents from deciding what to keep.** Tagging and deduplication write attributes next to the input data. A separate mixer applies the recipe, so changing a threshold need not require rescoring the corpus. The [Dolma toolkit][home] is the Python/Rust software; the [Dolma dataset][dataset] is the separately published corpus Ai2 built for OLMo.

## Technical architecture

```text
Python CLI + config: separate tag, dedupe, mix, and tokens invocations

Document shards (usually gzip JSONL; local disk or S3)
   ├── tag    (Python multiprocessing) ──> score/span attributes ──┐
   ├── dedupe (Rust pool + Bloom filter) ──> duplicate attributes ─┤
   └── original document shards ───────────────────────────────────┤
                                                                   |
                                                                   v
                         mix (PyO3 → Rust): join attributes, apply rules,
                                            optionally replace text spans
                                                                   |
                                                            curated shards
                                                                   |
                                                                   v
                         tokens (Python + Hugging Face-compatible tokenizer)
                                          └── token arrays + range metadata
```

- **Documents carry a stable source-specific ID.** The [format][format] describes `(source, id)` as the document key across dataset versions. Attribute files mirror document shard paths and are expected to match their row order and count. Python taggers emit `source`, `id`, and named attributes, including `[start, end, score]` spans. The Rust mixer reads attributes in lockstep with documents: an ID mismatch is an error, while an early end to an attributes file produces a warning. [Tagger output][tag-output] · [Mixer join][join]
- **The commands own their execution.** Python taggers use a file-oriented `BaseParallelProcessor` with local multiprocessing. With a persistent metadata directory, it can skip files whose completion marker already exists. Python passes JSON configs into Rust for `dedupe` and `mix`; the Rust stages own their worker pools and file I/O. Bloom-filter deduplication can mark entire documents or paragraph spans and allows false positives. The mixer decides what to remove. [Python processor][parallel] · [Python wrappers][wrappers] · [Rust deduper][deduper] · [Rust mixer][mixer] · [Deduplication docs][dedup-docs]
- **Lineage survives into token shards, with limits.** `dolma tokens` writes concatenated token IDs to `.npy`-named raw memmaps and a `.csv.gz` sidecar with `start,end,id,src,loc`. `[start, end)` is a zero-based range in the token shard; `src` and the one-based `loc` point to the *tokenizer input* file and line. The mixer adds `metadata.provenance` (`basename:line`) to retained records and logs aggregate drop counts. These are useful breadcrumbs; the inspected path does not emit fixed-length pack-to-original-source mappings or a decision record for every dropped document. [Tokenization docs][token-docs] · [Tokenizer input tracking][token-input] · [Memmap writer][memmap] · [Mixer output][mix-output]

## Repository layout

```text
dolma/
├── python/dolma/
│   ├── cli/           config and command dispatch
│   ├── core/          document/span types, registry, paths, parallel processor
│   ├── taggers/       built-in scoring and annotation
│   ├── tokenizer/     tokenization, memmap output, resharding
│   └── warc/          web archive extraction
├── src/               Rust extension, deduper, Bloom filter, mixer, file I/O
├── configs/           corpus recipes, C4 replication, resharding configs
├── sources/           source-specific preparation (CC WARC, Reddit, StarCoder)
├── contrib/           fill-in-the-middle, token sanitizing, code concatenation
├── scripts/           corpus utilities and analysis
├── tests/             Python tests, configs and fixtures; Rust tests live in src/
├── docs/              Toolkit guides and example configs
├── Cargo.toml         Rust crate
├── pyproject.toml     Python metadata, CLI entry point and Maturin build
├── Makefile           local setup, style, Python and Rust tests
└── .github/workflows/CI.yml
```

Sources: [pinned repository tree][tree], [CLI dispatch][cli], [Rust extension exports][rust-extension], [package metadata][package], [development guide][develop], [Makefile][makefile].

## GitHub CI and releases

```text
PR to / push to main or master, or push any tag
   └── Build/install an Ubuntu Python 3.10 wheel with [all], cache the venv
        └── isort + Black | rustfmt | Flake8 | mypy | pytest

PR, push, or manual dispatch
   └── Build gate: main/master or a tag ref, or a PR touching package manifests
        └── Build Maturin wheels (Linux × 3, Windows × 2, macOS × 2) and sdist
             └── On a tag ref: collect both → publish to PyPI via API token

GitHub Pages deployment from main → public docs site (separate from toolkit CI)
Hugging Face dataset card + versioned download lists → published Dolma corpus
```

- **The upload job depends on builds, not tests.** Test CI installs and tests its own Linux wheel; it does not install and exercise the release matrix artifacts. Python pytest includes tests for the Rust-backed mixer and deduper; `cargo test` is available locally but is not a job in this workflow. AWS tests are skipped when the key is absent. Manual dispatch does not run the test matrix. The release job uploads to PyPI without creating a GitHub Release. [CI workflow][ci] · [Makefile][makefile] · [Mixer and deduper integration tests][tests]
- **GitHub exposes the required check names.** The [public `main` endpoint][branch] reports protection with `Check Python style`, `Check Rust style`, `Lint Python`, `Run Python tests`, and `Types Python` required for non-admins. The full [branch protection settings][protection] require authentication, so required approvals and admin bypass could not be verified. The [Pages deployment record][pages] shows a successful deployment from the pinned `main`; the exact Pages configuration was not publicly retrievable.
- **Two version histories.** The latest toolkit [GitHub Release][release] and [PyPI release][pypi] were both `1.2.1`, published July 7, 2025; PyPI provides wheels and an sdist and declares Python `>=3.10,<3.13`. The [public Actions history for the tag][tag-runs] returned no run, so the diagram shows the configured upload path. The dataset card separately lists `v1_7` (April 2024) as its default, with downloadable shard lists and provenance by source. The toolkit is Apache-2.0; the corpus is ODC-BY. [Package metadata][package] · [Dataset versions and license][dataset]
- **Maintenance snapshot, December 10, 2026.** The [public repository][repo-api] is not archived or disabled. Its default branch was pinned for this review at [`669f534`][head], a September 19, 2025 UTC commit updating resharding configs, after the last toolkit release. [Open PRs][pulls] and [CI runs][runs] show later activity, including a December 8 PR run marked `action_required`. That activity has not yielded a newer default-branch commit or toolkit release at this snapshot.

## What this gives us for Galactus

For a three-person course project, the smallest useful experiment would be one local dataset build with a reusable score, a visible keep/drop decision, and a packed sequence traceable to its sources. These are provisional design choices for dataset construction and lineage.

1. **Persist evidence separately from decisions.** Cache a small score table keyed by source snapshot, document ID, scorer version, and scorer settings. A filter could emit one decision row per evaluated document with the keep/drop outcome, rule version, threshold, and evidence reference. Changing the threshold would reuse the scores and still leave an explanation for both runs. Join by document key and reject missing or duplicate scores for the requested scorer and settings; Dolma’s [aligned sidecars and row-wise join][join] illustrate what can break when file order changes.
2. **Make packing emit its own lineage.** For each packed sequence, record one row per contributing range: sequence ID, half-open token range in the pack, document key and token range in that document. Mark inserted separators and padding explicitly. Resolve the document key through the run’s manifest to a source snapshot, shard and record. Dolma’s [token ranges and input pointers][token-docs] are a starting point; storing the mapping during packing preserves it when a sequence combines documents or a document spans sequences.
3. **Keep the first slice local and test the whole trace.** Python can own recipes, I/O, and manifests; a pure Rust packing kernel can return token IDs and range mappings through thin PyO3 bindings; the TypeScript view can read the persisted decisions and lineage. Use a tiny fixture that changes a threshold without rescoring, records a dropped row, and traces a mixed packed sequence after reopening the artifacts. Reuse the fixture in the separately reported wheel install-and-run check.
