# Galactus

Galactus is a library for cleaning, filtering, deduplicating and packing text data at very large scale. It comes with ready-made processing blocks for the common steps, and a simple way to plug in your own.

You write a pipeline once and run it anywhere: on a laptop, on a Slurm cluster or on a Ray cluster, reading from and writing to local disk or an S3-compatible store. The heavy work runs in a Rust core that keeps memory low. Checkpoints let you resume a job over billions of documents without starting over. That makes Galactus a good fit for building an LLM's pretraining corpus.

> [!NOTE]
> Galactus is in alpha. The local Python reference pipeline and dashboard foundation are available. The Rust fast paths, distributed executors and S3 support are planned.

[![crates.io](https://img.shields.io/crates/v/galactus-cli.svg)](https://crates.io/crates/galactus-cli)
[![GitHub release](https://img.shields.io/github/v/release/2SpaceMasterRace/galactus.svg)](https://github.com/2SpaceMasterRace/galactus/releases)
[![Packaging status](https://repology.org/badge/latest-versions/galactus-cli.svg)](https://repology.org/project/galactus-cli/versions)

## Table of contents

* [Why Galactus](#-why-galactus)
  * [One pipeline, raw crawl to packed tokens](#1-one-pipeline-raw-crawl-to-packed-tokens)
  * [Every token is traceable](#2-every-token-is-traceable)
  * [Fast by design](#3-fast-by-design)
  * [Runs where your data is](#4-runs-where-your-data-is)
* [Install](#install)
  * [Prebuilt binary (Linux, macOS, Windows)](#prebuilt-binary-linux-macos-windows)
  * [Homebrew](#homebrew)
  * [Cargo](#cargo)
  * [Nix](#nix)
  * [Snap](#snap)
  * [Scoop (Windows)](#scoop-windows)
  * [uv (Python distribution)](#uv-python-distribution)
  * [asdf](#asdf)
  * [From source](#from-source)
  * [Packaging status](#packaging-status)
* [Quickstart](#quickstart)
* [Benchmarks](#benchmarks)
* [Architecture](#architecture)
  * [Rust core, Python API](#rust-core-python-api)
  * [Documents and shards](#documents-and-shards)
  * [Steps, checkpoints and resumption](#steps-checkpoints-and-resumption)
  * [Lineage](#lineage)
* [Pipeline](#pipeline)
  * [Extract](#extract)
  * [Deduplicate](#deduplicate)
    * [Exact hashing](#exact-hashing)
    * [Bloom filter](#bloom-filter)
    * [MinHash + LSH](#minhash--lsh)
    * [Union-find clustering](#union-find-clustering)
    * [LSHBloom (coming soon)](#lshbloom-coming-soon)
    * [Suffix-array substring dedup (coming soon)](#suffix-array-substring-dedup-coming-soon)
  * [Filter](#filter)
  * [Decontaminate](#decontaminate)
  * [Mix](#mix)
  * [Tokenize](#tokenize)
    * [Training a tokenizer](#training-a-tokenizer)
  * [Pack](#pack)
    * [Best-fit packing](#best-fit-packing)
* [Recipes](#recipes)
  * [FineWeb](#fineweb)
  * [FineWeb-Edu, C4, Gopher, OpenWebText, RefinedWeb (coming soon)](#coming-soon)
* [Executors](#executors)
  * [Local](#local)
  * [Slurm](#slurm)
  * [Ray](#ray)
  * [Dataproc (coming soon)](#dataproc-coming-soon)
  * [Kubernetes (coming soon)](#kubernetes-coming-soon)
* [Storage](#storage)
  * [Local disk](#local-disk)
  * [S3-compatible stores](#s3-compatible-stores)
* [Dashboard](#dashboard)
  * [Live run metrics](#live-run-metrics)
  * [Exploring outputs](#exploring-outputs)
  * [Tracing a sequence](#tracing-a-sequence)
* [Extending Galactus](#extending-galactus)
  * [Custom filters](#custom-filters)
  * [Custom readers and writers](#custom-readers-and-writers)
  * [Writing a block in Rust](#writing-a-block-in-rust)
* [Guarantees](#guarantees)
* [Tradeoffs](#tradeoffs)
* [Limits](#limits)
* [Contributing](#contributing)
* [Documentation](#documentation)
* [Tech Stack](#tech-stack)
  * [Frameworks](#frameworks)
* [Citation](#citation)
* [License](#license)

## ✨ Why Galactus?

### 1. One pipeline, raw crawl to packed tokens

* **End to end:** extract → dedup → filter → decontaminate → mix → tokenize → pack, in one pipeline with one config
* **Training-ready output:** produce packed, tokenized sequences ready for pretraining
* **Tokenizer training built in:** train a BPE tokenizer on the corpus you just cleaned, as one more step
* **Best-fit packing:** put each document in the tightest sequence it fits in to reduce padding and avoid splitting documents

### 2. Every token is traceable

* **Full lineage:** follow any packed sequence back to its source documents, and any document back through each step that touched it
* **Explainable drops:** see which filter or dedup tier removed each document and why
* **Live dashboard:** watch throughput, keep and drop rates per step, and CPU and memory use while the run goes
* **Reproducible:** version, diff and rerun pipelines written in plain Python, with deterministic output as a goal for the same inputs and settings

### 3. Fast by design

* **Rust core:** parallelize extraction, hashing, dedup and packing across CPU cores in Rust
* **Layered dedup:** exact hashing → Bloom filter → MinHash + LSH → union-find, cheapest first, so each tier processes only what the previous tier kept
* **Resumable at scale:** shard work and checkpoint each step so a worker failure can be retried at the shard level

Planned [benchmark](#benchmarks) result formats (placeholders):

* **Scale:** ⟨N⟩ documents in ⟨T⟩ on ⟨M⟩ nodes (⟨C⟩ cores)
* **Dedup:** ⟨X⟩ TB deduplicated in ⟨T⟩ on ⟨C⟩ cores
* **Head-to-head:** ⟨k⟩× faster than ⟨tool⟩ on the same FineWeb sample and hardware

### 4. Runs where your data is

* **Executors:** your laptop, Slurm or Ray, with the same pipeline code. Dataproc and Kubernetes *(coming soon)*
* **Storage:** local disk or an S3-compatible store (AWS S3, GCS via its XML API, Cloudflare R2, MinIO)
* **Recipes:** FineWeb is planned first. FineWeb-Edu, C4, Gopher, OpenWebText and RefinedWeb *(coming soon)*
* **Extensible:** write a filter or reader in Python, or write a Rust block for compute-heavy work

⭐ If Galactus saved you a cluster-week or made your data easier to trust, star the repo to help others find it. Watch the repo for release notifications.

## Install

### Prebuilt binary (Linux, macOS, Windows)

```bash
curl --proto '=https' --tlsv1.2 -sSf https://github.com/2SpaceMasterRace/galactus/releases/latest/download/install.sh | sh
```

This downloads the latest [release](https://github.com/2SpaceMasterRace/galactus/releases) binary for your platform, verifies its SHA-256 checksum, and installs it to `~/.local/bin` (override with `GALACTUS_INSTALL_DIR`, pin a version with `GALACTUS_VERSION=v0.2.0`).

### Homebrew

```bash
brew tap 2SpaceMasterRace/galactus
brew trust 2SpaceMasterRace/galactus   # newer Homebrew asks for this
brew install galactus
```

### Cargo

```bash
cargo install galactus-cli
```

This builds the `galactus` binary from the [`galactus-cli`](https://crates.io/crates/galactus-cli) crate (backed by the `galactus-core` and `galactus-kernels` library crates) and puts it in `~/.cargo/bin`.

### Nix

From a checkout, or directly from GitHub:

```bash
nix run github:2SpaceMasterRace/galactus   # try it without installing
nix profile install github:2SpaceMasterRace/galactus
nix build .#galactus                       # inside a checkout
```

### Snap

```bash
sudo snap install galactus
```

Until the snap is published to the Snap Store, install the `.snap` attached to the latest [release](https://github.com/2SpaceMasterRace/galactus/releases) instead: `sudo snap install --dangerous galactus_*.snap`.

### Scoop (Windows)

```powershell
scoop bucket add galactus https://github.com/2SpaceMasterRace/scoop-bucket
scoop install galactus
```

### uv (Python distribution)

`uv` installs the Python reference pipeline (`galactus-py`), whose `galactus` command is the Python CLI rather than the native binary above:

```bash
uv tool install "galactus-py @ git+https://github.com/2SpaceMasterRace/galactus"
```

Or add it to a uv project, or to an existing virtual environment:

```bash
uv add "galactus-py @ git+https://github.com/2SpaceMasterRace/galactus"
uv pip install "galactus-py @ git+https://github.com/2SpaceMasterRace/galactus"
```

See the [Python distribution docs](docs/ci/python/python.md#python-distribution) for release downloads.

### asdf

There is no dedicated asdf plugin yet. Install Rust through asdf, then build with Cargo:

```bash
asdf plugin add rust
asdf install rust latest
asdf global rust latest
cargo install galactus-cli
```

### From source

```bash
git clone https://github.com/2SpaceMasterRace/galactus.git
cd galactus
cargo build --release -p galactus-cli   # native binary at target/release/galactus
uv sync --locked                        # Python distribution (needs Python 3.15)
```

Use the [uv](https://docs.astral.sh/uv/) version pinned in [`pyproject.toml`](pyproject.toml); uv builds the Rust extension through Maturin.

### Packaging status

[![Packaging status](https://repology.org/badge/latest-versions/galactus-cli.svg)](https://repology.org/project/galactus-cli/versions)

Release notes and the [changelog](CHANGELOG.md) are generated by Release Please from conventional commits. Repology tracks distribution packaging automatically once a distribution picks the package up.

## Quickstart

Run the local reference pipeline from a source checkout:

```bash
uv sync --locked --no-install-project
PYTHONPATH=python uv run --no-sync python examples/demo.py
```

The demo verifies cache reuse and writes a packed-sequence trace to `evidence/demo.json`. The example below illustrates the intended high-level pipeline API.

<!-- TODO: replace with the real API once it is stable -->

```python
import galactus as g

pipeline = g.Pipeline([
    g.Extract("s3://my-bucket/warc/*.warc.gz"),
    g.ExactDedup(),
    g.BloomDedup(level="paragraph"),
    g.MinHashDedup(bands=14, rows=8),
    g.recipes.FineWeb(),
    g.Decontaminate(benchmarks=["mmlu", "gsm8k"]),
    g.TrainTokenizer(vocab_size=32_000),
    g.Pack(seq_len=4096, strategy="best_fit"),
])

run = pipeline.run(output="s3://my-bucket/out/", executor=g.Local())
# or executor=g.Slurm(...) / g.Ray(...)

run.trace(sequence_id=0)  # source documents for a packed sequence
```

See [dashboard integration](docs/integration.md#frontend-build-and-local-development) for serving a web build.

## Benchmarks

The [validation report](benchmarks/results/validation/REPORT.md) compares Galactus with [DataTrove](https://github.com/huggingface/datatrove), [Data-Juicer](https://github.com/modelscope/data-juicer), [Dolma](https://github.com/allenai/dolma) and [NeMo Curator](https://github.com/NVIDIA/NeMo-Curator) on a restricted nonempty-document filtering task. Full-pipeline, native and large-corpus performance comparisons are still planned.

## Architecture

### Rust core, Python API

Python defines recipes and handles I/O and orchestration. The [Rust kernel crate](crates/galactus-kernels/) is independent of Python and execution runtimes. The [PyO3 extension](crates/galactus-py/) is the bridge between them. Extraction, deduplication, filtering and packing are intended to use Rust for heavy work across CPU cores and to distribute partitionable work across machines.

### Documents and shards

A document is the unit of extraction and filtering. Its source metadata identifies where it came from. A shard groups records for storage and parallel processing.

### Steps, checkpoints and resumption

A recipe defines the steps and their dependencies. When a run resumes, it can reuse completed outputs whose inputs and settings match and rerun unfinished work.

### Lineage

Record each document's source and processing decisions, including why it was kept or dropped. During packing, record which source document contributed each span of tokens.

## Pipeline

### Extract

Extract text from local JSONL, plain text or HTML and keep the source metadata with each document. WARC input is planned.

### Deduplicate

Run cheap checks first so each subsequent tier processes only what the previous tier kept.

#### Exact hashing

Use xxHash fingerprints to identify candidates for byte-for-byte deduplication.

#### Bloom filter

Track previously seen URLs, documents or paragraphs in a single pass with a fixed memory budget.

#### MinHash + LSH

Compute MinHash signatures over shingles and use locality-sensitive hashing (LSH) to find near-duplicate candidates. Shingle size, bands and rows tune the match.

#### Union-find clustering

Merge matched pairs into duplicate clusters and keep one document per cluster.

#### LSHBloom (coming soon)

Use Bloom filters in place of the LSH index to reduce memory and disk use.

#### Suffix-array substring dedup (coming soon)

Remove long repeated spans, such as shared boilerplate, from otherwise unique documents.

### Filter

Apply quality rules or scores to decide which documents to keep. Use a [dataset recipe](#recipes) or supply your own rules.

### Decontaminate

Use n-gram matching to remove text that overlaps with selected evaluation benchmarks before training.

```sh
scripts/fetch-benchmarks
galactus decontaminate runs/run-abc runs/
```

Drops every document sharing a 13-word n-gram with an MMLU, GSM8K or
HellaSwag record and writes each match's byte span to `matches.parquet`. See
[`demos/05-decontaminate`](demos/05-decontaminate/README.md).

### Mix

Combine curated sources using explicit weights so the training mix is set by the recipe.

### Tokenize

Convert the corpus text to token IDs using a selected tokenizer.

```sh
galactus tokenize runs/run-abc runs/
galactus tokenize runs/run-abc runs/ --tokenizer gpt2-tokenizer.json
```

Writes `tokenizer.json` and `tokens.parquet` (`doc_id`, `tokens`) and reports
held-out tokens per byte. See [`demos/06-tokenize`](demos/06-tokenize/README.md).

#### Training a tokenizer

Train a byte-level BPE tokenizer with Hugging Face `tokenizers` on a
deterministic sample of the corpus (Llama 3's pre-tokenizer, one
`<|endoftext|>` special token), then encode every document with it.

### Pack

Group tokenized documents into training sequences of a configured length and record the document boundaries.

```sh
galactus pack runs/run-abc runs/
galactus pack runs/run-abc runs/ --seq-len 8192 --open-sequences 64
```

Reads a `tokenize` run, appends `<|endoftext|>` to every document, and writes
`sequences.parquet` (`tokens`, `valid_tokens`, and the `cu_seqlens` and
`position_ids` a FlashAttention varlen trainer takes) and `spans.parquet`
(`doc_id`, document and sequence offsets, length), shuffled with a fixed seed.
See [`demos/07-pack`](demos/07-pack/README.md).

#### Best-fit packing

Among the open sequences that can fit a document, choose the one with the least space left (Ding et al. 2024). Documents longer than the sequence length are cut into full-length pieces and only the remainder is packed. `--strategy best-fit` (the default) reads documents in order with at most `--open-sequences` open, so memory stays fixed; `bfd` and `ffd` sort every document first and hold every token. `chunk` is plain concatenation for comparison.

## Recipes

### FineWeb

The first planned recipe is a filter set based on [FineWeb](https://arxiv.org/abs/2406.17557).

### Coming soon

FineWeb-Edu, [C4](https://arxiv.org/abs/1910.10683), [Gopher](https://arxiv.org/abs/2112.11446) quality rules, [OpenWebText](https://openwebtext2.readthedocs.io/en/latest/) and [RefinedWeb](https://arxiv.org/abs/2306.01116).

## Executors

The executor controls where the work runs. The recipe stays the same across executors.

### Local

Run on one machine using its CPU cores.

### Slurm

Distribute pipeline tasks across workers on a Slurm cluster.

### Ray

Distribute pipeline tasks across a Ray cluster.

### Dataproc (coming soon)

Run on Google Cloud Dataproc.

### Kubernetes (coming soon)

Run on Kubernetes through KubeRay.

## Storage

### Local disk

Read inputs and write run outputs to filesystem paths.

### S3-compatible stores

Use object storage for inputs and outputs, such as AWS S3, Cloudflare R2, MinIO or Google Cloud Storage through its S3-compatible XML API.

## Dashboard

The dashboard foundation includes overview, comparison and lineage views. The web app can also run in replay mode with synthetic fixtures while live integration is in development.

### Live run metrics

Watch throughput, per-step keep and drop rates, and CPU and memory use as the run progresses.

### Exploring outputs

Browse the output tables and inspect the results of individual steps.

### Tracing a sequence

Open a packed sequence to see its contributing documents and the decisions that kept them in the corpus.

## Extending Galactus

### Custom filters

Add Python filters or taggers alongside built-in blocks to apply your own rules or produce scores for later filtering.

### Custom readers and writers

Add Python adapters for new input and output formats while keeping the pipeline stages reusable.

### Writing a block in Rust

Put compute-heavy logic in the kernel crate and expose it through the PyO3 extension. Keep storage and scheduling in the orchestration layer.

## Guarantees

The design targets are that a checkpoint is reusable only after its outputs and lineage are committed, and every packed document span can be traced to its source.

## Tradeoffs

Bloom filters use fixed memory but can flag unseen items as duplicates. Corpus-wide near-duplicate clustering needs coordination across shards. Best-fit packing balances padding and document boundaries without guaranteeing the smallest possible number of sequences.

## Limits

The local reference pipeline supports up to 50,000 documents. Native pipeline operations, distributed execution and S3 input remain unavailable.

## Contributing

Use the local development checks for [Python](docs/ci/python/python.md), [Rust](docs/ci/rust/rust.md) or [TypeScript](docs/ci/typescript/typescript.md), depending on what you change.

## Documentation

See [`docs/`](docs/).

## Tech Stack

| Area | Tools |
|---|---|
| **CI platform** | GitHub Actions on Ubuntu 24.04, Git, Bash |
| **Rust** | Rustup, `rustc`, Cargo, rustfmt, Clippy, rustdoc, `jq`, `cargo-deny`, `sccache` |
| **Python** | CPython, uv, Ruff, ty, Import Linter, pytest, Hypothesis |
| **Python wheel** | PyO3, Maturin |
| **TypeScript** | Node.js, pnpm, native TypeScript 7 (`tsc`), Vite+, Vite, Rolldown, Oxfmt, Oxlint, selected anti-slop rules, Vitest, fast-check |
| **Rust verification** | Loom, Miri, Kani, `cargo-fuzz`, `cargo-semver-checks` — run when their targets or baseline exist |
| **Browser verification** | Bombadil and Chrome for Testing — run when the app and test spec exist |
| **Workflow checks** | actionlint, zizmor |
| **Runner utilities** | `curl`, `sha256sum`, `tar`, `install`, `mktemp` |
| **Dependency and release automation** | Dependabot, Release Please |
| **Local CI tools** | GitHub CLI (`gh`), pre-commit, `pre-commit-hooks` |

### Frameworks

- **Testing in CI:** pytest for Python, Vitest for TypeScript, and Rust’s built-in test harness via Cargo. Bombadil is configured for browser tests once there’s a page and a test specification.
- **Web tooling in use:** Vite+ handles local development, builds, and checks.
- **Application frameworks:** FastAPI for the Python server, Solid 2 and Kobalte for the web UI, and Effect 4 for typed errors, services, and streams.

## Citation

Cite the [Galactus repository](https://github.com/2SpaceMasterRace/galactus) and include the release tag or commit used.

## License

[MIT](LICENSE)
