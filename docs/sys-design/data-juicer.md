# Data-Juicer

**Data-Juicer is a recipe-driven toolkit for processing and inspecting multimodal datasets.** An ordered YAML recipe names operators and their settings. The same system can run a recipe on a small sample, analyze scores before choosing thresholds, or execute a full dataset build locally or on Ray.

## Technical architecture

```text
YAML recipe: input dataset + ordered operators + export settings
                         |
                resolve operator names
                         |
  input files / dataset → load rows and validate schema
                         |
          +--------------+-----------------+
          |              |                 |
   default / local    ray              ray_partitioned
   Hugging Face       Ray Data         Ray Data partitions
   Datasets                            + checkpoint/resume
          |              |                 |
          +--------------+-----------------+
                         |
              run operators → export dataset
                         |
              optional sampled debug traces

dj-analyze: run scoring/tagging → export statistics and reports
```

- **Operators act on dataset rows or batches.** The [loader][op-loader] instantiates each named operator from a registry. A mapper transforms records, a filter calculates stats and applies a predicate, and a deduplicator can consider multiple rows. The [filter implementation][filter] can compute stats without dropping rows (`reduce=False`). The [analysis command][analyze] uses filter statistics and tagging operators to produce summaries such as distributions and correlations.
- **Executors choose how to process the dataset.** [`dj-process`][process-cli] selects the [local executor][local-executor], which uses Hugging Face Datasets and can run operator work in multiple processes, or a [Ray Data executor][ray-executor]. The [partitioned executor][partitioned-executor] can save Parquet checkpoints after selected operations and validates the input against saved [partition metadata][partition-validation] on resume. At a configured global operation, such as dataset-wide deduplication, it combines the partitions. Optional [operator fusion][processing] can change the execution order; fusion and checkpointing are incompatible in the default executor.
- **Tracing is opt-in and sampled.** The [tracer][tracing] collects changed mapper examples and rejected filter rows, up to a per-operator limit (10 by default). Those examples help debug a recipe, but cannot account for every decision. Dataset export is separate, and whether stats are retained depends on [export settings][export].

## Repository layout

```text
data-juicer/
├── data_juicer/             Python import package
│   ├── config/              config loader, defaults, example recipes
│   ├── core/                datasets, executors, analysis, export, tracing
│   ├── ops/                 operator families; MinHash C++/Cython sources in deduplicator/
│   ├── analysis/            analysis routines
│   ├── download/, format/   dataset downloaders and format adapters
│   └── tools/, utils/       package tooling and shared utilities
├── tools/                   process/analyze/install commands and dataset utilities
├── demos/                   runnable YAML recipes and example data
├── tests/                   package tests, fixtures, performance benchmark, tests/run.py
├── docs/                    guides, operator reference, Sphinx source in sphinx_doc/
├── scripts/, thirdparty/    cluster launch scripts and external model/ecosystem setup
├── pyproject.toml, uv.lock  package metadata, CLI entry points, dependency lock
├── hatch_build.py           native extension build hook for Hatchling
├── Dockerfile{,.embodied}   standard and embodied-AI container definitions
└── .github/workflows/       checks, benchmarks, documentation and publishing
```

Sources: [pinned repository tree][dj-tree], [package metadata][dj-package], [build hook][dj-build-hook], [example recipes][dj-demos], [developer guide][dj-develop].

## GitHub CI and releases

Configured at [`f535c20`][dj-head], the December 9, 2026 `main` commit that changed PyPI wheel publishing:

```text
Push or PR                 → pre-commit (Ubuntu, Python 3.10)
PR or manual dispatch      → partial unit tests: standalone + Ray → combined coverage
Thu 23:00 UTC or manual    → regression: standalone + Ray → combined coverage → badge
Push to main or manual     → GPU performance benchmark

Packaging-path PR, published release, or manual dispatch with a tag
   └── sdist → pure-Python fallback + Linux x86-64 native wheels (CPython 3.10–3.13)
         └── verified artifacts → PyPI on release or with manual publish enabled
Published release or manual dispatch → Docker Hub (version tag + latest)
Filtered PR → Sphinx preview artifact; main/tag push or manual → gh-pages
```

