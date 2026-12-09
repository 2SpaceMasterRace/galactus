```text
 Galactus Python package
   Python source + uv.lock             Rust extension + Cargo.lock
              |                                    |
              +------------------+-----------------+
                                 |
                      GitHub-hosted Actions
                                 |
       +-------------------------+-----------------------+
       |                         |                       |
 Python checks              Native wheel checks      Rust workflow
 Required on PRs            Separate PR job          Runs in parallel
       |                         |
       +-- Locked dependencies   +-- Build wheel with Maturin
       |   No Galactus build     +-- Install and import _core
       +-- Ruff format + lint    +-- Compare both backends once
       +-- ty + Import Linter        tests/native/ exists
       +-- pytest + Hypothesis
           Against Python source

 Local: same commands; pre-commit runs Ruff on staged Python files.

 Later: free-threaded tests once there is a real Rust operation to call
         concurrently; wheel publishing when a release is ready.
```
