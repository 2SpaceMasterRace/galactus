import { useAtomValue } from "@effect/atom-solid";
import { Match, Predicate } from "effect";
import { createMemo, For, Show } from "solid-js";
import { formatBytes, formatCount, formatDuration, formatShare } from "../../domain/format.ts";
import { funnelOf } from "../../domain/funnel.ts";
import type { FunnelRow } from "../../domain/funnel.ts";
import { runColorSlot } from "../../domain/palette.ts";
import { runElapsed, runOrder } from "../../domain/run.ts";
import type { Run } from "../../domain/run.ts";
import { alignLines } from "../../domain/series.ts";
import type { Line } from "../../domain/series.ts";
import { stages } from "../../domain/stage.ts";
import { selectedRunsAtom } from "../../state/selection.ts";
import { workspaceAtom } from "../../state/workspace.ts";
import { TimeSeries } from "../../data-tools/time-series.tsx";
import { ColorChip } from "../../ui/color-chip.tsx";
import { Meter } from "../../ui/meter.tsx";
import { Notice } from "../../ui/notice.tsx";
import { Panel } from "../../ui/panel.tsx";
import { ConfigDiff } from "./config-diff.tsx";
import { RecipeHistory } from "./recipe-history.tsx";

/** Two or more runs side by side, each in its run colour on every panel. */
export function ComparePage() {
  const selected = useAtomValue(() => selectedRunsAtom);
  return (
    <div class="flex flex-col gap-8">
      <Show
        when={selected().length >= 2}
        fallback={
          <Notice tone="neutral" title="Select two or more runs to compare">
            Tick runs in the rail on the left, or pick a version in the recipe history below. Each
            run keeps its colour here, and every panel overlays them: the config diff, documents
            kept per stage, throughput, CPU and memory.
          </Notice>
        }
      >
        <Comparison runs={selected()} />
      </Show>
      <RecipeHistory />
    </div>
  );
}

