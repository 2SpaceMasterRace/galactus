import type { RunId } from "./ids.ts";

/**
 * Number of categorical run colours in styles/tokens.css (--run-0 ... --run-7).
 * Eight is the most that stay distinguishable for common colour-vision
 * deficiencies; past that, runs repeat colours and rely on their labels.
 */
export const runColorCount = 8;

/** A run's colour slot, stable for the life of the workspace: the order it started in. */
export const runColorSlot = (order: ReadonlyArray<RunId>, run: RunId): number => {
  const index = order.indexOf(run);
  return (index < 0 ? 0 : index) % runColorCount;
};
