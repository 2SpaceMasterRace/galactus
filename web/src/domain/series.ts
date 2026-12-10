/** One measured line: `y[i]` was observed at `x[i]`; `x` is ascending. */
export type Line = { readonly x: ReadonlyArray<number>; readonly y: ReadonlyArray<number> };

/** Several lines on one shared x axis; `null` where a line has no observation. */
export type Aligned = {
  readonly x: ReadonlyArray<number>;
  readonly ys: ReadonlyArray<ReadonlyArray<number | null>>;
};

/**
 * Put lines measured at different times on one x axis, as overlaid charts
 * need. Gaps stay gaps (null) rather than being interpolated, so the chart
 * never shows a value nobody measured. A repeated x keeps the last value.
 */
export const alignLines = (lines: ReadonlyArray<Line>): Aligned => {
  const x = [...new Set(lines.flatMap((line) => line.x))].sort((a, b) => a - b);
  const position = new Map(x.map((value, index) => [value, index]));
  const ys = lines.map((line) => {
    const values: Array<number | null> = x.map(() => null);
    line.x.forEach((at, i) => {
      const index = position.get(at);
      const value = line.y[i];
      if (index !== undefined && value !== undefined) values[index] = value;
    });
    return values;
  });
  return { x, ys };
};
