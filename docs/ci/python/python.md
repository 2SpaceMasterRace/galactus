# Python development checks

Run the same fast checks locally and in [GitHub Actions](../../../.github/workflows/python.yml). They use the source tree and locked dependencies. They only need uv and Python; there is no Rust or Nix setup.

From the repository root, use the uv version in [`pyproject.toml`](../../../pyproject.toml). uv reads the Python version from [`.python-version`](../../../.python-version).

```sh
uv sync --locked --no-install-project
uv run --no-sync ruff format --check
uv run --no-sync ruff check
uv run --no-sync ty check
PYTHONPATH=python uv run --no-sync lint-imports
uv run --no-sync pytest -o pythonpath=python
```

`--no-install-project` matters: installing Galactus from source would build the Rust extension. The pytest command runs `tests/unit/` against `python/galactus/`. Use Hypothesis for properties of the code as it lands, and keep these tests runnable without a server or network.

- **While editing:** Use ty in the editor. Pass a file or `-k <name>` to pytest to run fewer tests.
- **Before committing:** Run Ruff on staged Python files with `pre-commit`. Install the shared version once:

  ```sh
  source scripts/rust-tool-versions.env
  uv tool install "pre-commit==$PRE_COMMIT_VERSION"
  pre-commit install
  ```

- **Before merging:** GitHub requires `Python checks` and `Kernel checks`. They run in parallel. Anyone with merge access can merge without a required approval.

## Lint and type policy

- **Types:** ty checks the package and tests. Annotate public and adapter interfaces; let the checker infer locals and obvious private helpers. Use a rule-specific exception if a dependency's types require it. The checker rejects blanket and unused ignores.
- **Formatting and lint:** Ruff handles formatting, missing public docstrings, mutable defaults, broad exception catches, and stale `noqa` comments. Use Google-style public docstrings. Keep `assert` for tests; library input checks must also work under `python -O`.
- **Imports:** Import Linter keeps direct Pydantic imports in the YAML and HTTP model modules. Ruff keeps `galactus._core` imports in the backend adapter. Parse external inputs at those boundaries and pass typed values into the rest of the package.

## Native wheel checks

The separate job builds a wheel with Maturin and the locked Cargo dependencies. It installs the wheel and imports the compiled extension. Backend comparisons run against the installed wheel when `tests/native/` exists.

To reproduce the job locally with the Rust toolchain installed, use a separate environment:

```sh
(
    set -e
    scratch=$(mktemp -d)
    trap 'rm -r -- "$scratch"' EXIT
    export UV_PROJECT_ENVIRONMENT="$scratch/venv"

    MATURIN_PEP517_ARGS=--locked uv build --wheel --out-dir "$scratch/wheels"
    uv sync --locked --no-install-project
    uv pip install --python "$UV_PROJECT_ENVIRONMENT/bin/python" --no-deps "$scratch"/wheels/*.whl
    uv run --no-sync python -I -c 'from galactus import _core; print(_core.__file__)'

    if [ -d tests/native ]; then
        uv run --no-sync pytest tests/native
    fi
)
```

Add a free-threaded job once there is a real Rust operation to call from several threads. The wheel job does not publish the package.
