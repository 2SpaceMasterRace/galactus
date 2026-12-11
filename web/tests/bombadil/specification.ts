// Browser properties checked while Bombadil explores the replay build
// (pnpm run build --mode replay). Each must hold in every state it reaches.

import { always, extract } from "@antithesishq/bombadil";
import type { State } from "@antithesishq/bombadil/browser";

export * from "@antithesishq/bombadil/browser/defaults";

const finishedKept = extract((state: State) =>
  Array.from(state.document.querySelectorAll("tr[data-done='true']"), (row) =>
    Number(row.getAttribute("data-kept")),
  ),
);

/** Funnel counts never increase from one finished stage to the next. */
export const funnelNeverIncreases = always(() =>
  finishedKept.current.every((kept, i, all) => i === 0 || kept <= (all[i - 1] ?? kept)),
);

const pageText = extract((state: State) => state.document.body.innerText);

/** No formatting bug leaks a raw JavaScript value onto the screen. */
export const noBrokenNumbers = always(
  () => !/\b(NaN|undefined|Infinity|null)\b/.test(pageText.current),
);

const statusLine = extract(
  (state: State) => state.document.querySelector("header [role=status]")?.textContent ?? "",
);

/** The top bar always says where the data comes from and whether it is current. */
export const statusIsAlwaysShown = always(() => statusLine.current.trim() !== "");

// Extracted values must be plain JSON, so "no bar on this page" is present: false, not undefined.
const segmentSlider = extract((state: State) => {
  const bar = state.document.querySelector("[role=slider][aria-label='Segment of the sequence']");
  return {
    present: bar !== null,
    now: Number(bar?.getAttribute("aria-valuenow") ?? 0),
    max: Number(bar?.getAttribute("aria-valuemax") ?? 0),
  };
});

/** The selected lineage segment always exists in the sequence shown. */
export const segmentInRange = always(() => {
  const bar = segmentSlider.current;
  return !bar.present || (bar.now >= 0 && bar.now <= bar.max);
});

const configDiffTitle = extract(
  (state: State) =>
    Array.from(state.document.querySelectorAll("h2"), (h) => h.textContent ?? "").find((t) =>
      t.startsWith("Config diff"),
    ) ?? "",
);

/** The config diff never claims more differing keys than the recipes have. */
export const configDiffAddsUp = always(() => {
  const match = /\((\d+) of (\d+) keys differ\)/.exec(configDiffTitle.current);
  return configDiffTitle.current === "" || (match !== null && Number(match[1]) <= Number(match[2]));
});
