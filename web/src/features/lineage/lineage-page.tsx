import { useAtom, useAtomSet, useAtomValue } from "@effect/atom-solid";
import { AsyncResult } from "effect/reactivity";
import { Match } from "effect";
import { createMemo, For, onCleanup, Show } from "solid-js";
import { formatExact, formatShare } from "../../domain/format.ts";
import {
  clampSegment,
  fillShare,
  paddingTokens,
  segmentAt,
  segmentLabel,
  segmentTokens,
  stepSequence,
} from "../../domain/lineage.ts";
import type { PackedSequence, Segment } from "../../domain/lineage.ts";
import { documentViews, formatRoute, lineageOf, toPage } from "../../domain/route.ts";
import type { DocumentView, LineageState, Route, SequenceRef } from "../../domain/route.ts";
import { randomSequenceAtom, sequenceAtom } from "../../state/lineage.ts";
import { routeAtom } from "../../state/route.ts";
import { Button } from "../../ui/button.tsx";
import { FisheyeText } from "../../ui/fisheye-text.tsx";
import { Notice } from "../../ui/notice.tsx";
import { Panel } from "../../ui/panel.tsx";
import { ToggleGroup } from "../../ui/toggle-group.tsx";

const viewLabels: { readonly [V in DocumentView]: string } = {
  text: "text",
  decisions: "decisions",
  source: "source",
};

/** A packed sequence as document segments; any segment traced back to its source. */
export function LineagePage() {
  const result = useAtomValue(() => sequenceAtom);
  return (
    <article class="flex flex-col gap-6">
      {AsyncResult.matchWithError(result(), {
        onInitial: () => (
          <Notice tone="neutral" title="Loading the sequence…">
            Reading the packed sequence and the lineage of every document in it.
          </Notice>
        ),
        onError: (error) =>
          Match.value(error).pipe(
            Match.tagsExhaustive({
              NotFound: () => (
                <Notice tone="warning" title="No such sequence">
                  This shard has no sequence at that position. Use prev, next or random to pick one
                  that exists.
                </Notice>
              ),
              ApiUnavailable: (e) => (
                <Notice tone="warning" title="Lineage is unavailable">
                  {e.message} The sequence loads again when the server answers; reload to retry now.
                </Notice>
              ),
              SchemaMismatch: (e) => (
                <Notice tone="danger" title="Lineage data this UI cannot read">
                  {e.message}
                </Notice>
              ),
            }),
          ),
        onDefect: (defect) => {
          // A defect is a bug: let the page's error boundary show it.
          throw defect;
        },
        onSuccess: (success) => <SequenceView sequence={success.value} />,
      })}
    </article>
  );
}

