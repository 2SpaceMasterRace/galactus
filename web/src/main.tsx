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
    const { default: log } = await import("../tests/fixtures/synthetic/events.jsonl?raw");
    // 120 ms per event plays the 236-event log in about half a minute: slow
    // enough to watch counters move, fast enough to reach the end in a demo.
    const pace = Number(import.meta.env["VITE_REPLAY_PACE_MS"] ?? 120);
    return {
      layer: replayEventStream(log, { pace }),
      source: { _tag: "Replay", name: "synthetic", synthetic: true },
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
