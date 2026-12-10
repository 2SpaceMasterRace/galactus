import { useAtom, useAtomValue } from "@effect/atom-solid";
import { Match, Predicate } from "effect";
import { createMemo, For, Show } from "solid-js";
import { findingsOf } from "../../domain/findings.ts";
import { formatBytes, formatCount, formatDuration, formatShare } from "../../domain/format.ts";
import { funnelOf } from "../../domain/funnel.ts";
import type { FunnelRow } from "../../domain/funnel.ts";
import { runColorSlot } from "../../domain/palette.ts";
import { formatRoute } from "../../domain/route.ts";
import { runElapsed, runOrder } from "../../domain/run.ts";
import type { Run, StageState } from "../../domain/run.ts";
import { routeAtom } from "../../state/route.ts";
import { focusedRunAtom } from "../../state/selection.ts";
import { connectionAtom, workspaceAtom } from "../../state/workspace.ts";
import { TimeSeries } from "../../data-tools/time-series.tsx";
import { ColorChip } from "../../ui/color-chip.tsx";
import { Meter } from "../../ui/meter.tsx";
import { Notice } from "../../ui/notice.tsx";
import { Panel } from "../../ui/panel.tsx";

/** Answers "is my run healthy and where is the data going?" without a click. */
export function OverviewPage() {
  const run = useAtomValue(() => focusedRunAtom);
  const connection = useAtomValue(() => connectionAtom);
  return (
    <Show
      when={run()}
      fallback={
        <Show
          when={!Predicate.isTagged(connection(), "Connecting")}
          fallback={
            <Notice tone="neutral" title="Connecting to galactus serve…">
              Runs appear as soon as the first event arrives.
            </Notice>
          }
        >
          <Notice tone="neutral" title="No runs yet">
            Start one with <code class="num">galactus run recipe.yaml</code>. This page then shows
            how many documents each stage keeps, how fast, and what the machine is doing, as the run
            happens.
          </Notice>
        </Show>
      }
    >
      {(current) => <RunOverview run={current()} />}
    </Show>
  );
}

function RunOverview(props: { readonly run: Run }) {
  const workspace = useAtomValue(() => workspaceAtom);
  const funnel = createMemo(() => funnelOf(props.run));
  const findings = createMemo(() => findingsOf(props.run));
  const slot = () => runColorSlot(runOrder(workspace()), props.run.id);

  return (
    <article class="flex flex-col gap-6">
      <header class="flex flex-wrap items-baseline gap-x-6 gap-y-1">
        <h1 class="flex items-center gap-2 text-lg font-semibold">
          <ColorChip slot={slot()} label={`colour of ${props.run.id}`} />
          <span class="num">{props.run.id}</span>
        </h1>
        <span class="max-w-[40ch] truncate text-sm text-ink-muted" title={props.run.name}>
          {props.run.name}
        </span>
        <span class="num text-sm">{statusLine(props.run)}</span>
        <Show when={props.run.stages.find((s) => !Predicate.isTagged(s, "Pending"))}>
          {(first) => <span class="num text-sm">docs in {formatCount(docsIn(first()))}</span>}
        </Show>
      </header>

      <Show when={findings().length > 0}>
        <section aria-label="Findings" class="max-w-prose font-serif text-[17px] leading-relaxed">
          <For each={findings()}>{(sentence) => <p>{sentence}</p>}</For>
        </section>
      </Show>

      <Panel
        title="Pipeline"
        aside={<span class="text-xs text-ink-muted">docs kept · docs/s · time</span>}
      >
        <table class="w-full border-collapse text-sm">
          <caption class="sr-only">Documents kept after each stage of {props.run.id}</caption>
          <tbody>
            <For each={funnel()} keyed={(row) => row.stage}>
              {(row) => <FunnelLine row={row()} />}
            </For>
          </tbody>
        </table>
      </Panel>

      <SystemPanels run={props.run} slot={slot()} />

      <Panel title="Artifacts">
        <Show
          when={props.run.stages.some((s) => Predicate.isTagged(s, "Done"))}
          fallback={
            <p class="font-serif text-sm text-ink-muted">
              Each stage writes an artifact when it finishes; none has finished yet.
            </p>
          }
        >
          <ul class="num flex flex-wrap gap-x-5 gap-y-1 text-sm">
            <For each={props.run.stages.flatMap(artifactOf)}>{(id) => <li>{id}</li>}</For>
          </ul>
        </Show>
      </Panel>
    </article>
  );
}