function SequenceView(props: { readonly sequence: PackedSequence }) {
  const [route, setRoute] = useAtom(() => routeAtom);
  const random = useAtomSet(() => randomSequenceAtom);
  const state = () => lineageOf(route());
  const ref = (): SequenceRef => ({ shard: props.sequence.shard, index: props.sequence.index });
  const selected = () => clampSegment(state().segment, props.sequence.segments.length);
  const segment = () => props.sequence.segments[selected()];
  const go = (patch: Partial<Omit<LineageState, "page">>) =>
    setRoute(withLineage(route(), { ...state(), ...patch }));
  const step = (delta: -1 | 1) => {
    const next = stepSequence(ref(), props.sequence.count, delta);
    if (next !== undefined) go({ sequence: next, segment: 0 });
  };

  // j/k step through segments and 1-3 switch views, as in the doc; never while typing.
  const onKey = (event: KeyboardEvent) => {
    if (event.metaKey || event.ctrlKey || event.altKey) return;
    const target = event.target;
    if (target instanceof HTMLInputElement || target instanceof HTMLTextAreaElement) return;
    const count = props.sequence.segments.length;
    const view = documentViews[Number(event.key) - 1];
    if (event.key === "j" && count > 0) go({ segment: Math.min(count - 1, selected() + 1) });
    else if (event.key === "k" && count > 0) go({ segment: Math.max(0, selected() - 1) });
    else if (view !== undefined) go({ view });
    else return;
    event.preventDefault();
  };
  window.addEventListener("keydown", onKey);
  onCleanup(() => window.removeEventListener("keydown", onKey));

  return (
    <>
      <header class="flex flex-wrap items-center gap-x-6 gap-y-2">
        <h1 class="num text-lg font-semibold">
          Lineage <span class="text-ink-muted">shard</span> {props.sequence.shard}{" "}
          <span class="text-ink-muted">› seq</span> {formatExact(props.sequence.index)}
        </h1>
        <span class="num text-sm text-ink-muted">
          {formatExact(props.sequence.index + 1)} of {formatExact(props.sequence.count)} in shard ·
          run {props.sequence.runId}
        </span>
        <div class="ml-auto flex gap-2">
          <Button
            size="sm"
            label="prev sequence"
            disabled={stepSequence(ref(), props.sequence.count, -1) === undefined}
            onClick={() => step(-1)}
          >
            <span aria-hidden="true">‹</span> prev
          </Button>
          <Button
            size="sm"
            label="random sequence"
            disabled={props.sequence.count < 2}
            onClick={() => random({ ref: ref(), count: props.sequence.count })}
          >
            random
          </Button>
          <Button
            size="sm"
            label="next sequence"
            disabled={stepSequence(ref(), props.sequence.count, 1) === undefined}
            onClick={() => step(1)}
          >
            next <span aria-hidden="true">›</span>
          </Button>
        </div>
      </header>

      <Panel
        title="Packed sequence"
        aside={
          <span class="num text-xs text-ink-muted">
            {formatExact(props.sequence.length)} tokens · {formatShare(fillShare(props.sequence))}{" "}
            filled · arrows or j/k move between segments
          </span>
        }
      >
        <SegmentBar
          sequence={props.sequence}
          selected={selected()}
          onSelect={(index) => go({ segment: index })}
        />
      </Panel>

      <Show
        when={segment()}
        fallback={
          <Notice tone="neutral" title="This sequence is all padding">
            The packer put no document into it, so there is no lineage to trace. That is rare; it
            usually means the shard ended with too few tokens left for another document.
          </Notice>
        }
      >
        {(current) => (
          <SegmentDetail
            segment={current()}
            label={segmentLabel(selected())}
            sequence={props.sequence}
            view={state().view}
            onView={(view) => go({ view })}
            routeFor={(runs) => formatRoute({ ...toPage(route(), "overview"), runs })}
            onRun={(runs) => setRoute({ ...toPage(route(), "overview"), runs })}
          />
        )}
      </Show>
    </>
  );
}

const withLineage = (route: Route, state: LineageState): Route => ({ runs: route.runs, ...state });

/** Page Up and Page Down jump this many segments: a tenth of a typical 50-segment sequence. */
const segmentPage = 5;

/**
 * The sequence as one bar: each segment's width is its share of the token
 * capacity, padding hatched at the end. The whole bar is a single slider, so
 * the target stays large even when a sequence packs 200 one-token documents
 * (WCAG 2.5.8): click picks the segment under the pointer, arrow keys step.
 * Letters sit below the bar so the label never depends on the fill colour.
 */
