# Design rules learned in review

Each rule comes from a correction; add one whenever a review fixes taste, so it is not repeated.

1. **Units go in the panel heading, not on the y axis.** A rotated axis label crowded and clipped the tick labels of the memory panel. Panels state the unit in their header aside; axes reserve 72 px for tick labels.
2. **Every number is tabular and short.** Use `.num` and `formatCount`; counts never exceed five characters, so live columns do not change width.
3. **Never remove the focus ring.** The runs filter once had `outline-none`, which left keyboard users with no visible focus. `:focus-visible` draws a 2 px accent outline everywhere; do not override it.
4. **Synthetic data says so on screen.** Replay of a synthetic log shows "synthetic data" in the status line for as long as it plays.
