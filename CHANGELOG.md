# Changelog

## [0.1.2](https://github.com/2SpaceMasterRace/galactus/compare/v0.1.1...v0.1.2) (2026-12-11)


### Features

* **kernels:** best-fit, BFD, FFD and chunk sequence packers ([5f0c42c](https://github.com/2SpaceMasterRace/galactus/commit/5f0c42c2249030ccb98dcb833087e68c9ea8b9b9))
* **lineage:** trace packed sequences to their source documents ([cc0dff6](https://github.com/2SpaceMasterRace/galactus/commit/cc0dff6be7c0c5656f92ec8cd216e07b011edfd6))
* **pack:** pack tokenized runs into shuffled fixed-length sequences ([9c7dfff](https://github.com/2SpaceMasterRace/galactus/commit/9c7dfff430753732ea5de36d7c84e45cf3402d2e))
* **tokenize:** R6 byte-level BPE training and encoding ([7159122](https://github.com/2SpaceMasterRace/galactus/commit/7159122ce81f5f8e2df03bf541454efd43afa124))
* **tokenize:** train a byte-level BPE tokenizer and encode every document ([5e454e2](https://github.com/2SpaceMasterRace/galactus/commit/5e454e226384cc2e5c52928681f5b186ba4756a7))


### Bug Fixes

* **ci:** build snap with sudo in destructive mode ([7b1b18f](https://github.com/2SpaceMasterRace/galactus/commit/7b1b18f2e0a5d0722d2c1f5dfbf489d396eed04d))
* **ci:** build snap with sudo in destructive mode ([5b92fbd](https://github.com/2SpaceMasterRace/galactus/commit/5b92fbd4402c65ec55d5cead9f52c7164ecab6c2))
* **cli:** detect Homebrew and Scoop installs in galactus update ([14b752a](https://github.com/2SpaceMasterRace/galactus/commit/14b752aac3942820c4c275cdd27a71e5eec69880))
* **cli:** detect Homebrew and Scoop installs in galactus update ([cfe60d1](https://github.com/2SpaceMasterRace/galactus/commit/cfe60d151cd525c8e8489ba289680d23cc9b06b0))

## [0.1.1](https://github.com/2SpaceMasterRace/galactus/compare/v0.1.0...v0.1.1) (2026-12-11)


### Features

* **cli:** add galactus update for release binaries ([4511ea7](https://github.com/2SpaceMasterRace/galactus/commit/4511ea74462e8d79c31cee47b9aa95bdf3894f07))
* **decontaminate:** drop documents containing MMLU, GSM8K or HellaSwag text ([ba9d518](https://github.com/2SpaceMasterRace/galactus/commit/ba9d51841dc3ac97998653b847df1a5ff5132fc3))
* **kernels:** word n-gram index for benchmark decontamination ([721833f](https://github.com/2SpaceMasterRace/galactus/commit/721833f2312c6b839e700150581a727e38c7251d))
* **packaging:** snap build, Homebrew/Scoop tap updates, and install docs ([cefa311](https://github.com/2SpaceMasterRace/galactus/commit/cefa311ffe34c9366209f9d9f2314872edf10c43))


### Bug Fixes

* **python:** derive __version__ from installed package metadata ([b72ccd7](https://github.com/2SpaceMasterRace/galactus/commit/b72ccd7667247d5fccd99ba57b8fe1fbaec8e802))
* **python:** derive __version__ from installed package metadata ([e8bc591](https://github.com/2SpaceMasterRace/galactus/commit/e8bc591f90835a89ea076c2b1003f9abc66afdf0))
* **python:** narrow version fallback exceptions per lint ([191908a](https://github.com/2SpaceMasterRace/galactus/commit/191908a1216ab558b9286c41c5f7ecebfab79857))
* **python:** resolve __version__ from metadata or pyproject; note release secrets in plans ([a68dd9d](https://github.com/2SpaceMasterRace/galactus/commit/a68dd9d2ff86ed1e93d77b9c3d4e1cf7163b9adb))
* **python:** version from metadata/pyproject; release secrets in plans.md ([7a87662](https://github.com/2SpaceMasterRace/galactus/commit/7a8766208daf4c5a3d79cd0ff486030755f340ce))
* **release:** bump openapi info.version with releases ([d840a0c](https://github.com/2SpaceMasterRace/galactus/commit/d840a0c892f35934d78f8bb7891fc8f2c94541c0))
* **release:** keep openapi info.version in sync on releases ([08eddf1](https://github.com/2SpaceMasterRace/galactus/commit/08eddf13ce0a068997bd8982b6c31106852a3cf3))

## 0.1.0 (2026-12-11)


### Features

* **cache:** content-addressed result cache for every galactus stage ([fe5eb5e](https://github.com/2SpaceMasterRace/galactus/commit/fe5eb5e6a9f24c6ccc436c30837b5c4b064f5aee))
* **cli:** rename Bloom flags to --field and --count-false-positives ([b76b263](https://github.com/2SpaceMasterRace/galactus/commit/b76b26347e1a9db7382a09fc7a00053dd59f5568))
* **dedup:** add URL and Llama 3 line dedup; Bloom keys documents only ([6c6459e](https://github.com/2SpaceMasterRace/galactus/commit/6c6459e840f1a5e003b1ec41609d0401e3762bb3))
* **dedup:** MinHash near-duplicate dedup with exact Jaccard ([bd36f7c](https://github.com/2SpaceMasterRace/galactus/commit/bd36f7cc8547208df87e05ac90eb902c0fb61227))
* **filter:** add versioned R4 quality rules and crawl validation ([a6ca9f9](https://github.com/2SpaceMasterRace/galactus/commit/a6ca9f9b134fa9f3fb5545cf8f96313c981b1477))
* **ingest:** read Common Crawl WET and WARC files ([19d0807](https://github.com/2SpaceMasterRace/galactus/commit/19d080733b74c7af04f52cab7c8cb9ce089d733d))
* **kernels:** MinHash signatures, LSH band keys, Jaccard and union-find ([110f593](https://github.com/2SpaceMasterRace/galactus/commit/110f593feb815592a89604c54606d93b2925b889))
* **minhash:** default threshold 0.9 until extraction runs first ([c4ff073](https://github.com/2SpaceMasterRace/galactus/commit/c4ff0738af2b0869515da180b79015d94c202d77))
* **rust:** Bloom filter dedup by document, URL or paragraph ([048bd01](https://github.com/2SpaceMasterRace/galactus/commit/048bd01e3515f7f63d3f809c5e3ddf14458aa7fa))
* **rust:** exact dedup with xxh3-128 and byte-checked representatives ([d362c5e](https://github.com/2SpaceMasterRace/galactus/commit/d362c5e57d20ebb4fc187507fae4901f1b80a654))
* **rust:** ingest FineWeb shards with the Galactus CLI ([c10c2ed](https://github.com/2SpaceMasterRace/galactus/commit/c10c2ed07c9426da2ca60ce91b146501e08b53da))
* **web:** Galactus web UI foundation (Overview, Compare, Lineage, layouts, Kobalte UI) ([#8](https://github.com/2SpaceMasterRace/galactus/issues/8)) ([49c3ee9](https://github.com/2SpaceMasterRace/galactus/commit/49c3ee9c3200e286b107be16dd10fe29c9cb008a))


### Bug Fixes

* **ci:** justify API-token publishing until trusted publishing is configured ([be34b69](https://github.com/2SpaceMasterRace/galactus/commit/be34b6980f3b9347bebafa345b182a5a68ed3506))
* **ci:** move zizmor suppression to the flagged run line ([34a995a](https://github.com/2SpaceMasterRace/galactus/commit/34a995a0a6f3d17716bf738d5077d627a6d6e7f4))
* **ci:** pass release tag via env to satisfy zizmor template-injection ([a055574](https://github.com/2SpaceMasterRace/galactus/commit/a0555748bbc17b45763a0209cd671b09a340159e))
* **ci:** place zizmor suppression on the run line ([899c43b](https://github.com/2SpaceMasterRace/galactus/commit/899c43b3774f8ef9d6c19f54cc274aedeca3718e))
* **filter:** verify isolated rules and harden R4 error reporting ([bad82e9](https://github.com/2SpaceMasterRace/galactus/commit/bad82e9aa8d7aee47b3f6af055926825a4b648eb))
* **minhash:** fail on a spilled run shorter than the rows written ([36cb66f](https://github.com/2SpaceMasterRace/galactus/commit/36cb66fb6517107188b944c7bc207d5782dc6b42))

## 0.1.0 — repository integration

- Align the Python package with the shared Cargo release and CI checks.

## 0.1.0a2

- Connect real Perspective binary WebSockets to artifact-scoped DuckDB virtual tables.
- Add restricted Mosaic JSON/Arrow queries, measured CPU/RSS samples and schemas.
- Serve a supplied frontend build with SPA routing; otherwise redirect `/` to `/docs`.
- Add native ABI readiness checks, real Redis and live WebSocket verification, and a scale harness.
- Preserve artifact IDs and existing store compatibility. Rust and TypeScript remain teammate-owned.

## 0.1.0a1

- Add a Python 3.15 reference backend, future-based SDK and deterministic pipeline.
- Persist checksummed artifacts, decisions, token segments, runs and replayable events.
- Add a proposed v0 API, CLI, schemas, tests and reproducible demonstration.
- Rust ABI and frontend contract remain drafts pending owner review.