function SegmentBar(props: {
  readonly sequence: PackedSequence;
  readonly selected: number;
  readonly onSelect: (index: number) => void;
}) {
  const width = (tokens: number) => `${(tokens / Math.max(1, props.sequence.length)) * 100}%`;
  const padding = createMemo(() => paddingTokens(props.sequence));
  const last = () => props.sequence.segments.length - 1;
  const describe = (index: number) => {
    const segment = props.sequence.segments[index];
    return segment === undefined
      ? "no segment"
      : `segment ${segmentLabel(index)} of ${formatExact(last() + 1)}: document ${segment.docId}, tokens ${formatExact(segment.start)} to ${formatExact(segment.end - 1)}`;
  };
  const choose = (index: number) => props.onSelect(Math.max(0, Math.min(last(), index)));
  const onKey = (event: KeyboardEvent) => {
    const next =
      event.key === "ArrowRight" || event.key === "ArrowUp"
        ? props.selected + 1
        : event.key === "ArrowLeft" || event.key === "ArrowDown"
          ? props.selected - 1
          : event.key === "PageUp"
            ? props.selected + segmentPage
            : event.key === "PageDown"
              ? props.selected - segmentPage
              : event.key === "Home"
                ? 0
                : event.key === "End"
                  ? last()
                  : undefined;
    if (next === undefined) return;
    event.preventDefault();
    choose(next);
  };
  const onClick = (event: MouseEvent & { readonly currentTarget: HTMLDivElement }) => {
    const box = event.currentTarget.getBoundingClientRect();
    const token = Math.floor(((event.clientX - box.left) / box.width) * props.sequence.length);
    const index = segmentAt(props.sequence, token);
    if (index !== undefined) choose(index);
  };

  return (
    <div class="flex flex-col gap-1">
      <div
        role="slider"
        tabindex={0}
        aria-label="Segment of the sequence"
        aria-orientation="horizontal"
        aria-valuemin={0}
        aria-valuemax={Math.max(0, last())}
        aria-valuenow={props.selected}
        aria-valuetext={describe(props.selected)}
        aria-disabled={last() < 0 ? "true" : undefined}
        class="flex h-8 w-full cursor-pointer overflow-hidden border border-rule"
        onKeyDown={onKey}
        onClick={onClick}
      >
        <For each={props.sequence.segments}>
          {(segment, index) => (
            <span
              aria-hidden="true"
              data-segment={index()}
              data-selected={index() === props.selected ? "" : undefined}
              class="h-full min-w-px border-r border-paper bg-ink-muted/35 hover:bg-ink-muted/60 data-[selected]:bg-accent"
              style={{ width: width(segmentTokens(segment)) }}
            />
          )}
        </For>
        <Show when={padding() > 0}>
          <span
            aria-hidden="true"
            class="h-full bg-[repeating-linear-gradient(45deg,var(--rule)_0_2px,transparent_2px_6px)]"
            style={{ width: width(padding()) }}
          />
        </Show>
      </div>
      <div class="num relative h-4 text-xs text-ink-muted" aria-hidden="true">
        <Show when={props.sequence.segments[props.selected]}>
          {(segment) => (
            <span
              class="absolute whitespace-nowrap text-ink"
              style={{ left: width(segment().start) }}
            >
              ↑ {segmentLabel(props.selected)} · {formatExact(segment().start)}
            </span>
          )}
        </Show>
        <span class="absolute right-0">
          {formatExact(props.sequence.length)}
          <Show when={padding() > 0}> · {formatExact(padding())} padding</Show>
        </span>
      </div>
    </div>
  );
}

function SegmentDetail(props: {
  readonly segment: Segment;
  readonly label: string;
  readonly sequence: PackedSequence;
  readonly view: DocumentView;
  readonly onView: (view: DocumentView) => void;
  readonly routeFor: (runs: ReadonlyArray<Segment["runs"][number]>) => string;
  readonly onRun: (runs: ReadonlyArray<Segment["runs"][number]>) => void;
}) {
  return (
    <section aria-labelledby="segment-heading" class="flex flex-col gap-4">
      <header class="flex flex-col gap-1 border-t border-rule pt-3">
        <h2 id="segment-heading" class="num flex flex-wrap items-baseline gap-x-4 text-sm">
          <span class="font-semibold">
            <span class="tracking-wider uppercase">Document</span> {props.segment.docId}
          </span>
          <span class="text-ink-muted">
            segment {props.label} · tokens {formatExact(props.segment.start)}–
            {formatExact(props.segment.end - 1)} ({formatExact(segmentTokens(props.segment))}{" "}
            tokens)
          </span>
        </h2>
        <p class="num text-xs text-ink-muted">
          kept from cluster {props.segment.dedup.clusterId} · mix {props.segment.mix.bucket} ·
          weight {props.segment.mix.weight}
        </p>
      </header>

      <div class="flex items-center gap-3">
        <ToggleGroup
          label="View of the document"
          options={documentViews.map((value) => ({ value, label: viewLabels[value] }))}
          value={props.view}
          onChange={props.onView}
        />
        <span class="text-xs text-ink-muted">keys 1–3 switch views</span>
      </div>

      {Match.value(props.view).pipe(
        Match.when("text", () => (
          <FisheyeText
            text={props.segment.text}
            label={`Text of document ${props.segment.docId}`}
          />
        )),
        Match.when("decisions", () => <Decisions segment={props.segment} />),
        Match.when("source", () => <Source segment={props.segment} />),
        Match.exhaustive,
      )}

      <Panel title="Referenced by">
        <ul class="num flex flex-wrap gap-x-6 gap-y-1 text-sm">
          <li>
            cluster {props.segment.dedup.clusterId} ({formatExact(props.segment.dedup.clusterSize)}{" "}
            {props.segment.dedup.clusterSize === 1 ? "doc" : "docs"})
          </li>
          <li>
            seq {formatExact(props.sequence.index)} in shard {props.sequence.shard}
          </li>
          <li class="flex gap-2">
            runs
            <Show when={props.segment.runs.length > 0} fallback={<span>none recorded</span>}>
              <For each={props.segment.runs}>
                {(run) => (
                  <a
                    href={props.routeFor([run])}
                    class="underline"
                    onClick={(event) => {
                      event.preventDefault();
                      props.onRun([run]);
                    }}
                  >
                    {run}
                  </a>
                )}
              </For>
            </Show>
          </li>
        </ul>
      </Panel>
    </section>
  );
}