function Comparison(props: { readonly runs: ReadonlyArray<Run> }) {
  const workspace = useAtomValue(() => workspaceAtom);
  const slot = (run: Run) => runColorSlot(runOrder(workspace()), run.id);
  const funnels = createMemo(() => props.runs.map((run) => ({ run, rows: funnelOf(run) })));
  const series = () => props.runs.map((run) => ({ label: run.id, slot: slot(run) }));
  // Seconds since each run started, so runs that ran at different times overlay.
  const elapsed = (run: Run, at: number) => (at - run.startedAt) / 1000;
  const overlay = (line: (run: Run) => Line) => createMemo(() => alignLines(props.runs.map(line)));
  const throughput = overlay((run) => ({
    x: run.throughput.map((p) => elapsed(run, p.at)),
    y: run.throughput.map((p) => p.docsPerSecond),
  }));
  const cpu = overlay((run) => ({
    x: run.system.map((p) => elapsed(run, p.at)),
    y: run.system.map((p) => p.cpuPercent),
  }));
  const rss = overlay((run) => ({
    x: run.system.map((p) => elapsed(run, p.at)),
    y: run.system.map((p) => p.rss),
  }));
  const axis = { _tag: "Elapsed", formatX: (s: number) => formatDuration(s * 1000) } as const;

  return (
    <article class="flex flex-col gap-6">
      <header class="flex flex-wrap items-center gap-x-5 gap-y-1">
        <h1 class="text-lg font-semibold">Compare</h1>
        <For each={props.runs}>
          {(run) => (
            <span class="num flex items-center gap-1.5 text-sm">
              <ColorChip slot={slot(run)} label={`colour of ${run.id}`} />
              {run.id}
              <span class="text-ink-muted">{statusOf(run)}</span>
            </span>
          )}
        </For>
      </header>

      <ConfigDiff runs={props.runs} slot={slot} />

      <Panel
        title="Docs kept per stage"
        aside={<span class="text-xs text-ink-muted">share of each run's input</span>}
      >
        <table class="w-full border-collapse text-sm">
          <caption class="sr-only">Documents kept after each stage, per run</caption>
          <thead>
            <tr class="text-left text-xs text-ink-muted">
              <th scope="col" class="w-24 pb-1 font-normal">
                stage
              </th>
              <th scope="col" class="pb-1 font-normal">
                run
              </th>
              <th scope="col" class="w-full pb-1 font-normal">
                <span class="sr-only">bar</span>
              </th>
              <th scope="col" class="pb-1 pl-3 text-right font-normal">
                kept
              </th>
              <th scope="col" class="pb-1 pl-3 text-right font-normal">
                share
              </th>
            </tr>
          </thead>
          <For each={stages}>
            {(stage) => (
              <tbody class="border-b border-rule/50">
                <For each={funnels()}>
                  {({ run, rows }, index) => {
                    const row = () => rows.find((r) => r.stage === stage);
                    return (
                      <tr>
                        <Show when={index() === 0}>
                          <th
                            scope="rowgroup"
                            rowspan={funnels().length}
                            class="py-1 pr-3 text-left align-top font-normal"
                          >
                            {stage}
                          </th>
                        </Show>
                        <td class="num py-1 pr-3 text-xs whitespace-nowrap">{run.id}</td>
                        <KeptCells row={row()} slot={slot(run)} />
                      </tr>
                    );
                  }}
                </For>
              </tbody>
            )}
          </For>
        </table>
      </Panel>

      <div class="grid gap-6 md:grid-cols-3">
        <Panel
          title="Throughput"
          aside={<span class="text-xs text-ink-muted">docs/s by time since start</span>}
        >
          <Chart
            title="Throughput by run"
            values={throughput()}
            series={series()}
            axis={axis}
            format={formatCount}
          />
        </Panel>
        <Panel title="CPU" aside={<span class="text-xs text-ink-muted">% of one core</span>}>
          <Chart
            title="CPU use by run"
            values={cpu()}
            series={series()}
            axis={axis}
            format={(v) => `${Math.round(v)}`}
          />
        </Panel>
        <Panel title="Memory" aside={<span class="text-xs text-ink-muted">resident set</span>}>
          <Chart
            title="Memory use by run"
            values={rss()}
            series={series()}
            axis={axis}
            format={formatBytes}
          />
        </Panel>
      </div>
    </article>
  );
}

function Chart(props: {
  readonly title: string;
  readonly values: ReturnType<typeof alignLines>;
  readonly series: ReadonlyArray<{ readonly label: string; readonly slot: number }>;
  readonly axis: { readonly _tag: "Elapsed"; readonly formatX: (seconds: number) => string };
  readonly format: (value: number) => string;
}) {
  return (
    <Show
      when={props.values.x.length > 1}
      fallback={
        <p class="font-serif text-sm text-ink-muted">Not enough samples yet to draw a line.</p>
      }
    >
      <TimeSeries
        title={props.title}
        series={props.series}
        x={props.values.x}
        y={props.values.ys}
        axis={props.axis}
        format={props.format}
      />
    </Show>
  );
}

function KeptCells(props: { readonly row: FunnelRow | undefined; readonly slot: number }) {
  return (
    <Show
      when={
        props.row !== undefined && Predicate.isTagged(props.row, "Measured") ? props.row : undefined
      }
      fallback={
        <td colspan={3} class="py-1 text-xs text-ink-muted">
          not reached
        </td>
      }
    >
      {(row) => (
        <>
          <td class="py-1">
            <Meter
              value={row().share}
              colorSlot={props.slot}
              label={`${row().stage} kept ${formatShare(row().share)}`}
            />
          </td>
          <td class="num py-1 pl-3 text-right">{formatCount(row().kept)}</td>
          <td class="num py-1 pl-3 text-right text-ink-muted">{formatShare(row().share)}</td>
        </>
      )}
    </Show>
  );
}

const statusOf = (run: Run) =>
  Match.value(run.status).pipe(
    Match.tagsExhaustive({
      Running: () => `running ${formatDuration(runElapsed(run))}`,
      Succeeded: () => `done ${formatDuration(runElapsed(run))}`,
      Failed: () => `failed ${formatDuration(runElapsed(run))}`,
    }),
  );
