import { Context, Effect, Layer, Option, Schema } from "effect";
import { KeyValueStore } from "effect/persistence";
import type { SavedView as View } from "../domain/layout.ts";
import { isViewName, normalizeLayout } from "../domain/layout.ts";
import { SavedView } from "../schema/generated/view.ts";
import { ApiClient } from "./api-client.ts";
import type { ApiUnavailable } from "./errors.ts";
import { SchemaMismatch, StorageUnavailable, ViewInvalid } from "./errors.ts";

type StoreError = ApiUnavailable | SchemaMismatch | StorageUnavailable;

/** Named panel layouts. Live: files in .galactus/views/ through galactus serve. */
export class ViewStore extends Context.Service<
  ViewStore,
  {
    readonly list: Effect.Effect<ReadonlyArray<View>, StoreError>;
    /** Create or replace the view with this name. */
    readonly save: (view: View) => Effect.Effect<void, StoreError>;
  }
>()("galactus/ViewStore") {}

const toView = (wire: SavedView): Effect.Effect<View, ViewInvalid> =>
  isViewName(wire.name)
    ? Effect.succeed({ name: wire.name, panels: normalizeLayout(wire.panels) })
    : Effect.fail(
        new ViewInvalid({ detail: `"${wire.name}" is not a safe file name for .galactus/views/` }),
      );

const toWire = (view: View): SavedView => ({
  name: view.name,
  page: "overview",
  panels: view.panels,
});

const decodeFile = Schema.decodeUnknownEffect(Schema.fromJsonString(SavedView));
const encodeFile = Schema.encodeSync(Schema.fromJsonString(SavedView));

/** Read a view file a user picked: the same JSON that lives in .galactus/views/. */
export const parseViewFile = (text: string): Effect.Effect<View, ViewInvalid> =>
  decodeFile(text).pipe(
    Effect.mapError((error) => new ViewInvalid({ detail: error.message })),
    Effect.flatMap(toView),
  );

/** The file contents for a view, as `parseViewFile` reads them back. */
export const viewFileText = (view: View): string => encodeFile(toWire(view));

/** Live layer. DRAFT endpoints: GET /api/views and PUT /api/views/<name>. */
export const liveViewStore: Layer.Layer<ViewStore, never, ApiClient> = Layer.effect(
  ViewStore,
  Effect.gen(function* () {
    const api = yield* ApiClient;
    return ViewStore.of({
      list: api.getJson("/api/views", Schema.Array(SavedView)).pipe(
        Effect.catchTag("NotFound", () => Effect.succeed([])),
        // A file the server holds that this UI cannot use is skipped, not fatal.
        Effect.flatMap((views) =>
          Effect.forEach(views, (wire) => toView(wire).pipe(Effect.option)),
        ),
        Effect.map((views) => views.flatMap(Option.toArray)),
      ),
      save: (view) =>
        api.putJson(`/api/views/${encodeURIComponent(view.name)}`, SavedView, toWire(view)),
    });
  }),
);

const storageKey = "galactus.views";
const StoredViews = Schema.fromJsonString(Schema.Array(SavedView));

/**
 * Browser layer for replay builds, where no galactus serve can write files:
 * the views live in the browser's storage, and Export writes the same file.
 */
export const browserViewStore: Layer.Layer<ViewStore, never, KeyValueStore.KeyValueStore> =
  Layer.effect(
    ViewStore,
    Effect.gen(function* () {
      const store = yield* KeyValueStore.KeyValueStore;
      const unavailable = (error: { readonly message: string }) =>
        new StorageUnavailable({ detail: error.message });
      const read = store.get(storageKey).pipe(
        Effect.mapError(unavailable),
        Effect.flatMap((text) =>
          text === undefined
            ? Effect.succeed<ReadonlyArray<SavedView>>([])
            : Schema.decodeEffect(StoredViews)(text).pipe(
                // Corrupt storage (an old format, a manual edit) starts over instead of failing forever.
                Effect.orElseSucceed((): ReadonlyArray<SavedView> => []),
              ),
        ),
      );
      return ViewStore.of({
        list: read.pipe(
          Effect.flatMap((views) =>
            Effect.forEach(views, (wire) => toView(wire).pipe(Effect.option)),
          ),
          Effect.map((views) => views.flatMap(Option.toArray)),
        ),
        save: (view) =>
          read.pipe(
            Effect.map((views) => [...views.filter((v) => v.name !== view.name), toWire(view)]),
            Effect.flatMap((views) =>
              Schema.encodeEffect(StoredViews)(views).pipe(
                Effect.mapError((error) => new SchemaMismatch({ detail: error.message })),
              ),
            ),
            Effect.flatMap((text) =>
              store.set(storageKey, text).pipe(Effect.mapError(unavailable)),
            ),
          ),
      });
    }),
  );
