import { Predicate } from "effect";
import type { Count, Millis } from "./ids.ts";
import type { Run, StageState } from "./run.ts";
import type { Stage } from "./stage.ts";

export type FunnelRow =
  | { readonly _tag: "Pending"; readonly stage: Stage }
  | {
      readonly _tag: "Measured";
      readonly stage: Stage;
      readonly done: boolean;
      readonly kept: Count;
      /** kept / documents entering the first stage, in [0, 1]. */
      readonly share: number;
      /** Documents per second over the stage so far; undefined before any time has passed. */
      readonly rate: number | undefined;
      readonly elapsed: Millis;
    };

const rateOf = (docs: number, elapsed: number): number | undefined =>
  elapsed > 0 ? (docs * 1000) / elapsed : undefined;

const firstInput = (stages: ReadonlyArray<StageState>): number => {
  for (const state of stages) {
    if (!Predicate.isTagged(state, "Pending")) return state.counts.docsIn;
  }
  return 0;
};

/** One row per declared stage, with bar widths relative to the documents that entered the pipeline. */
export const funnelOf = (run: Run): ReadonlyArray<FunnelRow> => {
  const total = firstInput(run.stages);
  return run.stages.map((state): FunnelRow => {
    if (Predicate.isTagged(state, "Pending")) return state;
    const { docsIn, docsOut, elapsed } = state.counts;
    return {
      _tag: "Measured",
      stage: state.stage,
      done: Predicate.isTagged(state, "Done"),
      kept: docsOut,
      share: total > 0 ? Math.min(1, docsOut / total) : 0,
      rate: rateOf(docsIn, elapsed),
      elapsed,
    };
  });
};

/** Documents removed by the stages so far, as a share of the input. */
export const removedShare = (rows: ReadonlyArray<FunnelRow>): number | undefined => {
  const measured = rows.filter((row) => Predicate.isTagged(row, "Measured"));
  const last = measured.at(-1);
  return last === undefined ? undefined : 1 - last.share;
};
