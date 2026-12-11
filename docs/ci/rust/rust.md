# Rust development checks

Run fast checks locally and repeat the full PR suite in CI on a clean checkout. Developers and agents can invoke the checks directly without waiting for a Git hook or a push. Local checks use the native Rust toolchain and do not require Nix.

```sh
./scripts/check-rust                 # Rust library and CLI checks; requires Rustup, Bash and jq
./scripts/check-rust binding         # Separate check; requires Python for PyO3
./scripts/check-rust install cargo-deny
./scripts/check-rust deny
```

The local command reuses Cargo's `target/` directory and prints each command before running it. To retry a failure, rerun that command from the same checkout. The library and CLI checks don't need a Python interpreter.

For the staged checks, install the pinned `pre-commit` version (for example, with `uvx`):

```sh
source scripts/rust-tool-versions.env
uv tool install "pre-commit==$PRE_COMMIT_VERSION"
pre-commit install
pre-commit run
```

- **While editing:** Use `rust-analyzer` diagnostics and run targeted tests with `cargo test -p <crate> <test>`.
- **Before committing:** Use `pre-commit` for formatting checks on changed Rust files and cheap file checks, such as detecting merge conflict markers. Run the staged checks on demand with `pre-commit run`. Keep compilation and tests out of the hook so small commits stay cheap.
- **Before opening or updating a PR:** Run `./scripts/check-rust` for the same formatting, Clippy, rustdoc, and test checks as Linux CI. There is no pre-push hook.
- **During PR review:** Run the checks in CI on a clean checkout. Make snapshot diffs and property-test failures easy to find. Review intentional snapshot changes in the PR diff; CI never accepts them automatically.
- **After merge or on demand:** Run Miri and Kani outside the default PR checks. Enable Kani once there is a harness, a Rust function that describes the property to verify and the bounds to check. The first candidate is packer placement: accepting a document never exceeds the remaining capacity, and rejecting it leaves the bin unchanged.
- **On a schedule or on demand:** Run longer fuzz campaigns. Save minimized failing inputs so failures can be replayed locally.
- **At release:** Release Please maintains a version-bump PR (workspace `Cargo.toml`/`Cargo.lock`, inter-crate dependency versions, `pyproject.toml`, and `uv.lock`). Merging it creates the GitHub Release, which triggers the Rust release workflow: it publishes `galactus-kernels`, `galactus-core`, and `galactus-cli` to crates.io in order (needs the `CARGO_REGISTRY_TOKEN` secret), builds prebuilt `galactus` binaries for Linux/macOS/Windows, and attaches them plus `install.sh` to the release. The native extension also ships with the [Python distribution](../python/python.md#python-distribution).

CI failures should say how to reproduce them locally. For a normal check, show the command; for a property or fuzz failure, include the seed or minimized input.

These workflows do not configure merge requirements. Anyone with merge access can merge without a required approval.

## Verification entry points

| Command | Target or baseline that enables it |
| --- | --- |
| `./scripts/check-rust miri` | `crates/galactus-kernels/tests/miri.rs`; install the pinned nightly with `miri` and `rust-src`. The command enables strict provenance. |
| `./scripts/check-rust loom` | `crates/galactus-kernels/tests/loom.rs`; guard the Loom target with `#![cfg(loom)]`. The command passes `--cfg loom`. |
| `./scripts/check-rust kani` | `crates/galactus-kernels/src/proofs.rs`; include it with `#[cfg(kani)] mod proofs;` and install Kani with `./scripts/check-rust install kani`. |
| `./scripts/check-rust fuzz` | A `cargo-fuzz` package in `crates/galactus-kernels/fuzz/`; install the pinned nightly and `cargo-fuzz`. From the kernel crate directory, initialize with `cargo fuzz init --fuzzing-workspace true` so the fuzz package has a separate workspace. Each target runs for 300 seconds by default; set `FUZZ_SECONDS` to shorten a local run. |
| `./scripts/check-rust semver` | A publishable kernel crate and the released version in `GALACTUS_RUST_SEMVER_BASELINE`. In Actions, set `RUST_SEMVER_BASELINE` to that version. |

Integration-test targets are crates too: give the Miri and Loom files crate-level `//!` documentation. These commands report a skip when their target is absent. GitHub Actions preserves fuzz failure inputs for download. A local replay can pass one of those inputs to `cargo +<pinned-nightly> fuzz run <target> <input>` from the kernel crate directory.

## Rust lint policy

Keep shared lint levels in the Cargo workspace and have member crates inherit them. Start with default Clippy and add specific rules when they prevent a known failure mode.

- **Documentation:** Deny `missing_docs` on public Rust items and `rustdoc::broken_intra_doc_links`. Run `cargo doc --no-deps` so rustdoc checks the links.
- **API visibility:** Enable `unreachable_pub` so items in private modules use `pub(crate)` or narrower visibility unless they are intentionally exported.
- **Unsafe code:** Forbid `unsafe_code` in the pure kernel crate. Where unsafe is permitted, deny `unsafe_op_in_unsafe_fn`, `clippy::undocumented_unsafe_blocks`, and `clippy::missing_safety_doc`.
- **Native resources:** Enable `clippy::mem_forget` and configure `clippy::disallowed_methods` to catch `Box::leak` where code owns resources that must be released. Enable `let_underscore_drop` where immediately dropping a lock or resource guard would defeat its purpose.
- **Numeric boundaries:** Enable `clippy::cast_possible_truncation` where narrowing can corrupt token counts or offsets.
- **Conditional compilation:** Deny `unexpected_cfgs`. Declare custom flags such as `cfg(loom)` when they are introduced, so a typo cannot silently exclude verification code. See [Urgau's write-up on checked `cfg`s](https://blog.rust-lang.org/2024/05/06/check-cfg/).
- **Arrow input validation:** Enable `clippy::unwrap_used` and `clippy::expect_used` in the code that validates raw Arrow inputs. Return contextual errors for malformed batches. Keep deliberate internal assertions outside that scope, following [BurntSushi's distinction between input errors and bugs](https://burntsushi.net/unwrap/).

## Dependency, build, and release tooling

- **`cargo-deny`:** Check dependency licenses and RustSec advisories. Allow multiple versions of a dependency; investigate duplicates with `cargo tree --duplicates` when they cause a specific problem.
- **`cargo-machete`:** Run on demand to find potentially unused direct dependencies. Confirm its findings against supported features and targets before removing anything. See [Benjamin Bouvier's write-up](https://bouvier.cc/cargo-machete).
- **Kernel dependency check:** Inspect the kernel crate's resolved normal and build dependencies with `cargo metadata`. Reject PyO3 and async runtime dependencies so the kernels can build independently of Python and runtime drivers. See [Amos Wenger's case for sans-I/O](https://fasterthanli.me/articles/the-case-for-sans-io).
- **`sccache`:** Use it as the Rust compiler cache in hosted CI. Builds must also work with an empty or unavailable cache. Compare total build time with and without it so cache transfers do not erase the benefit.
- **`cargo build --timings`:** Inspect build timings when compilation slows down. Use the report to find the cause before considering a timing gate.
- **`cargo-llvm-lines`:** Run on demand when build timings point to a slow crate. Inspect which generic functions generate the most LLVM IR before changing an abstraction. See [Nicholas Nethercote's write-up](https://blog.mozilla.org/nnethercote/2020/08/05/how-to-speed-up-the-rust-compiler-some-more-in-2020/).
- **`cargo-semver-checks`:** Compare any Rust crate with a supported public API against its last released version. Skip private crates and crates without a release baseline. Python wheels and Arrow contracts need their own compatibility checks.
- **Changelog:** Release automation generates it. There is no separate handwritten changelog check.

## Tool versions

Use the latest stable upstream release for each tool when setting or updating its pin. Rust is pinned in `rust-toolchain.toml`, so Cargo, Clippy, rustfmt, and rustdoc come from the same release. Other tool versions are in `scripts/rust-tool-versions.env`. GitHub Actions references pin the commits for their stable releases. Dependabot proposes updates for Actions and Cargo dependencies; update the remaining tool pins through PRs.

Use a pinned, compatible nightly only for jobs that require it, such as Miri and fuzzing. For Kani, pin the stable Kani release and use the toolchain it specifies.
