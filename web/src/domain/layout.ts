/** The panels of the Overview page. */
export const panelIds = ["pipeline", "throughput", "cpu", "memory", "artifacts"] as const;
export type PanelId = (typeof panelIds)[number];

export type PanelSlot = {
  readonly id: PanelId;
  readonly hidden: boolean;
  /** Pinned panels come first, above the rest. */
  readonly pinned: boolean;
};

/** Every panel exactly once, in display order. */
export type PanelLayout = ReadonlyArray<PanelSlot>;

export const defaultLayout: PanelLayout = panelIds.map((id) => ({
  id,
  hidden: false,
  pinned: false,
}));

/**
 * Make any list of slots a layout: the first slot per panel wins, and panels
 * missing from it (a view saved before a panel existed) are appended, shown.
 */
export const normalizeLayout = (slots: ReadonlyArray<PanelSlot>): PanelLayout => {
  const seen = new Set<PanelId>();
  const kept = slots.filter((slot) => {
    if (seen.has(slot.id)) return false;
    seen.add(slot.id);
    return true;
  });
  return [...kept, ...defaultLayout.filter((slot) => !seen.has(slot.id))];
};

/** The panels to draw, pinned ones first, each group in layout order. */
export const visiblePanels = (layout: PanelLayout): ReadonlyArray<PanelSlot> => [
  ...layout.filter((slot) => slot.pinned && !slot.hidden),
  ...layout.filter((slot) => !slot.pinned && !slot.hidden),
];

const update = (layout: PanelLayout, id: PanelId, f: (slot: PanelSlot) => PanelSlot) =>
  layout.map((slot) => (slot.id === id ? f(slot) : slot));

export const toggleHidden = (layout: PanelLayout, id: PanelId): PanelLayout =>
  update(layout, id, (slot) => ({ ...slot, hidden: !slot.hidden }));

export const togglePinned = (layout: PanelLayout, id: PanelId): PanelLayout =>
  update(layout, id, (slot) => ({ ...slot, pinned: !slot.pinned }));

/**
 * Move a panel one place earlier or later among the panels drawn with it
 * (visible and in the same pinned group), skipping hidden ones, so every
 * press visibly moves it. At either end it stays where it is.
 */
export const movePanel = (layout: PanelLayout, id: PanelId, delta: -1 | 1): PanelLayout => {
  const slot = layout.find((candidate) => candidate.id === id);
  if (slot === undefined || slot.hidden) return layout;
  const group = layout.filter((other) => !other.hidden && other.pinned === slot.pinned);
  const neighbour = group[group.indexOf(slot) + delta];
  if (neighbour === undefined) return layout;
  return layout.map((other) =>
    other.id === id ? neighbour : other.id === neighbour.id ? slot : other,
  );
};

/** Names that are safe as one file name in .galactus/views/. */
export const isViewName = (name: string): boolean => /^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/.test(name);

/** A named layout, saved as .galactus/views/<name>.json. */
export type SavedView = { readonly name: string; readonly panels: PanelLayout };
