import type { RunId } from "./ids.ts";
import { isRunId } from "./ids.ts";
import type { Stage } from "./stage.ts";
import { isStage } from "./stage.ts";

export const pages = ["overview", "stages", "compare", "lineage", "benchmarks"] as const;
export type Page = (typeof pages)[number];
const isPage = (u: unknown): u is Page => pages.some((page) => page === u);

/** Everything the URL holds: the page, the selected runs and the selection inside the page. */
export type Route = {
  readonly page: Page;
  readonly runs: ReadonlyArray<RunId>;
  /** Only meaningful on the stages page. */
  readonly stage: Stage | undefined;
};

export const defaultRoute: Route = { page: "overview", runs: [], stage: undefined };

/** Parse a location. Unknown pages fall back to the overview; malformed parts are dropped. */
export const parseRoute = (pathname: string, search: string): Route => {
  const [first, second] = pathname.split("/").filter((part) => part.length > 0);
  const params = new URLSearchParams(search);
  const runs = (params.get("runs") ?? "")
    .split(",")
    .filter(isRunId)
    .filter((run, index, all) => all.indexOf(run) === index);
  const page = isPage(first) ? first : "overview";
  return { page, runs, stage: page === "stages" && isStage(second) ? second : undefined };
};

export const formatRoute = (route: Route): string => {
  const path = route.stage === undefined ? `/${route.page}` : `/${route.page}/${route.stage}`;
  const runs = route.runs.map((run) => encodeURIComponent(run)).join(",");
  return runs.length > 0 ? `${path}?runs=${runs}` : path;
};
