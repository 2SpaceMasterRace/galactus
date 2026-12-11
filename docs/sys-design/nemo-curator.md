# NVIDIA NeMo Curator

**Curator’s key design choice is to give each pipeline stage its own workers.** DataTrove normally sends each shard through the whole pipeline inside one task. Curator can run readers, GPU classifiers, and writers at the same time, with different resources and worker counts for each stage.

## Technical architecture

```text
Python recipe: reader → filter → classifier → writer
                              |
                 Expand composite stages
                              |
            XennaExecutor (default, built on Ray)
                              |
          Stream tasks between stage worker pools

  Input files
       |
       v
  Readers (CPU) ──> Filters (CPU) ──> Classifiers (GPU) ──> Writers (CPU)
                       |                      |                   |
                  own worker count      own GPU budget      output files

  Text tasks carry a DocumentBatch: an Arrow table or pandas DataFrame.
```

- A **stage** declares what it accepts and produces, what resources it needs, and how it processes a task. It can emit one task, split it into several, or drop it. A GPU stage can load its model during setup and reuse it across batches.
- A **task** carries the payload, task identity, metadata, and stage performance stats. Text uses `DocumentBatch`; audio, image, and video have their own task types.
- The **executor** handles scheduling. Cosmos-Xenna runs stages in streaming mode by default; Ray Data and Ray actor pools are other backends. Resuming is opt-in: compatible stages can use a local checkpoint directory to skip finished source partitions.

Sources: [pipeline](https://github.com/NVIDIA-NeMo/Curator/blob/main/nemo_curator/pipeline/pipeline.py), [stage interface](https://github.com/NVIDIA-NeMo/Curator/blob/main/nemo_curator/stages/base.py), [text task](https://github.com/NVIDIA-NeMo/Curator/blob/main/nemo_curator/tasks/document.py), [Xenna executor](https://github.com/NVIDIA-NeMo/Curator/blob/main/nemo_curator/backends/xenna/executor.py).

## Repository and GitHub setup

```text
Curator/
├── nemo_curator/
│   ├── pipeline/     recipe composition and execution planning
│   ├── stages/       readers, filters, classifiers, dedup, writers
│   ├── tasks/        data passed between stages
│   └── backends/     Xenna, Ray Data, Ray actor pools
├── tutorials/        runnable recipes by modality
├── benchmarking/     performance tooling
├── tests/            CPU suites and named GPU test groups
├── docker/           container builds
├── fern/             docs source and versioned docs
└── .github/          workflows, CODEOWNERS, PR template, Dependabot
```

```text
Pull request
  ├── Ruff, pre-commit, secret scanning
  └── Fern checks for docs changes

PR mirror / merge queue / main / nightly
  ├── CPU pytest suites split by source area
  ├── Build one container → run named GPU test groups against it
  ├── Check installation with pip and uv across dependency extras
  └── Combine test results and publish coverage to Codecov

Manual release (dry-run by default)
  └── Validate commit → version-bump step → build wheel + source archive
       → install the wheel and verify import/version
       → publish to PyPI via OIDC → finalize the GitHub Release

Docs publish separately via Fern, on docs tags or manual dispatch.
```

GitHub lists **`Nemo_CICD_Test`**, **`codecov/patch`**, and **`install-test-summary`** as required checks on `main`. Curator targets **80% coverage of changed lines**. `CODEOWNERS` assigns reviewers by area, and Dependabot opens grouped weekly `uv.lock` updates. The Dockerfile still supports CI and local builds; NVIDIA stopped publishing new Curator images to NGC starting with 26.09. The latest [GitHub release](https://github.com/NVIDIA-NeMo/Curator/releases/tag/v1.4.0) and [PyPI package](https://pypi.org/project/nemo-curator/1.4.0/) at the time of review were both `1.4.0`.

Sources: [CPU/GPU CI](https://github.com/NVIDIA-NeMo/Curator/blob/main/.github/workflows/cicd-main.yml), [installation checks](https://github.com/NVIDIA-NeMo/Curator/blob/main/.github/workflows/install-test.yml), [release workflow](https://github.com/NVIDIA-NeMo/Curator/blob/main/.github/workflows/release.yml), [coverage config](https://github.com/NVIDIA-NeMo/Curator/blob/main/codecov.yml).

## What this gives us for Galactus

**Keep the pipeline separate from the executor, and make the batch interface explicit.** Curator shows why that matters: a CPU reader and a GPU classifier have very different needs, yet the recipe doesn’t have to know how either is scheduled. Galactus can start with a local executor and Arrow batches across the Python–Rust boundary, then measure throughput per stage before deciding whether separate worker pools are worthwhile.

For the eventual README, the distinction to emphasize is what happens **after** each stage: Galactus records why a document was kept or dropped and lets someone trace a packed sequence back to its sources. That gives us a clearer product story than leading with executor choices.