- **Test selection and runner constraints.** Pre-commit runs isort, Black, Flake8, operator-doc generation and secret scanning; its config excludes `tests/`, `docs/`, Markdown and most demos. The unit-test workflows request runners labeled `GPU` and `unittest`, use the `Testing` environment for test jobs, and install `[all]` from source in Docker Compose. Compose uses a preloaded test image, an external cache volume and NVIDIA GPUs for its Ray head and worker. The partial runner maps changed Python files under `data_juicer/` and `tests/` against `origin/main` (excluding `__init__.py`), includes config tests and falls back to the full tagged suite if a mapping is missing; the regression runner skips diff selection. Both Ray jobs also run the ElasticJuicer pytest suite. [Pre-commit workflow][dj-precommit] · [Hook config][dj-hooks] · [PR tests][dj-partial] · [Regression tests][dj-regression] · [Test selection][dj-selection] · [Compose][dj-compose]
- **Observed checks and protection, December 10, 2026.** On the pinned push, [pre-commit][dj-precommit-run] and the [Sphinx workflow][dj-docs-run] succeeded; the [configured benchmark][dj-perf] was [waiting for `Testing` environment review][dj-perf-run]. A [recent PR-test run][dj-partial-run] succeeded, and another [showed the same review wait][dj-partial-wait]. GitHub's [Branches page][dj-branches] identifies `main` as protected by branch protections; the [public Rulesets page][dj-rules] lists none. The [branch protection API][dj-protection] was rate-limited during review, so the required check names, PR approval count and bypass settings were not verified.
- **PyPI builds verify the artifacts they publish.** The [pinned workflow][dj-pypi-workflow] builds the sdist from the release tag (or the PR merge commit for packaging-path PRs), then builds both kinds of wheel from that sdist. The fallback disables the build hook and is checked for pure-wheel metadata, installed and smoke-tested. The native matrix targets `manylinux_2_28` x86-64; it tests the installed MinHash implementation and `dj-process --help`, and checks both extension files and wheel metadata. All distributions also run through `twine check --strict`. Upload uses a PyPI token and depends on all three packaging jobs; the unit and benchmark workflows run independently. Manual dispatch takes an existing tag and defaults to build-only. The [PR #1225 packaging run][dj-native-run] succeeded with `publish` skipped.
- **Published files and package names.** As of December 10, the latest [GitHub Release][dj-release] was `v1.6.3` (November 24, 2026 UTC, tag commit `b5fb99b`); its [assets][dj-assets] contain a `py3-none-any` wheel and GitHub's two source archives. The [official PyPI distribution][dj-pypi] is `py-data-juicer`, imported as `data_juicer`; the [installation guide][dj-install] uses the distribution name. PyPI `1.6.3` declares Python `>=3.10,<4` and lists one `py3-none-any` wheel and one sdist, uploaded November 24. The bare `data-juicer` [PyPI lookup][dj-bare-pypi] returned 404; [`datajuicer`][dj-other-pypi] points to a different repository. The [v1.6.3 release-triggered PyPI job][dj-old-publish] failed at `Build package`; the index confirms the artifacts exist, but that run does not establish how they were uploaded. The verified native-wheel workflow arrived on `main` after this release.
- **Docker and docs publish separately.** The [Docker release job][dj-docker] runs on a `docker`-labeled runner and pushes `datajuicer/data-juicer` to Docker Hub with the version from `data_juicer/__init__.py` and `latest`; the [v1.6.3 Docker run][dj-docker-run] succeeded. A [separate mirror workflow][dj-oss] requests `docker-internal` for its Monday 16:00 UTC or manual sync of `latest` to Aliyun OSS. The [Sphinx workflow][dj-docs-workflow] previews matching PRs on open or synchronize (Markdown, docs, package Python, manifest or workflow changes). Pushes to `main`, tag pushes and manual runs can publish to `gh-pages`; a manual full rebuild is optional. The [public docs][dj-docs] are served separately from the package and image registries.

## What this gives us for Galactus

1. **Make a recipe easy to validate before a full run.** Parse it at the Python input boundary into a typed, ordered list of supported stages. Report the stage and field when validation fails, and check each stage’s required columns against the schema it will receive. A preview can run the same stages in a separate workspace on a reproducible sample, recording the input snapshot and sampled document IDs. Label dataset-wide results such as deduplication as sample-only, since full-corpus duplicates may be absent from the sample.
2. **Show what a threshold changes.** Build on [Dolma’s separation of scores and decisions](dolma.md#what-this-gives-us-for-galactus): display a score distribution and counts by keep/drop reason, then let someone inspect a few examples. Derive the counts from recorded decisions; the example limit should never change which decisions or pack-to-source mappings are persisted.
3. **Preserve recipe order in the first executor.** Data-Juicer shows the trade-off: fusion can save passes through the data, but reordering can change what a later stage sees and complicate resume. Measure stage time and intermediate data size before adding an optimizer. If a measured bottleneck warrants fusion, compare the outputs, decision records, and token-to-source mappings with the straightforward executor using the same input and recipe.

[op-loader]: https://github.com/datajuicer/data-juicer/blob/f535c2046c379d9222ee563fe960c421ef51403e/data_juicer/ops/load.py
[filter]: https://github.com/datajuicer/data-juicer/blob/f535c2046c379d9222ee563fe960c421ef51403e/data_juicer/ops/base_op.py#L983-L1015
[analyze]: https://datajuicer.github.io/data-juicer/en/main/docs/AnalyzeData.html
[process-cli]: https://github.com/datajuicer/data-juicer/blob/f535c2046c379d9222ee563fe960c421ef51403e/tools/process_data.py#L18-L41
[local-executor]: https://github.com/datajuicer/data-juicer/blob/f535c2046c379d9222ee563fe960c421ef51403e/data_juicer/core/executor/default_executor.py
[ray-executor]: https://github.com/datajuicer/data-juicer/blob/f535c2046c379d9222ee563fe960c421ef51403e/data_juicer/core/data/ray_dataset.py
[partitioned-executor]: https://datajuicer.github.io/data-juicer/en/main/docs/PartitionAndCheckpoint.html
[partition-validation]: https://github.com/datajuicer/data-juicer/blob/f535c2046c379d9222ee563fe960c421ef51403e/data_juicer/core/executor/ray_executor_partitioned.py#L2496-L2545
[processing]: https://datajuicer.github.io/data-juicer/en/main/docs/ProcessData.html
[tracing]: https://datajuicer.github.io/data-juicer/en/main/docs/Tracing.html
[export]: https://datajuicer.github.io/data-juicer/en/main/docs/Export.html

[dj-head]: https://github.com/datajuicer/data-juicer/commit/f535c2046c379d9222ee563fe960c421ef51403e
[dj-tree]: https://github.com/datajuicer/data-juicer/tree/f535c2046c379d9222ee563fe960c421ef51403e
[dj-package]: https://github.com/datajuicer/data-juicer/blob/f535c2046c379d9222ee563fe960c421ef51403e/pyproject.toml
[dj-build-hook]: https://github.com/datajuicer/data-juicer/blob/f535c2046c379d9222ee563fe960c421ef51403e/hatch_build.py
[dj-demos]: https://github.com/datajuicer/data-juicer/tree/f535c2046c379d9222ee563fe960c421ef51403e/demos
[dj-develop]: https://datajuicer.github.io/data-juicer/en/main/docs/DeveloperGuide.html
[dj-precommit]: https://github.com/datajuicer/data-juicer/blob/f535c2046c379d9222ee563fe960c421ef51403e/.github/workflows/pre-commit.yml
[dj-hooks]: https://github.com/datajuicer/data-juicer/blob/f535c2046c379d9222ee563fe960c421ef51403e/.pre-commit-config.yaml
[dj-partial]: https://github.com/datajuicer/data-juicer/blob/f535c2046c379d9222ee563fe960c421ef51403e/.github/workflows/unit-test-partial.yml
[dj-regression]: https://github.com/datajuicer/data-juicer/blob/f535c2046c379d9222ee563fe960c421ef51403e/.github/workflows/unit-test.yml
[dj-selection]: https://github.com/datajuicer/data-juicer/blob/f535c2046c379d9222ee563fe960c421ef51403e/data_juicer/utils/unittest_utils.py
[dj-compose]: https://github.com/datajuicer/data-juicer/blob/f535c2046c379d9222ee563fe960c421ef51403e/.github/workflows/docker/docker-compose.yml
[dj-perf]: https://github.com/datajuicer/data-juicer/blob/f535c2046c379d9222ee563fe960c421ef51403e/.github/workflows/perf-bench.yml
[dj-precommit-run]: https://github.com/datajuicer/data-juicer/actions/runs/48246332857
[dj-docs-run]: https://github.com/datajuicer/data-juicer/actions/runs/48246332672
[dj-perf-run]: https://github.com/datajuicer/data-juicer/actions/runs/48246332737
[dj-partial-run]: https://github.com/datajuicer/data-juicer/actions/runs/48263692304
[dj-partial-wait]: https://github.com/datajuicer/data-juicer/actions/runs/48455339399
[dj-branches]: https://github.com/datajuicer/data-juicer/branches
[dj-rules]: https://github.com/datajuicer/data-juicer/rules
[dj-protection]: https://api.github.com/repos/datajuicer/data-juicer/branches/main/protection
[dj-pypi-workflow]: https://github.com/datajuicer/data-juicer/blob/f535c2046c379d9222ee563fe960c421ef51403e/.github/workflows/publish-pypi.yml
[dj-native-run]: https://github.com/datajuicer/data-juicer/actions/runs/48239770377
[dj-release]: https://github.com/datajuicer/data-juicer/releases/tag/v1.6.3
[dj-assets]: https://github.com/datajuicer/data-juicer/releases/expanded_assets/v1.6.3
[dj-pypi]: https://pypi.org/project/py-data-juicer/1.6.3/
[dj-install]: https://datajuicer.github.io/data-juicer/en/main/docs/tutorial/Installation.html
[dj-bare-pypi]: https://pypi.org/pypi/data-juicer/json
[dj-other-pypi]: https://pypi.org/project/datajuicer/0.0.3/
[dj-old-publish]: https://github.com/datajuicer/data-juicer/actions/runs/45358007439/job/138320588924
[dj-docker]: https://github.com/datajuicer/data-juicer/blob/f535c2046c379d9222ee563fe960c421ef51403e/.github/workflows/publish-docker.yml
[dj-docker-run]: https://github.com/datajuicer/data-juicer/actions/runs/45358007280
[dj-oss]: https://github.com/datajuicer/data-juicer/blob/f535c2046c379d9222ee563fe960c421ef51403e/.github/workflows/publish-docker-oss.yml
[dj-docs-workflow]: https://github.com/datajuicer/data-juicer/blob/f535c2046c379d9222ee563fe960c421ef51403e/.github/workflows/deploy_sphinx_docs.yml
[dj-docs]: https://datajuicer.github.io/data-juicer/en/main/
