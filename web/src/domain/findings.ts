import { Match, Predicate } from "effect";
import { formatCount, formatShare } from "./format.ts";
import { funnelOf } from "./funnel.ts";
import type { FunnelRow } from "./funnel.ts";
import type { Run } from "./run.ts";

type Measured = Extract<FunnelRow, { _tag: "Measured" }>;

/**
 * Plain sentences that answer "what happened to the data?" before any chart,
 * generated only from the run's own events. Empty until there is something
 * true to say.
 */
export const findingsOf = (run: Run): ReadonlyArray<string> => {
  const rows = funnelOf(run).filter((row): row is Measured => Predicate.isTagged(row, "Measured"));
  const started = run.stages.flatMap((state) =>
    Predicate.isTagged(state, "Pending") ? [] : [state.counts.docsIn],
  );
  const input = started[0] ?? 0;
  if (rows.length === 0 || input === 0) return [];

  const sentences: Array<string> = [];
  const last = rows.at(-1);
  if (last !== undefined) {
    const verb = last.done ? "kept" : "has kept";
    sentences.push(
      `${last.done && rows.length === run.stages.length ? "The pipeline" : `So far the pipeline`} ${verb} ${formatCount(last.kept)} of ${formatCount(input)} documents (${formatShare(last.share)}).`,
    );
  }

  // The stage that removed the most documents, among finished stages.
  let previous = input;
  let biggest: { readonly stage: string; readonly removed: number } | undefined;
  for (const row of rows) {
    const removed = previous - row.kept;
    if (row.done && removed > 0 && (biggest === undefined || removed > biggest.removed)) {
      biggest = { stage: row.stage, removed };
    }
    previous = row.kept;
  }
  if (biggest !== undefined) {
    sentences.push(
      `${biggest.stage} removed the most: ${formatCount(biggest.removed)} documents (${formatShare(biggest.removed / input)} of the input).`,
    );
  }

  const status = Match.value(run.status).pipe(
    Match.tagsExhaustive({
      Running: () => undefined,
      Succeeded: () => undefined,
      Failed: ({ message }) => {
        const failedIn = run.stages.find((state) => Predicate.isTagged(state, "Running"));
        return `The run failed${failedIn === undefined ? "" : ` in ${failedIn.stage}`}: ${message}`;
      },
    }),
  );
  if (status !== undefined) sentences.push(status);
  return sentences;
};
