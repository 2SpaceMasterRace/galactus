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
};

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
  },
];

type Stage = (typeof stages)[number];
/** Event bodies without seq, at and run_id; tests/unit/fixture.test.ts checks them against the contract. */
type Body =
  | { readonly type: "run_started"; readonly name: string; readonly stages: ReadonlyArray<Stage> }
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
  push({ type: "run_started", name: plan.name, stages });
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
add(0, "r-long", { type: "run_started", name: "x".repeat(200), stages: allStages });
add(0, "r-empty", { type: "run_started", name: "started-and-never-reported", stages: allStages });
add(0, "r-text", {
  type: "run_started",
  name: "<script>alert(1)</script> 数据管道 ✓ \u202Eright-to-left override",
  stages: allStages,
});
add(0, "r-huge", { type: "run_started", name: "ten-billion-documents", stages: allStages });
add(0, "r-zero", { type: "run_started", name: "filters-remove-everything", stages: allStages });
add(0, "r-short", { type: "run_started", name: "two-stage-recipe", stages: ["extract", "pack"] });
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
  add(5, id, { type: "run_started", name: `filler run ${i}`, stages: allStages });
  add(6, id, { type: "system_sample", cpu_percent: i, rss_bytes: i * 1_000_000 });
}
write("stress", stress);
