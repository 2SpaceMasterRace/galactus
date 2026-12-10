import { createEffect, onCleanup } from "solid-js";
import uPlot from "uplot";
import "uplot/dist/uPlot.min.css";

/** uPlot wants fresh mutable arrays: x first, then one array per series. */
const aligned = (
  x: ReadonlyArray<number>,
  y: ReadonlyArray<ReadonlyArray<number>>,
): uPlot.AlignedData => [[...x], ...y.map((values) => [...values])];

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
  readonly y: ReadonlyArray<ReadonlyArray<number>>;
  readonly format: (value: number) => string;
  readonly height?: number;
}) {
  let plot: uPlot | undefined;
  const css = (name: string) =>
    getComputedStyle(document.documentElement).getPropertyValue(name).trim();

  const mount = (element: HTMLElement) => {
    const axis = { stroke: css("--ink-muted"), grid: { stroke: css("--rule"), width: 1 } };
    plot = new uPlot(
      {
        width: element.clientWidth || 480,
        height: props.height ?? 140,
        legend: { show: false },
        cursor: { sync: { key: "galactus-time" } },
        scales: { x: { time: true } },
        // The unit lives in the panel heading; a rotated axis label would crowd the ticks.
        axes: [axis, { ...axis, size: 72, values: (_, ticks) => ticks.map(props.format) }],
        series: [
          {},
          ...props.series.map((series) => ({
            label: series.label,
            stroke: css(`--run-${series.slot}`),
            width: 1.5,
          })),
        ],
      },
      aligned(props.x, props.y),
      element,
    );
    const resize = new ResizeObserver(() => {
      plot?.setSize({ width: element.clientWidth, height: props.height ?? 140 });
    });
    resize.observe(element);
    onCleanup(() => {
      resize.disconnect();
      plot?.destroy();
      plot = undefined;
    });
  };

  createEffect(
    () => aligned(props.x, props.y),
    (data) => plot?.setData(data),
  );

  return <figure ref={mount} aria-label={props.title} class="w-full" />;
}
