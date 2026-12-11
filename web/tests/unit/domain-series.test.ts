import fc from "fast-check";
import { describe, expect, it } from "vite-plus/test";
import { applyEvent, emptyWorkspace } from "../../src/domain/run.ts";
import type { RunEvent } from "../../src/domain/run-event.ts";
import { alignLines } from "../../src/domain/series.ts";
import { describeStage } from "../../src/domain/stage-summary.ts";
import { stages } from "../../src/domain/stage.ts";
import { artifact, at, count, millis, runId, seq } from "./support/arbitraries.ts";

const line = fc.uniqueArray(fc.integer({ min: 0, max: 500 }), { maxLength: 30 }).chain((xs) => {
  const x = [...xs].sort((a, b) => a - b);
  return fc
    .array(fc.double({ noNaN: true, noDefaultInfinity: true }), {
      minLength: x.length,
      maxLength: x.length,
    })
    .map((y) => ({ x, y }));
});

describe("alignLines", () => {
  it("keeps every observation at its x, adds nulls only, and sorts the axis", () => {
    fc.assert(
      fc.property(fc.array(line, { maxLength: 5 }), (lines) => {
        const { x, ys } = alignLines(lines);
        expect([...x]).toEqual([...new Set(lines.flatMap((l) => l.x))].sort((a, b) => a - b));
        lines.forEach((l, i) => {
          const values = ys[i] ?? [];
          expect(values).toHaveLength(x.length);
          l.x.forEach((at, j) => expect(values[x.indexOf(at)]).toBe(l.y[j]));
          expect(values.filter((v) => v !== null)).toHaveLength(l.x.length);
        });
      }),
    );
  });
});

const id = runId("r-1");
const started: RunEvent = {
  _tag: "RunStarted",
  seq: seq(1),
  runId: id,
  at: at(0),
  name: "synthetic",
  stages,
  config: [],
};
const progress = (n: number, docsIn: number, elapsed: number): RunEvent => ({
  _tag: "StageProgressed",
  seq: seq(n),
  runId: id,
  at: at(n * 1000),
  stage: "dedup",
  docsIn: count(docsIn),
  docsOut: count(docsIn),
  elapsed: millis(elapsed),
});

describe("throughput", () => {
  it("is the change in documents over the change in time between reports", () => {
    const workspace = [started, progress(2, 1000, 1000), progress(3, 4000, 2000)].reduce(
      applyEvent,
      emptyWorkspace,
    );
    expect(workspace.runs[0]?.throughput.map((p) => p.docsPerSecond)).toEqual([1000, 3000]);
  });

  it("adds no point for a report with no elapsed time, and none after the stage finished", () => {
    const finished: RunEvent = {
      _tag: "StageFinished",
      seq: seq(3),
      runId: id,
      at: at(3000),
      stage: "dedup",
      docsIn: count(2000),
      docsOut: count(1500),
      elapsed: millis(2000),
      artifact: artifact("dedup.0"),
    };
    const workspace = [started, progress(2, 1000, 0), finished, progress(4, 9000, 9000)].reduce(
      applyEvent,
      emptyWorkspace,
    );
    // The zero-time report adds nothing; the finish measures 1,000 docs over 2 s.
    expect(workspace.runs[0]?.throughput.map((p) => p.docsPerSecond)).toEqual([500]);
  });

  it("is never negative or infinite", () => {
    fc.assert(
      fc.property(
        fc.array(fc.tuple(fc.nat({ max: 1e9 }), fc.nat({ max: 1e7 })), { maxLength: 30 }),
        (reports) => {
          const events = reports.map(([docs, ms], i) => progress(i + 2, docs, ms));
          const run = [started, ...events].reduce(applyEvent, emptyWorkspace).runs[0];
          for (const point of run?.throughput ?? []) {
            expect(Number.isFinite(point.docsPerSecond)).toBe(true);
            expect(point.docsPerSecond).toBeGreaterThanOrEqual(0);
          }
        },
      ),
    );
  });
});

describe("describeStage", () => {
  it("states removals from the counts", () => {
    const finished: RunEvent = {
      _tag: "StageFinished",
      seq: seq(2),
      runId: id,
      at: at(1),
      stage: "dedup",
      docsIn: count(10_000),
      docsOut: count(7_080),
      elapsed: millis(1),
      artifact: artifact("dedup.0"),
    };
    const run = [started, finished].reduce(applyEvent, emptyWorkspace).runs[0];
    if (run === undefined) throw new Error("run was not started");
    expect(describeStage(run, "dedup")).toBe(
      "On r-1, dedup removed 2.92k of 10.0k documents (29.2%).",
    );
    expect(describeStage(run, "pack")).toBe("On r-1, pack has not started.");
  });
});
