import { useAtom, useAtomValue } from "@effect/atom-solid";
import { Match } from "effect";
import { createMemo, For, Show } from "solid-js";
import { formatCount, formatDuration, formatShare } from "../../domain/format.ts";
import { runColorSlot } from "../../domain/palette.ts";
import { formatRoute } from "../../domain/route.ts";
import { runOrder } from "../../domain/run.ts";
import type { Run, StageState } from "../../domain/run.ts";
import { stageNotes } from "../../domain/stage-notes.ts";
import { describeStage } from "../../domain/stage-summary.ts";
import { stages } from "../../domain/stage.ts";
import type { Stage } from "../../domain/stage.ts";
import { routeAtom } from "../../state/route.ts";
import { focusedRunAtom } from "../../state/selection.ts";
import { workspaceAtom } from "../../state/workspace.ts";
import { TimeSeries } from "../../data-tools/time-series.tsx";
import { ColorChip } from "../../ui/color-chip.tsx";
import { Notice } from "../../ui/notice.tsx";
import { Panel } from "../../ui/panel.tsx";

/** A notebook per stage: what it does, what it did on this run, and how every run compares. */
export function StagePage() {
  const [route, setRoute] = useAtom(() => routeAtom);
  const stage = () => route().stage ?? "extract";
  return (
    <article class="flex flex-col gap-6">
      <nav aria-label="Stages">
        <ul class="flex flex-wrap gap-x-4 gap-y-1 text-sm">
          <For each={stages}>
            {(s) => {
              const target = () => ({ ...route(), page: "stages" as const, stage: s });
              return (
                <li>
                  <a
                    href={formatRoute(target())}
                    aria-current={stage() === s ? "page" : undefined}
                    class="text-ink-muted hover:text-ink aria-[current=page]:text-ink aria-[current=page]:underline"
                    onClick={(event) => {
                      event.preventDefault();
                      setRoute(target());
                    }}
                  >
                    {s}
                  </a>
                </li>
              );
            }}
          </For>
        </ul>
      </nav>
      <StageNotebook stage={stage()} />
    </article>
  );
}

function StageNotebook(props: { readonly stage: Stage }) {
  const workspace = useAtomValue(() => workspaceAtom);
  const focused = useAtomValue(() => focusedRunAtom);
  const slot = (run: Run) => runColorSlot(runOrder(workspace()), run.id);
  const points = createMemo(() =>
    (focused()?.throughput ?? []).filter((point) => point.stage === props.stage),
  );

  return (
    <>
      <header class="max-w-prose">
        <h1 class="text-lg font-semibold">Stages › {props.stage}</h1>
        <p class="mt-3 font-serif text-[17px] leading-relaxed">{stageNotes[props.stage]}</p>
        <Show when={focused()}>
          {(run) => (
            <p class="mt-2 font-serif text-[17px] leading-relaxed">
              {describeStage(run(), props.stage)}
            </p>
          )}
        </Show>
      </header>

      <Panel title={`${props.stage} on every run`}>
        <Show
          when={workspace().runs.length > 0}
          fallback={
            <p class="font-serif text-sm text-ink-muted">No runs yet; each run adds a row here.</p>
          }
        >
          <table class="w-full border-collapse text-sm">
            <caption class="sr-only">{props.stage} counts per run</caption>
            <thead>
              <tr class="text-left text-xs text-ink-muted">
                <th scope="col" class="pb-1 font-normal">
                  run
                </th>
                <th scope="col" class="pb-1 pl-3 text-right font-normal">
                  docs in
                </th>
                <th scope="col" class="pb-1 pl-3 text-right font-normal">
                  docs out
                </th>
                <th scope="col" class="pb-1 pl-3 text-right font-normal">
                  removed
                </th>
                <th scope="col" class="pb-1 pl-3 text-right font-normal">
                  docs/s
                </th>
                <th scope="col" class="pb-1 pl-3 text-right font-normal">
                  time
                </th>
                <th scope="col" class="pb-1 pl-3 text-left font-normal">
                  artifact
                </th>
              </tr>
            </thead>
            <tbody>
              <For each={[...workspace().runs].reverse()} keyed={(run) => run.id}>
                {(run) => (
                  <tr class="border-b border-rule/50">
                    <th scope="row" class="py-1 text-left font-normal">
                      <span class="num flex items-center gap-1.5">
                        <ColorChip slot={slot(run())} label={`colour of ${run().id}`} />
                        {run().id}
                      </span>
                    </th>
                    <StageCells state={run().stages.find((s) => s.stage === props.stage)} />
                  </tr>
                )}
              </For>
            </tbody>
          </table>
        </Show>
      </Panel>

      <Panel
        title="Throughput"
        aside={<span class="text-xs text-ink-muted">docs/s for this stage on the focused run</span>}
      >
        <Show
          when={focused() !== undefined && points().length > 1 ? focused() : undefined}
          fallback={
            <p class="font-serif text-sm text-ink-muted">
              This stage has not reported progress twice on the focused run yet.
            </p>
          }
        >
          {(run) => (
            <TimeSeries
              title={`${props.stage} throughput on ${run().id}`}
              series={[{ label: run().id, slot: slot(run()) }]}
              x={points().map((point) => point.at / 1000)}
              y={[points().map((point) => point.docsPerSecond)]}
              format={formatCount}
            />
          )}
        </Show>
      </Panel>

      <Notice tone="neutral" title="Interactive figures need the query API">
        The inputs and linked histograms for this stage (for dedup: MinHash bands and rows, the
        candidate curve, cluster sizes and the cluster table) query DuckDB through galactus serve.
        They appear here once that endpoint exists.
      </Notice>
    </>
  );
}

function StageCells(props: { readonly state: StageState | undefined }) {
  const cells = (
    docsIn: string,
    docsOut: string,
    removed: string,
    rate: string,
    time: string,
    artifact: string,
  ) => (
    <>
      <td class="num py-1 pl-3 text-right">{docsIn}</td>
      <td class="num py-1 pl-3 text-right">{docsOut}</td>
      <td class="num py-1 pl-3 text-right text-ink-muted">{removed}</td>
      <td class="num py-1 pl-3 text-right text-ink-muted">{rate}</td>
      <td class="num py-1 pl-3 text-right text-ink-muted">{time}</td>
      <td class="num py-1 pl-3 text-left text-ink-muted">{artifact}</td>
    </>
  );
  return (
    <Show when={props.state} fallback={cells("-", "-", "-", "-", "-", "not in this run")}>
      {(state) =>
        Match.value(state()).pipe(
          Match.tagsExhaustive({
            Pending: () => cells("-", "-", "-", "-", "-", "waiting"),
            Running: ({ counts }) =>
              cells(
                formatCount(counts.docsIn),
                formatCount(counts.docsOut),
                removedText(counts.docsIn, counts.docsOut),
                rateText(counts.docsIn, counts.elapsed),
                "running",
                "-",
              ),
            Done: ({ counts, artifact }) =>
              cells(
                formatCount(counts.docsIn),
                formatCount(counts.docsOut),
                removedText(counts.docsIn, counts.docsOut),
                rateText(counts.docsIn, counts.elapsed),
                formatDuration(counts.elapsed),
                artifact,
              ),
          }),
        )
      }
    </Show>
  );
}

const removedText = (docsIn: number, docsOut: number) =>
  docsIn > 0 ? formatShare((docsIn - docsOut) / docsIn) : "-";
const rateText = (docs: number, ms: number) => (ms > 0 ? formatCount((docs * 1000) / ms) : "-");
