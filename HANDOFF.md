# Python backend handoff

This branch adds the Python reference pipeline, storage, lineage, API transports,
tests, schemas, examples and benchmark validation to the shared repository.
The Rust and TypeScript implementations remain teammate-owned.

## Source checks

Run from the repository root with uv 0.13.13 and Python 3.15.2:

```sh
uv sync --locked --no-install-project
uv run --no-sync ruff format --check
uv run --no-sync ruff check
uv run --no-sync ty check
PYTHONPATH=python uv run --no-sync lint-imports
uv run --no-sync pytest --cov=galactus
PYTHONPATH=python uv run --no-sync python examples/demo.py
PYTHONPATH=python uv run --no-sync python scripts/export_schemas.py --check
uv run --no-sync python scripts/check_negative_types.py
```

The development group includes the server dependencies used by unit tests. Runtime
server, Redis and benchmark dependencies also have optional installation extras.
The distribution name and version remain `galactus-py` 0.1.0, matching Cargo.
The older alpha entries in CHANGELOG.md describe the standalone prototype history.

## Interfaces

- SDK: `python/galactus/client.py`; `backend="reference"` explicitly selects Python.
- Native adapter: `_backend.py` loads the extension and validates the proposed ABI.
- Native signatures: `_core.pyi`; parity test: `tests/integration/test_native.py`.
- Recipe models: `recipes.py`; the original `recipe.py` imports remain compatible.
- HTTP models: `server/models.py`; contracts: `schemas/` and `fixtures/`.
- Frontend connection instructions: `docs/integration.md`.

The shared Cargo workspace and build configuration exist, but the extension currently
exports no pipeline operations. Native comparisons, Arrow ownership/GIL tests and
frontend end-to-end validation remain pending. An importable wheel is not proof of
native pipeline parity. Do not mark those checks complete based on a skipped job.

The RFCs remain proposals until reviewed by the component owners. Remote/S3 inputs,
full-stack free-threaded validation and full-pipeline competitor benchmarks are not
complete. The benchmark report in `benchmarks/results/validation/REPORT.md` covers
only the restricted nonempty-document filtering adapters, not native speedups.

Historical standalone evidence is described in `docs/implementation-report.md`;
its `evidence/` references belong to the earlier standalone archive. Use fresh CI
results for this repository branch rather than treating that evidence as a new run.
