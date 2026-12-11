# DataTrove

DataTrove is a **Python library for composing streaming data pipelines**. The pipeline defines what happens to each document; the executor decides where the work runs and how it’s split up. On GitHub, it runs Ruff and pytest on PRs, and publishing to PyPI is a separate, manually triggered workflow.

## Technical architecture

```text
Python recipe: [Reader, Extractor, Filter, ..., Writer]
                              |
                              v
                     Pick an executor
      Local processes / Slurm arrays / Ray / HF Jobs (experimental)
                              |
                   Launch tasks by rank
                     rank / world_size
                              |
                              v
       Each task runs the whole pipeline on its own shard

  local files / S3 / Hugging Face
                  |
          DataFolder (fsspec)
                  |
               Reader
                  |  stream of Document objects
                  v
     Extract → Filter → Tag / Score / Tokenize → Writer
                                                  |
                                              output files

     Per task: logs + stats + completion marker in logging_dir
```

- **The unit of data is a `Document`.** Readers turn source records into objects with text, an ID, metadata, and optional media. Most blocks take a stream of documents and yield another stream. A simple custom block can be a Python function; it doesn’t need to inherit from a class.
- **The usual split is by file.** With three tasks, rank 0 takes files 0, 3, 6; rank 1 takes 1, 4, 7; and so on. The normal disk reader doesn’t split a single large file among workers.
- **Resume works at task granularity.** After a task succeeds, DataTrove writes its stats and a completion marker. Relaunching the same job skips completed ranks. Keep the inputs and task count unchanged so the sharding still matches.
- **Algorithms that need global information use multiple jobs.** The [MinHash example](https://github.com/huggingface/datatrove/blob/main/examples/minhash_deduplication.py) runs four dependent jobs: compute signatures → find matching pairs → build duplicate clusters → reread the input and write the survivors.

Sources: [`data.py`](https://github.com/huggingface/datatrove/blob/main/src/datatrove/data.py), [`executor/base.py`](https://github.com/huggingface/datatrove/blob/main/src/datatrove/executor/base.py), [disk reader](https://github.com/huggingface/datatrove/blob/main/src/datatrove/pipeline/readers/base.py).

## Repository layout

```text
datatrove/
├── src/datatrove/
│   ├── data.py           Document and Media
│   ├── io.py             DataFolder and filesystem helpers
│   ├── pipeline/         readers, writers, filters, dedup, tokens, stats, ...
│   ├── executor/         local, Slurm, Ray, Hugging Face Jobs
│   ├── tools/            CLI helpers: inspect data, merge stats, track jobs
│   └── utils/            shared implementation, including stats
├── examples/             recipes, including FineWeb and MinHash dedup
├── tests/                pipeline and executor tests
├── pyproject.toml        package metadata, optional extras, setuptools
├── uv.lock               locked development and test dependencies
├── Makefile              local Ruff and pytest commands
├── .pre-commit-config.yaml
├── CONTRIBUTING.md       issue triage and PR process
├── AGENTS.md             coding and testing guidance for agents
└── .github/              workflows, Dependabot config, PR template
```

The local loop uses `uv sync --extra dev`, a Ruff pre-commit hook, `make quality` for **changed Python files**, and `make test` for pytest. External contributors generally need a maintainer-approved issue before opening a PR. The [PR template](https://github.com/huggingface/datatrove/blob/main/.github/PULL_REQUEST_TEMPLATE.md) asks why the change matters, whether the author hit the problem, and how they verified the fix.

## GitHub CI and releases

```text
PR to main / push to main
  |
  +-- Test & Check Code Quality
        +-- Python 3.12: Ruff lint + format check
        +-- Python 3.11: pytest
        +-- Python 3.12: pytest
        +-- Python 3.13: pytest

Push
  +-- TruffleHog secret scan, full Git history, verified findings only

Weekly
  +-- Dependabot groups GitHub Actions dependency updates

Manual PyPI release
  |
  +-- Run the same quality and test workflow
       |
       +-- Build wheel + source distribution
            |
            +-- Install the built wheel and rerun pytest
                 |
                 +-- Publish to PyPI via Trusted Publishing (OIDC)
                      |
                      +-- Tag the published commit v<version>
```

1. **Normal test CI trims the GPU dependencies.** It exports the locked test environment, drops vLLM, SGLang, bitsandbytes, and the original Torch entry, then installs the locked Torch version as a CPU build. Pytest runs on four workers, keeping each test file on one worker.
2. **Release CI tests what users will install.** The wheel install and pytest run must pass **before** PyPI publishing. The Git tag is created **after** publishing, so a failed upload doesn’t leave a release tag. The workflow creates the tag; it doesn’t create the GitHub Release page. The latest published release at the time of review was [`v0.10.1`](https://github.com/huggingface/datatrove/releases/tag/v0.10.1), also available on [PyPI](https://pypi.org/project/datatrove/0.10.1/).

Sources: [test workflow](https://github.com/huggingface/datatrove/blob/main/.github/workflows/testing.yml), [release workflow](https://github.com/huggingface/datatrove/blob/main/.github/workflows/pypi-release.yml), [secret scanning](https://github.com/huggingface/datatrove/blob/main/.github/workflows/trufflehog.yml), [Dependabot config](https://github.com/huggingface/datatrove/blob/main/.github/dependabot.yml). GitHub reports `main` as protected; the full merge and approval settings could not be verified from public data.

## What this gives us for Galactus

**Start with a local executor that streams each input shard through the whole pipeline.** DataTrove shows how far a simple ordered recipe can go. Python can own orchestration, shard assignment, and file I/O; the Rust kernel can process bounded batches through the backend adapter. A stage describes the work it does, so worker count and scheduling stay out of the recipe.

**Make a completed shard safe to reuse.** DataTrove skips ranks by checking for [completion markers](https://github.com/huggingface/datatrove/blob/e91938ecf568279e78e57d14cd56dd0b3de1636e/src/datatrove/executor/base.py). Galactus could record the input snapshot, recipe version and settings, and shard assignments in a run manifest under `.galactus/`. Keep shard IDs independent of worker count and mark a shard complete only after its outputs and lineage records are committed. A useful verification check is to interrupt a run, resume it with a different worker count, and compare its dataset and lineage with an uninterrupted run.

**Record filter decisions as data.** DataTrove's [optional exclusion writer](https://github.com/huggingface/datatrove/blob/e91938ecf568279e78e57d14cd56dd0b3de1636e/src/datatrove/pipeline/filters/base_filter.py) can save rejected documents with a reason. In Galactus, a decision record could carry the source document ID, stage, outcome, and reason. The packer could then record which source document contributes each token span in a packed sequence. That lets someone trace the sequence back through the decisions without copying the original text into the lineage records.

**Use separate passes when a stage needs the whole dataset.** DataTrove's MinHash example makes the dependencies between passes explicit. If Galactus adds dataset-wide deduplication, workers can compute fingerprints per shard, resolve duplicates across shards, then apply the saved decisions. Verify that two copies of a document land in the same duplicate group even when they arrive in different shards. The first version can run those passes locally.