const docsIn = (state: StageState): number =>
  Match.value(state).pipe(
    Match.tagsExhaustive({
      Pending: () => 0,
      Running: ({ counts }) => counts.docsIn,
      Done: ({ counts }) => counts.docsIn,
    }),
  );

const artifactOf = (state: StageState): ReadonlyArray<string> =>
  Match.value(state).pipe(
    Match.tags({ Done: ({ artifact }): ReadonlyArray<string> => [artifact] }),
    Match.orElse((): ReadonlyArray<string> => []),
  );

const statusLine = (run: Run) =>
  Match.value(run.status).pipe(
    Match.tagsExhaustive({
      Running: () => `running ${formatDuration(runElapsed(run))}`,
      Succeeded: () => `finished in ${formatDuration(runElapsed(run))}`,
      Failed: () => `failed after ${formatDuration(runElapsed(run))}`,
    }),
  );

function FunnelLine(props: { readonly row: FunnelRow }) {
  const [route, setRoute] = useAtom(() => routeAtom);
  const target = () => ({ ...route(), page: "stages" as const, stage: props.row.stage });
  return (
    <tr
      class="border-b border-rule/50"
      // Raw values for the browser properties in tests/bombadil; never read by the app.
      data-stage={props.row.stage}
      data-kept={Predicate.isTagged(props.row, "Measured") ? props.row.kept : undefined}
      data-done={Predicate.isTagged(props.row, "Measured") ? String(props.row.done) : undefined}
    >
      <th scope="row" class="w-24 py-1.5 pr-3 text-left font-normal">
        <a
          href={formatRoute(target())}
          class="hover:underline"
          onClick={(event) => {
            event.preventDefault();
            setRoute(target());
          }}
        >
          {props.row.stage}
        </a>
      </th>
      {Match.value(props.row).pipe(
        Match.tagsExhaustive({
          Pending: () => (
            <td colspan={4} class="py-1.5 text-xs text-ink-muted">
              waiting
            </td>
          ),
          Measured: (row) => (
            <>
              <td class="w-full py-1.5">
                <Meter
                  value={row.share}
                  label={`${row.stage} kept ${formatShare(row.share)} of input`}
                  tone={row.done ? "accent" : "muted"}
                />
              </td>
              <td class="num py-1.5 pl-3 text-right">{formatCount(row.kept)}</td>
              <td class="num py-1.5 pl-3 text-right text-ink-muted">
                {row.rate === undefined ? "-" : formatCount(row.rate)}
              </td>
              <td class="num py-1.5 pl-3 text-right text-ink-muted">
                {row.done ? formatDuration(row.elapsed) : "running"}
              </td>
            </>
          ),
        }),
      )}
    </tr>
  );
}

function SystemPanels(props: { readonly run: Run; readonly slot: number }) {
  const x = createMemo(() => props.run.system.map((point) => point.at / 1000));
  const cpu = createMemo(() => [props.run.system.map((point) => point.cpuPercent)]);
  const rss = createMemo(() => [props.run.system.map((point) => point.rss)]);
  const series = () => [{ label: props.run.id, slot: props.slot }];
  const throughput = createMemo(() => ({
    x: props.run.throughput.map((point) => point.at / 1000),
    y: props.run.throughput.map((point) => point.docsPerSecond),
  }));
  return (
    <div class="grid gap-6 md:grid-cols-3">
      <Panel
        title="Throughput"
        aside={<span class="text-xs text-ink-muted">docs/s, all stages</span>}
      >
        <Show when={throughput().x.length > 1} fallback={<NoSamples />}>
          <TimeSeries
            title={`Throughput of ${props.run.id}`}
            series={series()}
            x={throughput().x}
            y={[throughput().y]}
            format={formatCount}
          />
        </Show>
      </Panel>
      <Panel title="CPU" aside={<span class="text-xs text-ink-muted">% of one core</span>}>
        <Show when={x().length > 1} fallback={<NoSamples />}>
          <TimeSeries
            title={`CPU use of ${props.run.id}`}

            series={series()}
            x={x()}
            y={cpu()}
            format={(v) => `${Math.round(v)}`}
          />
        </Show>
      </Panel>
      <Panel title="Memory" aside={<span class="text-xs text-ink-muted">resident set</span>}>
        <Show when={x().length > 1} fallback={<NoSamples />}>
          <TimeSeries
            title={`Memory use of ${props.run.id}`}

            series={series()}
            x={x()}
            y={rss()}
            format={formatBytes}
          />
        </Show>
      </Panel>
    </div>
  );
}

function NoSamples() {
  return (
    <p class="font-serif text-sm text-ink-muted">
      The run reports progress and machine use about once a second; a line appears here after the
      first two reports.
    </p>
  );
}
