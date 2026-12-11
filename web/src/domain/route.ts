import { Match } from "effect";
import type { RunId, SequenceIndex, ShardId } from "./ids.ts";
import { isRunId, isSequenceIndex, isShardId } from "./ids.ts";
import type { Stage } from "./stage.ts";
import { isStage } from "./stage.ts";

export const pages = ["overview", "stages", "compare", "lineage", "benchmarks"] as const;
export type Page = (typeof pages)[number];
const isPage = (u: unknown): u is Page => pages.some((page) => page === u);

/** The views of a document on the lineage page; keys 1-3 switch between them. */
export const documentViews = ["text", "decisions", "source"] as const;
export type DocumentView = (typeof documentViews)[number];
const isDocumentView = (u: unknown): u is DocumentView => documentViews.some((v) => v === u);

/** One packed sequence: which shard, and where in it. */
export type SequenceRef = { readonly shard: ShardId; readonly index: SequenceIndex };

/** Each page and the selection inside it; a page carries exactly the state it uses. */
export type PageState =
  | { readonly page: "overview" }
  | { readonly page: "stages"; readonly stage: Stage }
  | {
      readonly page: "compare";
      /** The recipe version the history scrubber points at; the newest when absent. */
      readonly version: RunId | undefined;
    }
  | {
      readonly page: "lineage";
      /** The sequence shown; the first sequence of shard 0 when absent. */
      readonly sequence: SequenceRef | undefined;
      /** Index of the selected segment inside the sequence. */
      readonly segment: number;
      readonly view: DocumentView;
    }
  | { readonly page: "benchmarks" };

/** Everything the URL holds: the selected runs, the page and the selection inside the page. */
export type Route = { readonly runs: ReadonlyArray<RunId> } & PageState;

/** The state a page opens in when nothing inside it is selected yet. */
export const pageState = (page: Page): PageState =>
  Match.value(page).pipe(
    Match.withReturnType<PageState>(),
    Match.when("overview", () => ({ page: "overview" })),
    Match.when("stages", () => ({ page: "stages", stage: "extract" })),
    Match.when("compare", () => ({ page: "compare", version: undefined })),
    Match.when("lineage", () => ({
      page: "lineage",
      sequence: undefined,
      segment: 0,
      view: "text",
    })),
    Match.when("benchmarks", () => ({ page: "benchmarks" })),
    Match.exhaustive,
  );

export const defaultRoute: Route = { runs: [], page: "overview" };

/** Open `page` in its default state, keeping the run selection. */
export const toPage = (route: Route, page: Page): Route => ({
  runs: route.runs,
  ...pageState(page),
});

/** The stage the stages page shows; its default stage on any other page. */
export const stageOf = (route: Route): Stage =>
  Match.value(route).pipe(
    Match.discriminator("page")("stages", (r) => r.stage),
    Match.orElse(() => "extract" as const),
  );

export type LineageState = Extract<PageState, { readonly page: "lineage" }>;

/** The lineage page's selection; its defaults on any other page. */
export const lineageOf = (route: Route): LineageState =>
  Match.value(route).pipe(
    Match.withReturnType<LineageState>(),
    Match.discriminator("page")("lineage", ({ page, sequence, segment, view }) => ({
      page,
      sequence,
      segment,
      view,
    })),
    Match.orElse(() => ({ page: "lineage", sequence: undefined, segment: 0, view: "text" })),
  );

const natural = (text: string | undefined): number | undefined => {
  if (text === undefined || !/^\d{1,9}$/.test(text)) return undefined;
  return Number(text);
};

/** Parse a location. Unknown pages fall back to the overview; malformed parts take defaults. */
export const parseRoute = (pathname: string, search: string): Route => {
  const [first, second, third] = pathname.split("/").filter((part) => part.length > 0);
  const params = new URLSearchParams(search);
  const runs = (params.get("runs") ?? "")
    .split(",")
    .filter(isRunId)
    .filter((run, index, all) => all.indexOf(run) === index);
  const page = isPage(first) ? first : "overview";
  const state = Match.value(pageState(page)).pipe(
    Match.withReturnType<PageState>(),
    Match.discriminatorsExhaustive("page")({
      overview: (s) => s,
      benchmarks: (s) => s,
      stages: (s) => (isStage(second) ? { ...s, stage: second } : s),
      compare: (s) => {
        const version = params.get("version");
        return isRunId(version) ? { ...s, version } : s;
      },
      lineage: (s) => {
        const shard = natural(second);
        const index = natural(third);
        const segment = natural(params.get("segment") ?? undefined);
        const view = params.get("view");
        return {
          ...s,
          sequence: isShardId(shard) && isSequenceIndex(index) ? { shard, index } : s.sequence,
          segment: segment ?? s.segment,
          view: isDocumentView(view) ? view : s.view,
        };
      },
    }),
  );
  return { runs, ...state };
};

export const formatRoute = (route: Route): string => {
  const params = new URLSearchParams();
  if (route.runs.length > 0) params.set("runs", route.runs.join(","));
  const path = Match.value(route).pipe(
    Match.discriminatorsExhaustive("page")({
      overview: () => "/overview",
      benchmarks: () => "/benchmarks",
      stages: (r) => `/stages/${r.stage}`,
      compare: (r) => {
        if (r.version !== undefined) params.set("version", r.version);
        return "/compare";
      },
      lineage: (r) => {
        if (r.segment !== 0) params.set("segment", String(r.segment));
        if (r.view !== "text") params.set("view", r.view);
        return r.sequence === undefined
          ? "/lineage"
          : `/lineage/${r.sequence.shard}/${r.sequence.index}`;
      },
    }),
  );
  // Commas stay readable in run lists; URLSearchParams would escape them.
  const query = params.toString().replaceAll("%2C", ",");
  return query.length > 0 ? `${path}?${query}` : path;
};

/**
 * What earns a browser history entry: the page, the runs, the stage and the
 * sequence. Fine-grained moves inside a page (a segment, a view, a recipe
 * version while scrubbing) replace the current entry instead, so Back leaves
 * the page rather than replaying every keypress.
 */
export const historyKey = (route: Route): string =>
  formatRoute(
    Match.value(route).pipe(
      Match.withReturnType<Route>(),
      Match.discriminator("page")("lineage", (r) => ({ ...r, segment: 0, view: "text" })),
      Match.discriminator("page")("compare", (r) => ({ ...r, version: undefined })),
      Match.orElse((r) => r),
    ),
  );
