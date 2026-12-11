It would be a managed pretraining experimentation platform where the dataset—not merely the model—is a first-class, versioned object.

  source = galactus.source("common-crawl", snapshot="2026-01")

  dataset = (
      source.extract()
            .normalize()
            .deduplicate(method="minhash")
            .filter(["gopher", "language", "quality-model"])
            .decontaminate(evaluations)
            .mix(wikipedia=0.15, code=0.10)
            .tokenize(vocab_size=32_000)
            .pack(sequence_length=2_048)
  )

  run = galactus.pretrain(
      model="decoder-150m",
      dataset=dataset,
      token_budget="1B",
  )

  run.compare(baseline="minimally-processed")

  It would inherit:

  - From Tinker: a simple researcher-facing API while the platform manages compute allocation, failures, checkpoints and distributed execution.
  - From NeMo Curator: scalable extraction, classification, filtering, deduplication and CPU/GPU execution.
  - From Dolma: composable curation operators, dataset mixing, statistics, CLI workflows and open reproducibility.
  - Its own contribution: connecting a particular dataset recipe to controlled from-scratch training and evaluation.

  Underneath, it would contain:

  Research API / CLI
          |
  Experiment control plane
          |
  Data DAG -------- Training DAG -------- Evaluation DAG
          |              |                     |
  Artifact store    Model checkpoints      Comparison reports
          \____________ Provenance graph ____________/

  The most important capabilities would be:

  - immutable, addressable dataset versions;
  - token-level lineage back to source documents;
  - cached and resumable processing stages;
  - local, cloud or cluster execution without changing the recipe;
  - data and model experiment matrices;
  - matched-compute comparisons between dataset variants;
  - automatic runtime, throughput, storage, GPU and monetary-cost reports;
  - extensible Python operators for new research ideas;
  - shareable experiment recipes that another researcher can reproduce.

  The user experience might collapse into four commands:

  galactus build dataset.yaml
  galactus train experiment.yaml
  galactus evaluate RUN_ID
  galactus compare RUN_ID_A RUN_ID_B

Useful features to borrow:

  - Composable pipeline stages: readers, extractors, taggers, filters, deduplicators, mixers,
    tokenizers and writers.

  - Tag before filtering: preserve quality signals so researchers can test new thresholds
    without reprocessing raw data.

  - Pluggable execution backends: run the same pipeline locally or through Ray/Slurm.
  - Exact and MinHash/LSH deduplication: with optional CPU/GPU implementations.
  - Dataset mixing: reproducibly combine sources using explicit weights.
  - Resumable execution: cache completed shards and retry only failed tasks.
  - Stage statistics: track retention, rejection reasons, throughput and resource consumption.
  - Extensible filters/classifiers: allow custom Python operators alongside built-in rules.
  - Configuration-driven CLI: reproducible tag, dedupe, filter, mix, tokenize and pack
    operations.

  Galactus would then add its distinguishing layer: train controlled models from scratch and
  compare how those pipeline choices affect model quality and cost.

# visualizations 
### 1. Interactive HTML report

`galactus report RUN_ID` should generate a self-contained HTML report containing the corpus funnel, source mixture, duplicate clusters, filter distributions, tokenizer efficiency, packing utilization, training curves, evaluation results, lineage, stage timing, resource utilization, and cost. The report must remain viewable without a running Galactus service.

### 3. Optional WebGL views

WebGL should be reserved for visualizations that exceed ordinary charting needs, such as exploring large document-embedding projections, duplicate graphs, or millions of corpus points. Standard plots should use simpler browser graphics so the report stays portable and accessible. WebGL is an extension, not a requirement for the course deliverable.

### 3. Optional WASM report runtime

A later WASM extension could load manifests and summarized artifacts directly in the browser, recompute filters and aggregations locally, and support private interactive inspection without uploading corpus data to a server. The first report version should precompute its summaries in Python; WASM is justified only if client-side analysis materially improves the research workflow.

Implementation order:

1. Terminal tables, funnels, sparklines, and timing charts.
2. Self-contained HTML report with ordinary interactive plots.
3. WebGL for genuinely large embedding or graph views.
4. WASM for local, browser-side artifact analysis.

# Coming soon

### CJK word splitting

Shingling (R3) and word-based filters (R4's Gopher rules) split words on
spaces. Chinese and Japanese have none: after normalization each clause is
one "word", so a shingle is five clauses, near-copies share too few shingles,
and short pages get none and are never deduplicated. In the 20-file Common
Crawl demo that is 10.8% of documents (5.4% Chinese, 5.4% Japanese; Korean
uses spaces). Fix: treat each Han, Hiragana and Katakana character as its own
token, once, in the kernels.

# Release automation: optional secrets

- Optional TAP_TOKEN: fine-grained PAT with Contents read/write on
  homebrew-galactus + scoop-bucket only → `gh secret set TAP_TOKEN`. Enables
  automatic tap/bucket bumps per release; without it, updates are manual.
- Optional Snap Store: reserve the galactus name at snapcraft.io, run
  `snapcraft login` locally, export credentials →
  `gh secret set SNAPCRAFT_STORE_CREDENTIALS`. The workflow publishes
  automatically once set; until then users side-load the .snap asset.
- Optional RELEASE_PLEASE_TOKEN: a PAT with Contents + Pull requests write.
  This fixes the GitHub limitation we hit twice today (token-created
  releases/PRs don't trigger workflows) — with it, releases publish fully
  hands-free.
