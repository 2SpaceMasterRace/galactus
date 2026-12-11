import { readFileSync } from "node:fs";
import { describe, expect, it } from "vite-plus/test";

// WCAG 2.2 contrast of the design tokens against the paper colour, in both
// themes. Text roles need 4.5:1 (AA, normal text); run colours are used for
// chips and chart lines, which need 3:1 (AA, non-text contrast).

const css = readFileSync(new URL("../../src/styles/tokens.css", import.meta.url), "utf8");
const [light = "", dark = ""] = css.split("@media (prefers-color-scheme: dark)");

const tokens = (block: string): ReadonlyMap<string, string> =>
  new Map(
    [...block.matchAll(/--([a-z0-9-]+):\s*(#[0-9a-f]{6});/g)].map((m) => [m[1] ?? "", m[2] ?? ""]),
  );

const luminance = (hex: string): number => {
  const channel = (i: number) => {
    const c = Number.parseInt(hex.slice(1 + 2 * i, 3 + 2 * i), 16) / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * channel(0) + 0.7152 * channel(1) + 0.0722 * channel(2);
};

const contrast = (a: string, b: string): number => {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return ((hi ?? 0) + 0.05) / ((lo ?? 0) + 0.05);
};

const text = ["ink", "ink-muted", "accent", "danger", "success", "warning"];
const runs = Array.from({ length: 8 }, (_, i) => `run-${i}`);

describe.each([
  ["light", tokens(light)],
  ["dark", tokens(dark)],
])("%s theme", (_, theme) => {
  const paper = theme.get("paper") ?? "";
  const raised = theme.get("paper-raised") ?? "";

  it.each(text)("--%s is readable text on paper and raised paper (4.5:1)", (name) => {
    const colour = theme.get(name) ?? "";
    expect(contrast(colour, paper)).toBeGreaterThanOrEqual(4.5);
    expect(contrast(colour, raised)).toBeGreaterThanOrEqual(4.5);
  });

  it.each(runs)("--%s stands out from paper (3:1)", (name) => {
    expect(contrast(theme.get(name) ?? "", paper)).toBeGreaterThanOrEqual(3);
  });
});
