import fc from "fast-check";
import { describe, expect, it } from "vite-plus/test";
import { formatCount, formatDuration, formatShare } from "../../src/domain/format.ts";
import { funnelOf } from "../../src/domain/funnel.ts";
import { formatRoute, pages, parseRoute } from "../../src/domain/route.ts";
import type { Route } from "../../src/domain/route.ts";
import { applyEvent, emptyWorkspace } from "../../src/domain/run.ts";
import type { Workspace } from "../../src/domain/run.ts";
import type { RunEvent } from "../../src/domain/run-event.ts";
import { classifyArrival } from "../../src/domain/sequence.ts";
import { stages } from "../../src/domain/stage.ts";
import {
  artifact,
  at,
  count,
  eventLog,
  millis,
  pipelineCounts,
  runId,
  seq,
} from "./support/arbitraries.ts";

const fold = (events: ReadonlyArray<RunEvent>): Workspace => {
  let workspace = emptyWorkspace;
  for (const event of events) {
    if (classifyArrival(workspace.lastSeq, event.seq)._tag === "Next") {
      workspace = applyEvent(workspace, event);
    }
  }
  return workspace;
};

describe("event delivery", () => {
  it("applies every event exactly once when reconnects replay overlapping ranges", () => {
    fc.assert(
      fc.property(
        eventLog,
        fc.array(fc.tuple(fc.nat(), fc.nat()), { maxLength: 8 }),
        (log, cuts) => {
          // Deliver the log in connections; each reconnect resumes from an
          // earlier point than where the last one stopped, as a server may.
          const delivered: Array<RunEvent> = [];
          let position = 0;
          for (const [advance, rewind] of cuts) {
            const end = Math.min(log.length, position + advance);
            delivered.push(...log.slice(position, end));
            position = Math.max(0, end - (rewind % (end + 1)));
          }
          delivered.push(...log.slice(position));
          expect(fold(delivered)).toEqual(fold(log));
        },
      ),
    );
  });

  it("never skips over a gap", () => {
    fc.assert(
      fc.property(
        fc.integer({ min: 1, max: 1000 }),
        fc.integer({ min: 2, max: 1000 }),
        (last, ahead) => {
          expect(classifyArrival(seq(last), seq(last + ahead))).toEqual({
            _tag: "Gap",
            missing: ahead - 1,
          });
        },
      ),
    );
  });
});

describe("funnel", () => {
  it("never increases left to right once every stage has finished", () => {
    fc.assert(
      fc.property(pipelineCounts, (rows) => {
        let workspace = applyEvent(emptyWorkspace, {
          _tag: "RunStarted",
          seq: seq(1),
          runId: runId("r-1"),
          at: at(0),
          name: "synthetic",
          stages,
        });
        rows.forEach((row, i) => {
          workspace = applyEvent(workspace, {
            _tag: "StageFinished",
            seq: seq(i + 2),
            runId: runId("r-1"),
            at: at(i + 1),
            stage: row.stage,
            docsIn: count(row.docsIn),
            docsOut: count(row.docsOut),
            elapsed: millis(1000),
            artifact: artifact(`${row.stage}.0`),
          });
        });
        const [run] = workspace.runs;
        if (run === undefined) throw new Error("run was not started");
        const funnel = funnelOf(run);
        const input = rows[0]?.docsIn ?? 0;
        funnel.forEach((row, i) => {
          expect(row).toMatchObject({ _tag: "Measured", kept: rows[i]?.docsOut });
          if (input > 0) expect(row).toMatchObject({ share: (rows[i]?.docsOut ?? 0) / input });
        });
        const shares = funnel.map((row) => (row._tag === "Measured" ? row.share : Number.NaN));
        for (const share of shares) expect(share).toBeGreaterThanOrEqual(0);
        for (const share of shares) expect(share).toBeLessThanOrEqual(1);
        for (let i = 1; i < shares.length; i++) {
          expect(shares[i]).toBeLessThanOrEqual(shares[i - 1] ?? 1);
        }
      }),
    );
  });

  it("does not reopen a finished stage when a late progress event arrives", () => {
    const id = runId("r-1");
    const log: ReadonlyArray<RunEvent> = [
      { _tag: "RunStarted", seq: seq(1), runId: id, at: at(0), name: "synthetic", stages },
      {
        _tag: "StageFinished",
        seq: seq(2),
        runId: id,
        at: at(1),
        stage: "extract",
        docsIn: count(10),
        docsOut: count(9),
        elapsed: millis(5),
        artifact: artifact("raw.1"),
      },
      {
        _tag: "StageProgressed",
        seq: seq(3),
        runId: id,
        at: at(2),
        stage: "extract",
        docsIn: count(4),
        docsOut: count(4),
        elapsed: millis(2),
      },
    ];
    expect(fold(log).runs[0]?.stages[0]?._tag).toBe("Done");
  });
});

describe("formatting", () => {
  it("keeps counts short enough for a fixed-width column and within 0.5% of the value", () => {
    fc.assert(
      fc.property(fc.integer({ min: 0, max: 999_000_000_000_000 }), (n) => {
        const text = formatCount(n);
        expect(text.length).toBeLessThanOrEqual(5);
        const suffix = text.at(-1) ?? "";
        const scale = { k: 1e3, M: 1e6, B: 1e9, T: 1e12 }[suffix] ?? 1;
        const parsed = Number.parseFloat(text) * scale;
        expect(Math.abs(parsed - n)).toBeLessThanOrEqual(Math.max(0.5, n * 0.005));
      }),
    );
  });

  it("matches the mockup examples", () => {
    expect(formatCount(9_760_000)).toBe("9.76M");
    expect(formatCount(48_213)).toBe("48.2k");
    expect(formatCount(999_950)).toBe("1.00M");
    expect(formatCount(10_000_000_000)).toBe("10.0B");
    expect(formatShare(0.2917)).toBe("29.2%");
    expect(formatDuration(728_000)).toBe("12m 08s");
  });
});

describe("routes", () => {
  it("round-trip through the URL", () => {
    const route: fc.Arbitrary<Route> = fc
      .record({
        page: fc.constantFrom(...pages),
        runs: fc.uniqueArray(fc.stringMatching(/^r-[0-9a-z]{1,6}$/), { maxLength: 4 }),
        stage: fc.option(fc.constantFrom(...stages), { nil: undefined }),
      })
      .map((r) => ({
        page: r.page,
        runs: r.runs.map(runId),
        stage: r.page === "stages" ? r.stage : undefined,
      }));
    fc.assert(
      fc.property(route, (r) => {
        const url = new URL(formatRoute(r), "http://localhost");
        expect(parseRoute(url.pathname, url.search)).toEqual(r);
      }),
    );
  });

  it("falls back to the overview for unknown paths", () => {
    expect(parseRoute("/nope", "?runs=,,")).toEqual({
      page: "overview",
      runs: [],
      stage: undefined,
    });
  });
});
