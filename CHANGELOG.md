# Changelog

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
