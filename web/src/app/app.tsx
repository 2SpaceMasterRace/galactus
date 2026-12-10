import { useAtomValue } from "@effect/atom-solid";
import { Dynamic } from "@solidjs/web";
import type { JSX } from "@solidjs/web";
import { Errored } from "solid-js";
import type { Page } from "../domain/route.ts";
import { BenchmarksPage } from "../features/benchmarks/benchmarks-page.tsx";
import { ComparePage } from "../features/compare/compare-page.tsx";
import { LineagePage } from "../features/lineage/lineage-page.tsx";
import { OverviewPage } from "../features/overview/overview-page.tsx";
import { StagePage } from "../features/stage/stage-page.tsx";
import { routeAtom } from "../state/route.ts";
import { Notice } from "../ui/notice.tsx";
import { useUrlSync } from "./router.ts";
import { RunsRail } from "./runs-rail.tsx";
import { TopBar } from "./top-bar.tsx";

// Exhaustive by type: adding a page to domain/route.ts fails here until it has a component.
const pageComponents: { readonly [P in Page]: () => JSX.Element } = {
  overview: OverviewPage,
  stages: StagePage,
  compare: ComparePage,
  lineage: LineagePage,
  benchmarks: BenchmarksPage,
};

/** The shell: top bar, runs rail, and the page the URL names. */
export function App() {
  useUrlSync();
  const route = useAtomValue(() => routeAtom);
  return (
    <div class="grid h-dvh grid-cols-[16rem_1fr] grid-rows-[auto_1fr]">
      <TopBar />
      <RunsRail />
      {/* Focusable so keyboard users can scroll a long page (WCAG 2.1.1). */}
      <main tabindex={0} class="min-w-0 overflow-y-auto px-8 py-6">
        <Errored
          fallback={(error, reset) => (
            <Notice tone="danger" title="This page hit a bug">
              <p>{String(error())}</p>
              <p>
                The rest of the app still works. Report this with the steps that led here, then{" "}
                <button type="button" class="underline" onClick={reset}>
                  try the page again
                </button>
                .
              </p>
            </Notice>
          )}
        >
          <Dynamic component={pageComponents[route().page]} />
        </Errored>
      </main>
    </div>
  );
}
