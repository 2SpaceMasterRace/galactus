import { Effect, Schema } from "effect";
import { Atom } from "effect/reactivity";
import { defaultLayout, normalizeLayout } from "../domain/layout.ts";
import type { PanelLayout, SavedView } from "../domain/layout.ts";
import { PanelSlot } from "../schema/generated/view.ts";
import { ViewInvalid } from "../services/errors.ts";
import { parseViewFile, ViewStore, viewFileText } from "../services/view-store.ts";
import { appRuntime } from "./runtime.ts";

/** The Overview layout as last arranged, kept in the browser between visits. */
const storedLayoutAtom = Atom.kvs({
  runtime: appRuntime,
  key: "galactus.overview.layout",
  schema: Schema.Array(PanelSlot),
  defaultValue: (): PanelLayout => defaultLayout,
});

/** The Overview layout: read normalised (every panel once), written through to storage. */
export const overviewLayoutAtom = Atom.writable(
  (get): PanelLayout => normalizeLayout(get(storedLayoutAtom)),
  (ctx, layout: PanelLayout) => ctx.set(storedLayoutAtom, normalizeLayout(layout)),
);

/** Bumped after every save, so the list of saved views reloads. */
const viewsVersionAtom = Atom.make(0);

/** Named views saved in .galactus/views/ (live) or in this browser (replay). */
export const savedViewsAtom = appRuntime.atom((get) => {
  get(viewsVersionAtom);
  return ViewStore.use((store) => store.list);
});

/** Save the current layout under a name. */
export const saveViewAtom = appRuntime.fn((name: string, get) =>
  ViewStore.use((store) => store.save({ name, panels: get(overviewLayoutAtom) })).pipe(
    Effect.tap(() => Effect.sync(() => get.set(viewsVersionAtom, get(viewsVersionAtom) + 1))),
  ),
);

/** Read a view file the user picked and apply it; fails with what is wrong with the file. */
export const importViewAtom = appRuntime.fn((file: File, get) =>
  Effect.tryPromise({
    try: () => file.text(),
    catch: () => new ViewInvalid({ detail: `${file.name} could not be read` }),
  }).pipe(
    Effect.flatMap(parseViewFile),
    Effect.tap((view) => Effect.sync(() => get.set(overviewLayoutAtom, view.panels))),
  ),
);

/** The text of a view file, for the Export link. */
export const viewFileTextOf = (view: SavedView): string => viewFileText(view);
