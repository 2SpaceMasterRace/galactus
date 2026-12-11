# Reproducing the report's results

Each result in the project report comes from one command below. Run them from the
repository root unless a step says otherwise. Correctness results (identical outputs,
counts, hashes) should match exactly; timings depend on the machine.

## Setup

```sh
uv sync --locked --no-install-project
```

Toolchains are pinned in `.python-version`, `pyproject.toml` (uv), `rust-toolchain.toml`,
`scripts/rust-tool-versions.env` and `web/.node-version` (with `web/pnpm-lock.yaml`).

## Python tests and coverage

```sh
uv run --no-sync pytest -q -o pythonpath=python --cov=galactus
```

Expected: all tests pass, coverage above the 85% floor.

## Determinism

```sh
PYTHONPATH=python uv run --no-sync python scripts/verify_determinism.py
```

Runs `examples/recipe.json` three times, each in a fresh store and a separate process
with a different `PYTHONHASHSEED`. Expected: `"identical": true`, the same `shards_id`
in every run, and the same SHA-256 over all Parquet files.

## Cache reuse and a lineage trace

```sh
PYTHONPATH=python uv run --no-sync python examples/demo.py
```

Runs the recipe twice in one store; the second run resolves to the same artifact.
Writes the first packed sequence's trace to `evidence/demo.json`.

## Scale

```sh
PYTHONPATH=python uv run --no-sync python scripts/verify_scale.py --documents 50000
```

Writes `evidence/scale.json` with per-step timings, peak memory and
`"correctness_verified": true`. Run it three times to reproduce the median.

## Output equivalence against other toolkits

```sh
PYTHONPATH=python uv run python benchmarks/run_validation.py --count 10000 --repeats 7
```

See `benchmarks/README.md` for the competitor environments and
`benchmarks/results/validation/REPORT.md` for the recorded run. Expected: every engine
keeps 8,571 and drops 1,429 documents with the same decision-vector hash.

## Dashboard

```sh
cd web
pnpm install
pnpm check                                  # schemas, format, lint, types, unit tests, knip
pnpm exec playwright test --trace off       # end-to-end, accessibility, performance budgets
pnpm exec vp build --mode replay
pnpm exec vp preview &                      # serves http://127.0.0.1:4173
pnpm perf:measure                           # frame gaps and drill-down latency
```

Set `PLAYWRIGHT_CHROMIUM_EXECUTABLE` if Chromium is not in Playwright's cache.
`pnpm perf:measure` prints frame-gap quantiles over 10 runs of 3 s and the median and
p95 time to open a run over 20 trials.

## Rust

```sh
./scripts/check-rust
./scripts/check-rust binding
```
