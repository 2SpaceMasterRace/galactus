import { createEffect, onCleanup } from "solid-js";
import uPlot from "uplot";
import "uplot/dist/uPlot.min.css";

/** uPlot wants fresh mutable arrays: x first, then one array per series. */
const aligned = (
  x: ReadonlyArray<number>,
  y: ReadonlyArray<ReadonlyArray<number | null>>,
): uPlot.AlignedData => [[...x], ...y.map((values) => [...values])];

/**
 * Charts waiting to be built, oldest first. Building a uPlot chart and drawing
 * it the first time costs about 5 ms, so three panels appearing together would
 * spend a whole 16 ms frame; building one per animation frame keeps every
 * frame inside budget, and the panels fill in over three frames (50 ms).
 */
const pending: Array<() => void> = [];
let frame: number | undefined;

const buildNext = () => {
  frame = undefined;
  pending.shift()?.();
  if (pending.length > 0) frame = requestAnimationFrame(buildNext);
};

/** Queue one chart build; returns a cancel function for unmounts that win the race. */
const scheduleBuild = (build: () => void): (() => void) => {
  pending.push(build);
  frame ??= requestAnimationFrame(buildNext);
  return () => {
    const index = pending.indexOf(build);
    if (index >= 0) pending.splice(index, 1);
  };
};

/**
 * Short labels ("21.8k") unless two ticks would read the same, which happens
 * when a series barely moves; then exact values, so the axis never repeats.
 */
const tickLabels = (ticks: ReadonlyArray<number>, format: (value: number) => string) => {
  const short = ticks.map(format);
  return new Set(short).size === short.length
    ? short
    : ticks.map((tick) => tick.toLocaleString("en-US", { maximumFractionDigits: 2 }));
};

export type Series = { readonly label: string; readonly slot: number };

/**
 * Live time series on canvas (uPlot). `x` is seconds since the epoch; each
 * entry of `y` is one series aligned with `x`. Only `setData` runs on updates,
 * so a panel ticking several times a second costs one canvas redraw.
 */
export function TimeSeries(props: {
  readonly title: string;
  readonly series: ReadonlyArray<Series>;
  readonly x: ReadonlyArray<number>;
  readonly y: ReadonlyArray<ReadonlyArray<number | null>>;
  /**
   * "clock": x is seconds since the epoch, shown as wall-clock time.
   * "elapsed": x is seconds since each run started, so runs that ran at
   * different times overlay; `formatX` labels the ticks.
   */
  readonly axis?:
    | { readonly _tag: "Clock" }
    | { readonly _tag: "Elapsed"; readonly formatX: (seconds: number) => string };
  readonly format: (value: number) => string;
  readonly height?: number;
}) {
  let plot: uPlot | undefined;
  // How many series the current chart was built with. uPlot fixes its series at
  // construction, so data with a different count must rebuild, never setData
  // (that read past the end of its series list and crashed when Compare gained a run).
  let builtSeries = "";
  const seriesKey = () => props.series.map((series) => `${series.label}:${series.slot}`).join("|");

  const elapsedFormat = () =>
    props.axis !== undefined && "formatX" in props.axis ? props.axis.formatX : undefined;
  const xAxis = (axis: uPlot.Axis): uPlot.Axis => {
    const format = elapsedFormat();
    return format === undefined ? axis : { ...axis, values: (_, ticks) => ticks.map(format) };
  };

  const create = (element: HTMLElement, width: number) => {
    // Read the tokens from one style object: each fresh getComputedStyle call
    // while the page is still being built forces another style recalculation.
    const tokens = getComputedStyle(document.documentElement);
    const css = (name: string) => tokens.getPropertyValue(name).trim();
    const axis = { stroke: css("--ink-muted"), grid: { stroke: css("--rule"), width: 1 } };
    builtSeries = seriesKey();
    return new uPlot(
      {
        width,
        height: props.height ?? 140,
        legend: { show: false },
        cursor: { sync: { key: "galactus-time" } },
        scales: { x: { time: elapsedFormat() === undefined } },
        // The unit lives in the panel heading; a rotated axis label would crowd the ticks.
        axes: [
          xAxis(axis),
          { ...axis, size: 72, values: (_, ticks) => tickLabels(ticks, props.format) },
        ],
        series: [
          {},
          ...props.series.map((series) => ({
            label: series.label,
            stroke: css(`--run-${series.slot}`),
            width: 1.5,
            // Gaps are unmeasured time; do not draw a line across them.
            spanGaps: false,
          })),
        ],
      },
      aligned(props.x, props.y),
      element,
    );
  };

  let rebuild: (() => void) | undefined;

  const mount = (element: HTMLElement) => {
    // The chart is built in the first resize callback, which runs after layout
    // with the width already measured. Building it during render would read
    // clientWidth and force a synchronous layout of the half-built page, and
    // the observer's first callback would then redraw the chart a second time.
    let width = 0;
    let cancelBuild: (() => void) | undefined;
    const resize = new ResizeObserver((entries) => {
      const next = Math.floor(entries[0]?.contentRect.width ?? 0);
      // Height is fixed, so only a new width needs a redraw.
      if (next === width || next === 0) return;
      width = next;
      if (plot !== undefined) plot.setSize({ width, height: props.height ?? 140 });
      else
        cancelBuild ??= scheduleBuild(() => {
          // Built with the latest width, which may have changed while queued.
          plot = create(element, width);
        });
    });
    resize.observe(element);
    rebuild = () => {
      if (plot === undefined) return;
      plot.destroy();
      plot = create(element, width);
    };
    onCleanup(() => {
      rebuild = undefined;
      cancelBuild?.();
      resize.disconnect();
      plot?.destroy();
      plot = undefined;
    });
  };

  createEffect(
    () => ({ key: seriesKey(), data: aligned(props.x, props.y) }),
    ({ key, data }) => {
      if (plot === undefined) return;
      // A different set of runs is a different chart; the same runs only get new data.
      if (key === builtSeries) plot.setData(data);
      else rebuild?.();
    },
  );

  // Reserve the chart's height so the page does not shift when it is built.
  return (
    <figure
      ref={mount}
      aria-label={props.title}
      class="w-full"
      style={{ "min-height": `${props.height ?? 140}px` }}
    />
  );
}
