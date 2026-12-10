# Python handoff — 0.1.0a2

The Rust teammate owns native connection and CI/CD setup. No remote repository was
modified or pushed. The TypeScript frontend remains teammate-owned.

Start with README.md, then docs/integration.md. The contracts remain proposals in
docs/rfcs/0001-contracts.md and 0002-analytics-integration.md. Do not present them
as approved interfaces until both teammates agree.

- Python entry points: `python/galactus/client.py`, `_core.pyi`, `server/app.py`.
- Frontend handoff: schemas/, fixtures/, real Perspective WebSocket, Mosaic HTTP
  JSON/Arrow, SSE replay, metric samples and optional `serve --web-dir` build hosting.
- Native handoff: ABI_VERSION and five exports in `_core.pyi`; exact parity tests in
  tests/integration/test_native.py. No Rust core or native wheel included.
- CI inputs: uv.lock, pyproject.toml checks, scripts/export_schemas.py --check,
  scripts/check_negative_types.py, tests/, docs build. CI configuration belongs to
  the teammate; no tokens, workflow files or deployment settings were invented.
- Verification: evidence/validation-summary.json, tests.txt, redis-integration.txt,
  server-smoke.txt, scale.json. Keep the explicit integration skips visible.

Still separate from this update: native parity/Arrow ownership/GIL release testing,
actual frontend end-to-end checks, full-stack free-threaded compatibility, isolated
competitor benchmarks, remote/S3 inputs, and the remaining documentation/release
requirements listed in docs/implementation-report.md. No production readiness or
speedup over competitors is claimed.

Competitor update: DataTrove, Dolma, Data-Juicer and NeMo Curator now pass the
restricted filtering validation. Results and exact environment snapshots are in
benchmarks/results/validation. Full-pipeline/native/Docker comparisons remain separate.
