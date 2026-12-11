import { Match } from "effect";
import { formatCount, formatShare } from "./format.ts";
import type { Run, StageState } from "./run.ts";
import type { Stage } from "./stage.ts";

/** One sentence about what a stage did on a run, from its counts alone. */
export const describeStage = (run: Run, stage: Stage): string => {
  const state: StageState = run.stages.find((s) => s.stage === stage) ?? { _tag: "Pending", stage };
  return Match.value(state).pipe(
    Match.tagsExhaustive({
      Pending: () => `On ${run.id}, ${stage} has not started.`,
      Running: ({ counts }) =>
        `On ${run.id}, ${stage} has taken in ${formatCount(counts.docsIn)} documents so far and kept ${formatCount(counts.docsOut)}${share(counts.docsIn, counts.docsOut)}.`,
      Done: ({ counts }) =>
        counts.docsIn === counts.docsOut
          ? `On ${run.id}, ${stage} kept all ${formatCount(counts.docsIn)} documents it received.`
          : `On ${run.id}, ${stage} removed ${formatCount(counts.docsIn - counts.docsOut)} of ${formatCount(counts.docsIn)} documents${share(counts.docsIn, counts.docsIn - counts.docsOut)}.`,
    }),
  );
};

const share = (total: number, part: number): string =>
  total > 0 ? ` (${formatShare(part / total)})` : "";
