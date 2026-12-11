import "./styles/app.css";
import { RegistryProvider } from "@effect/atom-solid";
import { render } from "@solidjs/web";
import { Duration, Effect, Layer } from "effect";
import { KeyValueStore } from "effect/persistence";
import { App } from "./app/app.tsx";
import { liveApiClient } from "./services/api-client.ts";
import { ApiUnavailable } from "./services/errors.ts";
import { liveEventStream, replayEventStream } from "./services/event-stream.ts";
import { liveLineageClient, replayLineageClient } from "./services/lineage-client.ts";
import { browserViewStore, liveViewStore } from "./services/view-store.ts";
import { dataSourceAtom } from "./state/data-source.ts";
import type { DataSource } from "./state/data-source.ts";
import { appRuntime } from "./state/runtime.ts";
import type { AppServices } from "./state/runtime.ts";

// Only bundled in replay builds: Vite drops these globs when MODE is not
// "replay". Lineage fixtures are separate chunks, fetched only when the
// lineage page is first opened.
const eventLogs =
  import.meta.env.MODE === "replay"
    ? import.meta.glob<string>("../tests/fixtures/*/events.jsonl", {
        query: "?raw",
        import: "default",
      })
    : {};
const lineageFixtures =
  import.meta.env.MODE === "replay"
    ? import.meta.glob<string>("../tests/fixtures/*/lineage.json", {
        query: "?raw",
        import: "default",
      })
    : {};

/** Saved views and the current layout persist in this browser's localStorage. */
const browserStorage = KeyValueStore.layerStorage(() => localStorage);

/**
 * Pick the services. `vp dev --mode replay` and `vp build --mode replay`
 * play a committed synthetic fixture; any other mode talks to galactus serve
 * on the page's own origin.
 */
async function chooseServices(): Promise<{
  readonly layer: Layer.Layer<AppServices>;
  readonly source: DataSource;
}> {
  if (import.meta.env.MODE === "replay") {
    // `?fixture=stress` picks another committed fixture; every fixture is synthetic.
    const name = new URLSearchParams(location.search).get("fixture") ?? "synthetic";
    const loadLog = eventLogs[`../tests/fixtures/${name}/events.jsonl`];
    if (loadLog === undefined) throw new Error(`No replay fixture named "${name}"`);
    const log = await loadLog();
    const loadLineage = lineageFixtures[`../tests/fixtures/${name}/lineage.json`];
    // 120 ms per event plays the 236-event log in about half a minute: slow
    // enough to watch counters move, fast enough to reach the end in a demo.
    // `?pace=0` replays at once, for tests that need the final state.
    const pace = Number(new URLSearchParams(location.search).get("pace") ?? 120);
    if (!Number.isFinite(pace) || pace < 0)
      throw new Error("?pace must be a non-negative number of ms");
    const lineageUrl = `fixture ${name}/lineage.json`;
    return {
      layer: Layer.mergeAll(
        replayEventStream(log, { pace }),
        replayLineageClient(() =>
          loadLineage === undefined
            ? Effect.fail(new ApiUnavailable({ url: lineageUrl }))
            : Effect.tryPromise({
                try: loadLineage,
                catch: () => new ApiUnavailable({ url: lineageUrl }),
              }),
        ),
        browserViewStore.pipe(Layer.provide(browserStorage)),
        browserStorage,
      ),
      source: { _tag: "Replay", name, synthetic: true },
    };
  }
  const api = liveApiClient(location.origin);
  return {
    layer: Layer.mergeAll(
      liveEventStream(location.origin),
      liveLineageClient.pipe(Layer.provide(api)),
      liveViewStore.pipe(Layer.provide(api)),
      browserStorage,
    ),
    source: { _tag: "Live", url: location.origin },
  };
}

const root = document.getElementById("root");
if (root === null) throw new Error("index.html has no #root element");
const { layer, source } = await chooseServices();

/**
 * The faces the first screen uses. Rendering before they load lays the page out
 * twice: once in the fallback fonts and again when the web fonts swap in, which
 * costs a dropped frame while the first events arrive. The fonts are bundled,
 * so waiting is short; 300 ms caps it if a font file is ever slow or missing.
 */
const firstScreenFonts = [
  "400 1em 'Inter Variable'",
  "400 1em 'Source Serif 4 Variable'",
  "400 1em 'IBM Plex Mono'",
  "600 1em 'IBM Plex Mono'",
] as const;
await Effect.runPromise(
  Effect.tryPromise(() =>
    Promise.all(firstScreenFonts.map((font) => document.fonts.load(font))),
  ).pipe(
    Effect.timeout(Duration.millis(300)),
    // A font that fails to load falls back to the next family in the stack.
    Effect.ignore,
  ),
);

// Replace the static "starting" header from index.html with the app.
root.replaceChildren();
render(
  () => (
    <RegistryProvider
      initialValues={[
        [appRuntime.layer, layer],
        [dataSourceAtom, source],
      ]}
      // Batch atom notifications to one per animation frame, so a burst of
      // events touches the DOM once per frame instead of once per event.
      scheduleTask={(task) => {
        const frame = requestAnimationFrame(task);
        return () => cancelAnimationFrame(frame);
      }}
    >
      <App />
    </RegistryProvider>
  ),
  root,
);
