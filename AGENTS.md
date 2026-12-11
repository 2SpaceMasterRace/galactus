# Galactus engineering

## What we are building against

The pipeline follows Ruiyang Wang's Stanford CS246 lecture *Data Preparation
for LLM Pretraining*
([slides](https://web.stanford.edu/class/cs246/slides/20-guest.pdf)). Its
stage order, parameters and published numbers (FineWeb, Llama 3, DeepSeek,
Qwen, Gopher, C4) are the reference. Read
[`docs/sys-design/cs246-data-prep.md`](docs/sys-design/cs246-data-prep.md)
before any pipeline stage; web fetch cannot extract the PDF. Milestones R0–R9
and their acceptance bar are in [`docs/system-design.md`](docs/system-design.md).

## Starting a milestone

Do all of these before writing code, and stop for the user's answer where marked:

1. **Read the spec.** Implement what the milestone's row in `system-design.md`
   and the reference say. Each departure from them (a sizing model, a
   definition such as "paragraph", a dropped step) is a question for the user,
   asked before the change, with the reason from the data.
2. **Deepen, don't widen.** Answer four questions: what would a top practitioner
   do here that was not asked for; what is the rawest material (raw crawl
   rather than an already-curated dataset); which methods and tools they would
   use; and what besides us shows the result is right — a reference
   implementation run on the same input, brute force on a sample, the
   theoretical curve, planted cases with known answers.
3. **Think in the five mental models** from
   [What makes each person's code good](#what-people-say-about-their-code):
   data-oriented design (bytes and memory accesses per item), matklad (test
   features, purity first, concrete code), Eric Zhang (a small API, a human
   message on every error), BurntSushi (numbers in comments and docs,
   deterministic output), Jon Gjengset (a trade-offs section, Loom and Miri
   where state is shared).
4. **Fetch the data.** Download a missing dataset into `data/demo/` (ignored by
   Git), pinned by path or revision, and check each archive.
5. **Show the CLI.** List every new subcommand and flag with its default,
   matching the style of the existing `galactus` commands. **Stop until the
   user approves the names and defaults.**

## Git

Commit on `main`, author and committer
`2SpaceMasterRace <82216693+2SpaceMasterRace@users.noreply.github.com>`, with no
co-author trailer. `main` requires the Kernel, Python and TypeScript checks, so
publish by pushing `main` to a temporary branch, opening a pull request,
merging it with a merge commit once those checks pass, and deleting the branch.

## For every implementation

1. **Pick the regime, then model.** First decide whether the code is bound by
   performance. Where it is not, model the domain for a human reader: the
   nouns, the operations on them, the valid states, and what each transition
   preserves. Where it is, model what the CPU does: account separately for
   bytes, allocations, I/O, and hot-loop work, and reshape the problem until it
   maps cleanly onto the hardware. Galactus has both; say which parts are which.
   Use enums or meaningful types when they rule out real mistakes. Parse and
   validate at the edge, then let the core work on those types as plain values
   in and values out, with the caller doing the I/O. Put non-obvious
   constraints in code, tests, or concise comments.
2. **Design for change.** Writing code is easy; evolving it is hard. Know what
   you promise: a public API, a file format, a CLI flag, a Parquet schema. Keep
   that surface narrow and explicit so the implementation behind it can be
   replaced, and keep the rest closed and concrete. Add an extension point when
   a second caller needs it. Skip big upfront modeling: do the obvious next
   thing, and build a throwaway toy when the design question is open.
3. **Subtract first.** Read the existing path, reuse the logic that already
   earns its place, and remove incidental complexity before adding a layer.
   Prefer concrete code and less shared mutable state. Separate ownership and
   merge the results before reaching for locks.
4. **Work in small, checked steps.** For a bug, reproduce it and find the first
   wrong decision. For a feature, make one real path work and run it before
   adding another. Give writes a clear commit point; make retries skip committed
   work or produce a fresh run without changing existing output. Exercise the
   failure path when publication or retry behavior changes.
5. **Test features at their normal interfaces.** Every rule in
   [Testing](#testing) applied to the change.
6. **Use the existing checks.** Run `./scripts/check-rust` for Rust changes;
   it is also the PR entry point. Use its Loom target for shared-state
   interleavings, Miri where pointer/aliasing behavior matters, and fuzz or
   Kani targets when malformed input or bounded exhaustive checks fit.
7. **Run the real thing.** Observe the result through its normal entry point.
   Measure beyond the test fixture when claiming performance; report units,
   workload, repeated-run spread, and the limit the measurement exposes.
   Turn recurring manual checks and lessons into a test, lint, type, or existing
   CI check rather than adding another checklist.

## Error contracts

When adding, changing, or reviewing a fallible interface:

1. **Trace failures from the leaves to the boundary.** For each reachable
   failure, including those propagated by `?`, decide whether to recover
   locally or return it. Keep impossible cases out of the contract. For
   example, treat an absent file as success when removal is idempotent.
2. **Classify by caller action.** Expose distinctions that affect whether
   callers fix input, retry, stop, or escalate. Use typed errors in Rust APIs
   and stable codes in machine-readable output so callers can decide without
   parsing messages. Document when retries are safe. Group failures callers
   can handle identically, and preserve the underlying cause and operation
   context for human diagnosis. If an upstream cause is unknown, keep it
   unknown rather than guessing.
3. **Review compatibility and verify behavior.** Treat changes to documented
   error meanings or codes, and new variants of exhaustive public error enums,
   as breaking changes. Test each added or changed outcome at the boundary
   that owns the contract, including failures handled as success.

Source: Amit Prasad, [Ambiguous Errors Are the Mind Killer](https://amit.prasad.me/blog/ambiguous-errors).

## Testing

- **Test features, not code.** Ask of each test: would it still pass if the
  implementation were replaced by anything that gives the right answers? Test
  each layer through its own public boundary, so a change low in the stack is
  checked without rebuilding or rewriting the layers above.
- **Make a new case one line.** Put setup and invocation behind a
  `check(input, expected)` helper so each case is data, and an API change
  touches only `check`. Give `check` a hand-written failure message that shows
  input, expected, and actual.
- **Optimize purity; let extent grow.** Purity (no filesystem, clock, threads,
  network, or processes) decides speed and determinism, and each notch purer
  pays off. Extent, how much real code a test reaches, can be as large as the
  feature needs. Swap I/O for in-memory values; let tests run the project's own
  code for real. Keep generated cases in memory calling the kernel directly,
  and run one representative path through real CLI/Parquet I/O at the layer
  that owns that contract. Gate slow tests behind an environment variable read
  at runtime.
- **Generate inputs against a model.** For algorithms, bounds, and ordered
  state transitions, use `proptest` and compare against a simple independent
  model or property. Cover boundary cases deliberately, enumerate small
  domains exhaustively, and commit failing seeds or the minimized case as a
  regression.
- **Observe effects directly.** To show something did or did not happen (a
  skipped committed write, a retry, a cache hit), expose a counter or event
  log and assert on it.
- **Make concurrency replayable.** Give every spawned worker a handle that is
  joined. For shared-state changes, define the sequential reference, run the
  same operations against both under a controlled schedule (Loom where its
  primitives fit, otherwise a seeded scheduler), and save the minimized
  failing schedule as a regression. A sleep or stress run proves nothing.
- **Treat flakes as bugs.** A test that fails intermittently gets fixed or
  made deterministic before more work lands on it.

## What people say about their code

I could only search Hacker News and Lobsters. Reddit, X, and Bluesky's and Mastodon's search all require a login or block automated access, so I didn't search them.

BurntSushi: "extensive tests, helpful comments, and logical structure." People say his xsv and ripgrep code was "wicked easy" to fork and extend, and they recommend comparing your Advent of Code solutions to his.
dtolnay and BurntSushi: the most common advice for "what Rust should I read?" is "basically any code by dtolnay or burntsushi."
matklad: his concrete-abstraction case study from rust-analyzer gets cited often: plain boilerplate beat a clever generic layer there.
Jon: described as "famously fastidious" and "a critical resource to learn Rust."
Mara: her book gets read "cover to cover like a novel," and her example repo is used as a set of test cases for the memory model.
What makes each person's code good
Person Repos I read Signature habits
Eric Zhang bore (814 lines), crepe Forbids unsafe and requires docs on everything. The network protocol is two small enums, wrapped in a thin type with a three-method API. Every error gets a human message via .context(). Comments justify choices with math (why it tries 150 random ports). Tests cover several cases per test function and run over real TCP.
BurntSushi ripgrep, jiff Splits projects into small reusable crates. Every public function in Jiff has a runnable example that includes an edge case; Jiff is about 32% documentation with 889 tests. Comments state numeric guarantees ("OK because −999,999,999 ≤ nanos…"), and a DESIGN.md answers the "why" questions.
dtolnay anyhow, thiserror anyhow::Error is one pointer wide because he wrote its vtable (the table of function pointers behind dyn) by hand. A trick called autoref specialization in anyhow/src/kind.rs is the same family of type-system trick as Eric's marker types. His build script tests the compiler to support many Rust versions, and he has tests that check compiler error messages.
matklad xshell, once_cell Does what his blog says: a single integration-test crate (tests/it/main.rs), and "tidy" tests that check formatting, version numbers and the changelog. One test even fails if the crate gets too slow to compile. The docs start with an explicit list of goals.
Jon left-right The docs open with an honest Trade-offs section. Comments walk through the logic step by step, with a // safety: note before each unsafe block. A small shim lets his concurrency checker (loom) replace the standard threading types. CI runs memory sanitizers, Miri and loom.
withoutboats fehler Small amounts of code. They prototype language ideas as macros: fehler rewrites function bodies to test their "Ok-wrapping" proposal.
Amos rc-zip, facet rc-zip is the sans-io design from his post, done exactly: a core state machine (wants_read, space, fill, process) with separate sync and Tokio front ends, plus fuzzing. facet relies heavily on unsafe and runs under Miri in strict-provenance mode; its lint config forbids leaking memory (Box::leak). Caveat: facet is now developed largely by AI agents, so rc-zip is the better sample of his own style.
Mara Atomics & Locks companion code Builds each primitive as a series of improving versions (s1 → s6). The mutex's state is packed into one atomic integer, with each state documented. Uses the weakest correct memory orderings, and keeps the slow path in its own function.
Niko salsa Incremental computation becomes ordinary functions marked #[salsa::tracked]. The example code doubles as the source for the book. Every unsafe block must carry a comment, and the few exceptions are linked to tracking issues.
Ralf MiniRust The specification is Rust code inside Markdown. Every undefined-behavior case is an explicit check like throw_ub!("double-free"), and every check that's left out is justified by an invariant.
Nethercote dhat-rs Every public item must have a documented example. The crate opens with a blunt status warning. Tests can assert how much memory a piece of code allocates.
Yosh futures-concurrency Turns his blog ideas into code: one waker per child future plus a "readiness" bitmask, so only futures that are ready get polled again. It explicitly blocks polling a future again after it has finished, and every unsafe block has a // SAFETY: comment.
Shared habits
Documentation is part of the API. Lints require docs, and the docs include examples that run as tests, cover edge cases, and explain the why: DESIGN.md, trade-off sections, the math.
Non-obvious invariants are captured in checks, types, tests, or comments. Use `// SAFETY:` where unsafe code is permitted.
Process is checked by machines. Tidy tests, tests of compiler error messages, Miri, loom and sanitizers in CI, and even tests on compile time and memory allocation.
Small, honest designs. Thin wrapper types, protocols as small enums, state machines, and splitting work into small crates. Simple boilerplate beats clever abstraction.
Advanced type tricks only where they pay off, and fully explained when used: dtolnay's autoref specialization, Eric's marker types, facet's type-erased vtables.
