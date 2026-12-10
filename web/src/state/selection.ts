import { Atom } from "effect/reactivity";
import type { Run } from "../domain/run.ts";
import { findRun } from "../domain/run.ts";
import { routeAtom } from "./route.ts";
import { workspaceAtom } from "./workspace.ts";

/**
 * The run a single-run page shows: the first selected run, or else the most
 * recently started one, so the overview answers its question without a click.
 */
export const focusedRunAtom = Atom.make((get): Run | undefined => {
  const workspace = get(workspaceAtom);
  const [selected] = get(routeAtom).runs;
  if (selected !== undefined) return findRun(workspace, selected);
  return workspace.runs.at(-1);
});
