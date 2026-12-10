# Design rules learned in review

Each rule comes from a correction; add one whenever a review fixes taste, so it is not repeated.

1. **Units go in the panel heading, not on the y axis.** A rotated axis label crowded and clipped the tick labels of the memory panel. Panels state the unit in their header aside; axes reserve 72 px for tick labels.
2. **Every number is tabular and short.** Use `.num` and `formatCount`; counts never exceed five characters, so live columns do not change width.
3. **Never remove the focus ring.** The runs filter once had `outline-none`, which left keyboard users with no visible focus. `:focus-visible` draws a 2 px accent outline everywhere; do not override it.
4. **Synthetic data says so on screen.** Replay of a synthetic log shows "synthetic data" in the status line for as long as it plays.
5. **Keyboard actions never animate.** Arrow keys, j/k and 1–3 change the view instantly; the fish-eye focus has no transition because it follows the pointer many times a second.
6. **Tooltips wait once, then open instantly.** The first one waits 400 ms; a neighbour opened within 300 ms of the last one closing opens at once; keyboard focus opens immediately. Tooltips only reveal text that was truncated; they never hold information found nowhere else.
7. **Stepping inside an item replaces history; moving to another item pushes.** Segment, document view and recipe version replace the URL; a new sequence, page or run selection is a new Back step (`historyKey` in `src/domain/route.ts`).
8. **Dense strips are one control, not many tiny ones.** 200 one-token segments made 2 px buttons that failed WCAG 2.5.8. The segment bar is a single slider: click picks the segment under the pointer, arrows step, and the value text names the document.
9. **The visible label starts the accessible name.** "‹ prev" with the name "Previous sequence" failed WCAG 2.5.3; symbols are `aria-hidden` and the name begins with the visible word ("prev sequence").
