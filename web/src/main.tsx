import "./styles/app.css";
import { RegistryProvider } from "@effect/atom-solid";
import { render } from "@solidjs/web";
import type { Layer } from "effect";
import { App } from "./app/app.tsx";
import { liveEventStream, replayEventStream } from "./services/event-stream.ts";
import type { EventStream } from "./services/event-stream.ts";
import { dataSourceAtom } from "./state/data-source.ts";
import type { DataSource } from "./state/data-source.ts";
import { appRuntime } from "./state/runtime.ts";

// Only bundled in replay builds: the glob is inside the MODE check's module graph
// but Vite tree-shakes the loaders when MODE is not "replay".
const fixtures =
  import.meta.env.MODE === "replay"
    ? import.meta.glob<string>("../tests/fixtures/*/events.jsonl", {
        query: "?raw",
        import: "default",
      })
    : {};

/**
 * Pick the event source. `vp dev --mode replay` and `vp build --mode replay`
 * play the committed synthetic log; any other mode talks to galactus serve on
 * the page's own origin.
 */
async function chooseSource(): Promise<{
  readonly layer: Layer.Layer<EventStream>;
  readonly source: DataSource;
}> {
  if (import.meta.env.MODE === "replay") {
    // `?fixture=stress` picks another committed log; every fixture is synthetic.
    const name = new URLSearchParams(location.search).get("fixture") ?? "synthetic";
    const load = fixtures[`../tests/fixtures/${name}/events.jsonl`];
    if (load === undefined) throw new Error(`No replay fixture named "${name}"`);
    const log = await load();
    // 120 ms per event plays the 236-event log in about half a minute: slow
    // enough to watch counters move, fast enough to reach the end in a demo.
    // `?pace=0` replays at once, for tests that need the final state.
    const pace = Number(new URLSearchParams(location.search).get("pace") ?? 120);
    if (!Number.isFinite(pace) || pace < 0)
      throw new Error("?pace must be a non-negative number of ms");
    return {
      layer: replayEventStream(log, { pace }),
      source: { _tag: "Replay", name, synthetic: true },
    };
  }
  return {
    layer: liveEventStream(location.origin),
    source: { _tag: "Live", url: location.origin },
  };
}

const root = document.getElementById("root");
if (root === null) throw new Error("index.html has no #root element");
const { layer, source } = await chooseSource();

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
