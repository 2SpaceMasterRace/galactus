```text
 Galactus Rust workspace
   kernels crate (pure Rust)       PyO3 crate (thin binding)
             |                            |
             +------------+---------------+
                          |
               GitHub-hosted Actions
                          |
    +---------------------+--------------------------+
    |                     |                          |
 PR / push to main     Main / manual PR          Scheduled / manual
 Linux, pinned Rust    Linux                     Linux
    |                     |                          |
    +-- cargo fmt         +-- Miri                   +-- Longer fuzz runs
    +-- cargo clippy      |   Skip until kernel          Save failing inputs
    +-- cargo doc         |   Miri tests exist
    +-- cargo test        |
    |   +-- Unit tests    |
    |   +-- Integration   +-- Kani
    |   +-- Doc tests         Packer placement;
    |   +-- Properties        skip until a harness exists
    |   +-- Snapshots
    |
    +-- Focused Loom models
        Once we own a concurrency primitive


 Separate PR job: compile, lint and document the PyO3 crate


 Rust build and release tooling
    |
    +-- cargo-deny: licenses and advisories
    +-- cargo-machete: find potentially unused dependencies on demand
    +-- cargo metadata: keep PyO3 and async runtimes out of the kernel graph
    +-- sccache: cache hosted Rust compilation
    +-- cargo build --timings: diagnose slow builds
    +-- cargo-llvm-lines: diagnose LLVM IR growth on demand
    +-- cargo-semver-checks: compare supported Rust APIs with a release baseline


 Python CI / release iteration
    |
    +-- PyO3 vs. Python reference on the same Arrow batches
    +-- Concurrent calls under free-threaded Python
    +-- Native sanitizer job when the binding is ready
    +-- Build and publish wheels containing the Rust extension
```