function Decisions(props: { readonly segment: Segment }) {
  return (
    <table class="max-w-prose border-collapse text-sm">
      <caption class="sr-only">
        Every pipeline decision about document {props.segment.docId}
      </caption>
      <tbody class="num">
        <tr class="border-b border-rule/50">
          <th scope="row" class="w-28 py-1 pr-4 text-left font-normal text-ink-muted">
            dedup
          </th>
          <td class="py-1">
            cluster {props.segment.dedup.clusterId} ({formatExact(props.segment.dedup.clusterSize)}{" "}
            {props.segment.dedup.clusterSize === 1 ? "doc" : "docs"}), this one kept
          </td>
        </tr>
        <tr class="border-b border-rule/50">
          <th scope="row" class="py-1 pr-4 text-left align-top font-normal text-ink-muted">
            filters
          </th>
          <td class="py-1">
            <Show when={props.segment.filters.length > 0} fallback="none recorded">
              <ul>
                <For each={props.segment.filters}>
                  {(check) => (
                    <li>
                      {check.name} {check.value} (threshold {check.threshold}){" "}
                      <span class={check.passed ? "text-success" : "text-danger"}>
                        {check.passed ? "passed" : "failed"}
                      </span>
                    </li>
                  )}
                </For>
              </ul>
            </Show>
          </td>
        </tr>
        <tr class="border-b border-rule/50">
          <th scope="row" class="py-1 pr-4 text-left font-normal text-ink-muted">
            decontam
          </th>
          <td class="py-1">
            {props.segment.decontam.overlaps === 0
              ? `no ${props.segment.decontam.ngram}-gram overlap with eval sets`
              : `${formatExact(props.segment.decontam.overlaps)} ${props.segment.decontam.ngram}-grams shared with eval sets`}
          </td>
        </tr>
        <tr>
          <th scope="row" class="py-1 pr-4 text-left font-normal text-ink-muted">
            mix
          </th>
          <td class="py-1">
            bucket {props.segment.mix.bucket}, weight {props.segment.mix.weight}
          </td>
        </tr>
      </tbody>
    </table>
  );
}

function Source(props: { readonly segment: Segment }) {
  return (
    <dl class="num grid max-w-prose grid-cols-[7rem_1fr] gap-x-4 gap-y-1 text-sm">
      <dt class="text-ink-muted">file</dt>
      <dd class="break-all">{props.segment.source.path}</dd>
      <dt class="text-ink-muted">byte offset</dt>
      <dd>{formatExact(props.segment.source.offset)}</dd>
      <dt class="text-ink-muted">url</dt>
      <dd class="break-all">
        {props.segment.source.url.length > 0 ? props.segment.source.url : "none"}
      </dd>
    </dl>
  );
}
