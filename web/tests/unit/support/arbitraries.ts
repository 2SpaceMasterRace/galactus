import fc from "fast-check";
import {
  isArtifactId,
  isBytes,
  isClusterId,
  isCount,
  isDocId,
  isInstant,
  isMillis,
  isRunId,
  isSeq,
  isSequenceIndex,
  isShardId,
  isTokens,
} from "../../../src/domain/ids.ts";
import type { RunEvent } from "../../../src/domain/run-event.ts";
import { stages } from "../../../src/domain/stage.ts";
import type { Stage } from "../../../src/domain/stage.ts";

/** Build a branded value through its guard, so tests never assert types. */
const make = <T>(guard: (u: unknown) => u is T, value: unknown): T => {
  if (!guard(value)) throw new Error(`invalid test value: ${String(value)}`);
  return value;
};

export const seq = (n: number) => make(isSeq, n);
export const runId = (s: string) => make(isRunId, s);
export const at = (ms: number) => make(isInstant, ms);
export const count = (n: number) => make(isCount, n);
export const millis = (n: number) => make(isMillis, n);
export const artifact = (s: string) => make(isArtifactId, s);
export const bytes = (n: number) => make(isBytes, n);
export const shardId = (n: number) => make(isShardId, n);
export const sequenceIndex = (n: number) => make(isSequenceIndex, n);
export const tokens = (n: number) => make(isTokens, n);
export const docId = (s: string) => make(isDocId, s);
export const clusterId = (s: string) => make(isClusterId, s);

/** Documents entering and leaving each stage of one valid pipeline: out <= in, in = previous out. */
export const pipelineCounts = fc
  .tuple(
    fc.integer({ min: 0, max: 10_000_000_000 }),
    fc.array(fc.double({ min: 0, max: 1, noNaN: true }), {
      minLength: stages.length,
      maxLength: stages.length,
    }),
  )
  .map(([input, keep]) => {
    let docsIn = input;
    return stages.map((stage, i) => {
      const docsOut = Math.floor(docsIn * (keep[i] ?? 1));
      const row = { stage, docsIn, docsOut };
      docsIn = docsOut;
      return row;
    });
  });

/** A well-formed event log for up to three runs, with seq 1..n and nondecreasing time. */
export const eventLog: fc.Arbitrary<ReadonlyArray<RunEvent>> = fc
  .array(
    fc.record({
      run: fc.constantFrom("r-001", "r-002", "r-003"),
      kind: fc.constantFrom("progress", "finish", "system", "done", "failed"),
      stage: fc.constantFrom<Stage>(...stages),
      docsIn: fc.nat({ max: 1_000_000 }),
      keep: fc.double({ min: 0, max: 1, noNaN: true }),
      cpu: fc.double({ min: 0, max: 800, noNaN: true }),
    }),
    { maxLength: 60 },
  )
  .map((steps) => {
    const events: Array<RunEvent> = [];
    const started = new Set<string>();
    let n = 0;
    const next = () => {
      n += 1;
      return { seq: seq(n), at: at(1_700_000_000_000 + n * 1000) };
    };
    for (const step of steps) {
      const id = runId(step.run);
      if (!started.has(step.run)) {
        started.add(step.run);
        events.push({
          _tag: "RunStarted",
          ...next(),
          runId: id,
          name: `synthetic ${step.run}`,
          stages,
          config: [],
        });
      }
      const counts = {
        docsIn: count(step.docsIn),
        docsOut: count(Math.floor(step.docsIn * step.keep)),
        elapsed: millis(n * 10),
      };
      switch (step.kind) {
        case "progress":
          events.push({
            _tag: "StageProgressed",
            ...next(),
            runId: id,
            stage: step.stage,
            ...counts,
          });
          break;
        case "finish":
          events.push({
            _tag: "StageFinished",
            ...next(),
            runId: id,
            stage: step.stage,
            ...counts,
            artifact: artifact(`${step.stage}.${n}`),
          });
          break;
        case "system":
          events.push({
            _tag: "SystemSampled",
            ...next(),
            runId: id,
            cpuPercent: step.cpu,
            rss: bytes(n),
          });
          break;
        case "done":
          events.push({ _tag: "RunFinished", ...next(), runId: id });
          break;
        case "failed":
          events.push({ _tag: "RunFailed", ...next(), runId: id, message: "synthetic failure" });
          break;
      }
    }
    return events;
  });
