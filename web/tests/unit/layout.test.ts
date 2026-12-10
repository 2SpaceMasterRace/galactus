import fc from "fast-check";
import { describe, expect, it } from "vite-plus/test";
import {
  defaultLayout,
  isViewName,
  movePanel,
  normalizeLayout,
  panelIds,
  toggleHidden,
  togglePinned,
  visiblePanels,
} from "../../src/domain/layout.ts";
import type { PanelLayout, PanelSlot } from "../../src/domain/layout.ts";

const slot: fc.Arbitrary<PanelSlot> = fc.record({
  id: fc.constantFrom(...panelIds),
  hidden: fc.boolean(),
  pinned: fc.boolean(),
});
const layout: fc.Arbitrary<PanelLayout> = fc.array(slot, { maxLength: 12 }).map(normalizeLayout);
const ids = (l: PanelLayout) => l.map((s) => s.id);

describe("panel layouts", () => {
  it("always hold every panel exactly once", () => {
    fc.assert(
      fc.property(fc.array(slot, { maxLength: 12 }), (slots) => {
        expect([...ids(normalizeLayout(slots))].sort()).toEqual([...panelIds].sort());
      }),
    );
    expect(normalizeLayout(defaultLayout)).toEqual(defaultLayout);
  });

  it("keep that invariant through every edit", () => {
    const edit = fc.oneof(
      fc.record({ kind: fc.constant("hide"), id: fc.constantFrom(...panelIds) }),
      fc.record({ kind: fc.constant("pin"), id: fc.constantFrom(...panelIds) }),
      fc.record({
        kind: fc.constant("move"),
        id: fc.constantFrom(...panelIds),
        delta: fc.constantFrom(-1 as const, 1 as const),
      }),
    );
    fc.assert(
      fc.property(layout, fc.array(edit, { maxLength: 20 }), (start, edits) => {
        let current = start;
        for (const e of edits) {
          current =
            e.kind === "hide"
              ? toggleHidden(current, e.id)
              : e.kind === "pin"
                ? togglePinned(current, e.id)
                : movePanel(current, e.id, "delta" in e ? e.delta : 1);
          expect([...ids(current)].sort()).toEqual([...panelIds].sort());
        }
      }),
    );
  });

  it("draws pinned panels first and never draws hidden ones", () => {
    fc.assert(
      fc.property(layout, (l) => {
        const drawn = visiblePanels(l);
        expect(drawn.every((s) => !s.hidden)).toBe(true);
        expect(drawn).toHaveLength(l.filter((s) => !s.hidden).length);
        const firstUnpinned = drawn.findIndex((s) => !s.pinned);
        if (firstUnpinned >= 0)
          expect(drawn.slice(firstUnpinned).every((s) => !s.pinned)).toBe(true);
      }),
    );
  });

  it("moves a panel one drawn place, and moving it back undoes that", () => {
    fc.assert(
      fc.property(
        layout,
        fc.constantFrom(...panelIds),
        fc.constantFrom(-1 as const, 1 as const),
        (l, id, delta) => {
          const before = ids(visiblePanels(l));
          const moved = movePanel(l, id, delta);
          const after = ids(visiblePanels(moved));
          if (moved === l) return;
          const from = before.indexOf(id);
          expect(after.indexOf(id)).toBe(from + delta);
          expect(movePanel(moved, id, delta === 1 ? -1 : 1)).toEqual(l);
        },
      ),
    );
  });

  it("accepts only names that are one safe file name", () => {
    expect(isViewName("debug-memory_v2.1")).toBe(true);
    for (const bad of ["", "../etc", "a/b", ".hidden", "x".repeat(65), "space here"]) {
      expect(isViewName(bad)).toBe(false);
    }
  });
});
