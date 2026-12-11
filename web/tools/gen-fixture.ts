// Write SYNTHETIC event logs for building and testing the UI without a backend:
//   tests/fixtures/synthetic/events.jsonl  three ordinary runs, replayed live
//   tests/fixtures/stress/events.jsonl     worst-case data for break-ui tests
//
// Every number in it comes from the toy model below and a fixed seed. None of
// it is measured from a real pipeline, and nothing in it may be quoted as a
// result. Replace it with a recorded log from `galactus run` once one exists.

import { writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const fixture = (name: string) =>
  fileURLToPath(new URL(`../tests/fixtures/${name}/events.jsonl`, import.meta.url));

/** mulberry32: small, seedable, good enough for test data. */
const random = (seed: number) => () => {
  seed = (seed + 0x6d2b79f5) | 0;
  let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
  t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
};

const stages = ["extract", "dedup", "filters", "decontam", "mix", "tokenize", "pack"] as const;

type Plan = {
  readonly id: string;
  readonly name: string;
  readonly startSecond: number;
  readonly input: number;
  /** Toy share of documents each stage keeps. */
  readonly keep: { readonly [S in (typeof stages)[number]]: number };
  /** Toy documents per second. */
  readonly rate: number;
  readonly failAt: (typeof stages)[number] | undefined;
  /** Recipe settings that differ from `baseRecipe`. Settings, not measurements. */
  readonly recipe: Readonly<Partial<Recipe>>;
};

/**
 * A toy recipe, flattened into dotted keys as the contract sends it. The keys
 * mirror the README's recipe sketch; the values are illustrative settings.
 */
const baseRecipe = {
  "dedup.bands": 14,
  "dedup.method": "minhash",
  "dedup.rows": 8,
  "dedup.shingle": 5,
  "dedup.threshold": 0.8,
  "decontam.ngram": 13,
  "extract.source": "synthetic-crawl",
  "filters.lang": "en",
  "filters.min_words": 50,
  "filters.quality_min": 0.5,
  "mix.web_weight": 1,
  "pack.seq_len": 8192,
  seed: 42,
  "tokenizer.vocab_size": 65536,
} as const;
type Recipe = { -readonly [K in keyof typeof baseRecipe]: string | number | boolean };

const recipeOf = (plan: Plan) =>
  Object.entries({ ...baseRecipe, ...plan.recipe })
    .map(([key, value]) => ({ key, value }))
    .sort((a, b) => (a.key < b.key ? -1 : 1));

const plans: ReadonlyArray<Plan> = [
  {
    id: "r-001",
    name: "synthetic-baseline",
    startSecond: 0,
    input: 240_000,
    keep: {
      extract: 0.97,
      dedup: 0.71,
      filters: 0.75,
      decontam: 0.996,
      mix: 1,
      tokenize: 1,
      pack: 1,
    },
    rate: 24_000,
    failAt: undefined,
    recipe: {},
  },
  {
    id: "r-002",
    name: "synthetic-strict-filters",
    startSecond: 20,
    input: 240_000,
    keep: {
      extract: 0.97,
      dedup: 0.71,
      filters: 0.52,
      decontam: 0.996,
      mix: 1,
      tokenize: 1,
      pack: 1,
    },
    rate: 21_000,
    failAt: "filters",
    recipe: { "filters.min_words": 100, "filters.quality_min": 0.7 },
  },
  {
    id: "r-003",
    name: "synthetic-live-run-with-a-deliberately-long-name-to-test-truncation-in-the-rail",
    startSecond: 40,
    input: 400_000,
    keep: {
      extract: 0.96,
      dedup: 0.68,
      filters: 0.77,
      decontam: 0.995,
      mix: 1,
      tokenize: 1,
      pack: 1,
    },
    rate: 26_000,
    failAt: undefined,
    recipe: { "dedup.threshold": 0.7, "tokenizer.vocab_size": 32768, seed: 43 },
  },
];

type Stage = (typeof stages)[number];
/** Event bodies without seq, at and run_id; tests/unit/fixture.test.ts checks them against the contract. */
type Body =
  | {
      readonly type: "run_started";
      readonly name: string;
      readonly stages: ReadonlyArray<Stage>;
      readonly config: ReadonlyArray<{
        readonly key: string;
        readonly value: string | number | boolean;
      }>;
    }
  | { readonly type: "system_sample"; readonly cpu_percent: number; readonly rss_bytes: number }
  | {
      readonly type: "stage_progress";
      readonly stage: Stage;
      readonly docs_in: number;
      readonly docs_out: number;
      readonly elapsed_ms: number;
    }
  | {
      readonly type: "stage_finished";
      readonly stage: Stage;
      readonly docs_in: number;
      readonly docs_out: number;
      readonly elapsed_ms: number;
      readonly artifact_id: string;
    }
  | { readonly type: "run_finished" }
  | { readonly type: "run_failed"; readonly message: string };

type Line = {
  readonly second: number;
  readonly order: number;
  readonly runId: string;
  readonly body: Body;
};

const base = Date.UTC(2026, 11, 1, 9, 0, 0);
const horizon = 75; // seconds of log; r-003 is still running at the end.
const lines: Array<Line> = [];

for (const [planIndex, plan] of plans.entries()) {
  const rnd = random(planIndex + 1);
  let second = plan.startSecond;
  const push = (body: Body) => lines.push({ second, order: lines.length, runId: plan.id, body });
  push({ type: "run_started", name: plan.name, stages, config: recipeOf(plan) });
  let docsIn = plan.input;
  stageLoop: for (const stage of stages) {
    const docsOut = Math.round(docsIn * plan.keep[stage]);
    const seconds = Math.max(1, Math.ceil(docsIn / (plan.rate * (0.8 + 0.4 * rnd()))));
    for (let s = 1; s <= seconds; s++) {
      second += 1;
      if (second > horizon) break stageLoop;
      push({
        type: "system_sample",
        cpu_percent: Math.round((600 + 300 * rnd()) * 10) / 10,
        rss_bytes: Math.round((2.5e9 + 2e9 * rnd()) / 1e6) * 1e6,
      });
      const share = s / seconds;
      if (stage === plan.failAt && share > 0.5) {
        push({
          type: "run_failed",
          message: `synthetic failure in ${stage}: worker exited with code 137`,
        });
        break stageLoop;
      }
      const elapsed = s * 1000;
      if (s < seconds) {
        push({
          type: "stage_progress",
          stage,
          docs_in: Math.round(docsIn * share),
          docs_out: Math.round(docsOut * share),
          elapsed_ms: elapsed,
        });
      } else {
        const hash = Math.floor(rnd() * 0xffff)
          .toString(16)
          .padStart(4, "0");
        push({
          type: "stage_finished",
          stage,
          docs_in: docsIn,
          docs_out: docsOut,
          elapsed_ms: elapsed,
          artifact_id: `${stage}.${hash}`,
        });
      }
    }
    docsIn = docsOut;
    if (stage === stages.at(-1)) {
      second += 1;
      if (second <= horizon) push({ type: "run_finished" });
    }
  }
}

const write = (name: string, all: Array<Line>) => {
  all.sort((a, b) => a.second - b.second || a.order - b.order);
  const out = all.map((line, i) =>
    JSON.stringify({ seq: i + 1, at: base + line.second * 1000, ...line.body, run_id: line.runId }),
  );
  writeFileSync(fixture(name), `${out.join("\n")}\n`);
  console.log(`wrote ${out.length} synthetic events to ${fixture(name)}`);
};

write("synthetic", lines);

// Worst cases from the frontend doc: very long and unusual names, empty runs,
// ten-billion-document counts, stages that remove everything, many runs.
const stress: Array<Line> = [];
const add = (second: number, runId: string, body: Body) =>
  stress.push({ second, order: stress.length, runId, body });
const allStages = [...stages];
add(0, "r-long", {
  type: "run_started",
  name: "x".repeat(200),
  stages: allStages,
  config: [
    { key: `filters.${"very_long_setting_name_".repeat(6)}`, value: "y".repeat(300) },
    { key: "filters.tiny", value: 1e-12 },
  ],
});
add(0, "r-empty", {
  type: "run_started",
  name: "started-and-never-reported",
  stages: allStages,
  config: [],
});
add(0, "r-text", {
  type: "run_started",
  name: "<script>alert(1)</script> 数据管道 ✓ \u202Eright-to-left override",
  stages: allStages,
  config: [{ key: "<b>key</b>", value: "<img src=x onerror=alert(1)>" }],
});
add(0, "r-huge", {
  type: "run_started",
  name: "ten-billion-documents",
  stages: allStages,
  config: [],
});
add(0, "r-zero", {
  type: "run_started",
  name: "filters-remove-everything",
  stages: allStages,
  config: [],
});
add(0, "r-short", {
  type: "run_started",
  name: "two-stage-recipe",
  stages: ["extract", "pack"],
  config: [{ key: "seed", value: true }],
});
add(1, "r-text", {
  type: "run_failed",
  message: "<b>not bold</b> and a very long failure message ".repeat(8),
});
let huge = 10_000_000_000;
for (const [i, stage] of allStages.entries()) {
  const out = Math.round(huge * 0.83);
  add(2 + i, "r-huge", {
    type: "stage_finished",
    stage,
    docs_in: huge,
    docs_out: out,
    elapsed_ms: 36_000_000,
    artifact_id: `${stage}.${"f".repeat(40)}`,
  });
  huge = out;
}
for (const [i, stage] of allStages.entries()) {
  const docsIn = i <= 2 ? 1000 * (3 - i) : 0;
  const docsOut = stage === "filters" || i > 2 ? 0 : docsIn - 1000;
  add(2 + i, "r-zero", {
    type: "stage_finished",
    stage,
    docs_in: stage === "filters" ? 1000 : docsIn,
    docs_out: docsOut,
    elapsed_ms: 0,
    artifact_id: `${stage}.0000`,
  });
}
add(2, "r-short", {
  type: "stage_finished",
  stage: "extract",
  docs_in: 1,
  docs_out: 1,
  elapsed_ms: 1,
  artifact_id: "extract.1",
});
add(3, "r-short", {
  type: "stage_finished",
  stage: "pack",
  docs_in: 1,
  docs_out: 1,
  elapsed_ms: 1,
  artifact_id: "pack.1",
});
add(4, "r-short", { type: "run_finished" });
for (let i = 0; i < 60; i++) {
  const id = `r-many-${String(i).padStart(2, "0")}`;
  add(5, id, {
    type: "run_started",
    name: `filler run ${i}`,
    stages: allStages,
    config: [{ key: "seed", value: i }],
  });
  add(6, id, { type: "system_sample", cpu_percent: i, rss_bytes: i * 1_000_000 });
}
write("stress", stress);

// ---------------------------------------------------------------------------
// Lineage: packed sequences as GET /api/lineage/shards/{shard}/sequences/{i}
// returns them (schemas/lineage.schema.json). The prose below was written for
// this fixture; documents, URLs, scores and token counts are all made up.

const lineageFixture = (name: string) =>
  fileURLToPath(new URL(`../tests/fixtures/${name}/lineage.json`, import.meta.url));

/** One sequence per line: compact, yet a diff still shows which sequence changed. */
const writeSequences = (name: string, all: ReadonlyArray<WireSequence>) => {
  writeFileSync(lineageFixture(name), `[\n${all.map((s) => JSON.stringify(s)).join(",\n")}\n]\n`);
  console.log(`wrote ${all.length} synthetic sequences to ${lineageFixture(name)}`);
};

const sentences = [
  "A columnar layout stores each field contiguously, so a filter over one field reads only that field.",
  "Rows are reconstructed lazily, which is why projections that touch few columns stay cheap.",
  "MinHash turns a document into a short signature whose collisions estimate set similarity.",
  "Locality-sensitive hashing groups signatures into bands so similar documents meet in a bucket.",
  "A quality filter is a threshold on a score, and every threshold is a decision about what to keep.",
  "Decontamination looks for long n-grams shared with evaluation sets and removes the overlap.",
  "Packing concatenates documents into fixed-length sequences and pads whatever is left over.",
  "Tokenizers trade vocabulary size against sequence length; neither choice is free.",
  "Deduplication removes mirrors, boilerplate and templated pages long before training sees them.",
  "A lineage record answers the question every curator eventually asks: where did this text come from?",
  "Small ablations are cheap, but their conclusions only transfer when the comparison is controlled.",
  "Every stage writes an artifact addressed by its content, so unchanged inputs are never recomputed.",
] as const;

/** Rough token count for synthetic text: about four characters per token. */
const tokenEstimate = (text: string) => Math.max(1, Math.ceil(text.length / 4));

type WireSegment = {
  readonly doc_id: string;
  readonly start: number;
  readonly end: number;
  readonly source: { readonly path: string; readonly offset: number; readonly url: string };
  readonly dedup: { readonly cluster_id: string; readonly cluster_size: number };
  readonly filters: ReadonlyArray<{
    readonly name: string;
    readonly value: number;
    readonly threshold: number;
    readonly passed: boolean;
  }>;
  readonly decontam: { readonly ngram: number; readonly overlaps: number };
  readonly mix: { readonly bucket: string; readonly weight: number };
  readonly text: string;
  readonly runs: ReadonlyArray<string>;
};

type WireSequence = {
  readonly run_id: string;
  readonly shard: number;
  readonly index: number;
  readonly sequence_count: number;
  readonly length: number;
  readonly segments: ReadonlyArray<WireSegment>;
};

const hex = (rnd: () => number, digits: number) =>
  Math.floor(rnd() * 16 ** digits)
    .toString(16)
    .padStart(digits, "0");

const syntheticSegment = (rnd: () => number, start: number, text: string): WireSegment => ({
  doc_id: `d-${hex(rnd, 4)}`,
  start,
  end: start + tokenEstimate(text),
  source: {
    path: `synthetic-crawl/segment-${String(Math.floor(rnd() * 1000)).padStart(5, "0")}.jsonl`,
    offset: Math.floor(rnd() * 50_000_000),
    url: `https://example.org/synthetic/${hex(rnd, 6)}`,
  },
  dedup: { cluster_id: `c-${hex(rnd, 5)}`, cluster_size: 1 + Math.floor(rnd() * rnd() * 40) },
  filters: [
    { name: "lang_en", value: round(0.9 + 0.1 * rnd()), threshold: 0.65, passed: true },
    { name: "words", value: 50 + Math.floor(rnd() * 2000), threshold: 50, passed: true },
    { name: "quality", value: round(0.5 + 0.5 * rnd()), threshold: 0.5, passed: true },
  ],
  decontam: { ngram: 13, overlaps: 0 },
  mix: { bucket: rnd() < 0.7 ? "web/high" : "web/medium", weight: 1 },
  text,
  runs: rnd() < 0.5 ? ["r-001"] : ["r-001", "r-003"],
});

function round(value: number) {
  return Math.round(value * 100) / 100;
}

const sequenceLength = 2048;
const lineageRnd = random(99);
const syntheticSequences: Array<WireSequence> = [];
const shardSize = 6;
for (let index = 0; index < shardSize; index++) {
  const segments: Array<WireSegment> = [];
  let cursor = 0;
  // Fill until the next document would not fit; the rest is padding.
  for (;;) {
    const count = 3 + Math.floor(lineageRnd() * 10);
    const text = Array.from(
      { length: count },
      () => sentences[Math.floor(lineageRnd() * sentences.length)] ?? "",
    ).join(" ");
    if (cursor + tokenEstimate(text) > sequenceLength) break;
    const segment = syntheticSegment(lineageRnd, cursor, text);
    segments.push(segment);
    cursor = segment.end;
  }
  syntheticSequences.push({
    run_id: "r-001",
    shard: 0,
    index,
    sequence_count: shardSize,
    length: sequenceLength,
    segments,
  });
}
writeSequences("synthetic", syntheticSequences);

// Worst cases: a sequence that is all padding, 200 one-token documents, and
// one document that fills the sequence with a single 6,000-character line.
const stressRnd = random(7);
const tiny = Array.from({ length: 200 }, (_, i) => ({
  ...syntheticSegment(stressRnd, i, "x"),
  doc_id: `d-tiny-${i}`,
}));
const giantText = "w".repeat(6000);
const stressSequences: ReadonlyArray<WireSequence> = [
  { run_id: "r-long", shard: 0, index: 0, sequence_count: 3, length: 8192, segments: [] },
  { run_id: "r-long", shard: 0, index: 1, sequence_count: 3, length: 8192, segments: tiny },
  {
    run_id: "r-long",
    shard: 0,
    index: 2,
    sequence_count: 3,
    length: tokenEstimate(giantText),
    segments: [
      {
        ...syntheticSegment(stressRnd, 0, giantText),
        source: { path: `${"deep/".repeat(40)}file.jsonl`, offset: 0, url: "" },
      },
    ],
  },
];
writeSequences("stress", stressSequences);
