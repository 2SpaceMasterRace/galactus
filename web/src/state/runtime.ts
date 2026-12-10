import { Effect, Layer, Stream } from "effect";
import { KeyValueStore } from "effect/persistence";
import { Atom } from "effect/reactivity";
import { EventStream } from "../services/event-stream.ts";
import { LineageClient } from "../services/lineage-client.ts";
import { ViewStore } from "../services/view-store.ts";

/** Every service an atom in state/ may use. */
export type AppServices = EventStream | LineageClient | ViewStore | KeyValueStore.KeyValueStore;

const missing = "layer not provided: seed appRuntime.layer in main.tsx";

/**
 * Placeholder until main.tsx seeds `appRuntime.layer` with the live or replay
 * layers. Reaching it is a wiring bug, so it dies instead of failing.
 */
const unwired: Layer.Layer<AppServices> = Layer.mergeAll(
  Layer.succeed(EventStream, { events: () => Stream.die(`EventStream ${missing}`) }),
  Layer.succeed(LineageClient, { sequence: () => Effect.die(`LineageClient ${missing}`) }),
  Layer.succeed(ViewStore, {
    list: Effect.die(`ViewStore ${missing}`),
    save: () => Effect.die(`ViewStore ${missing}`),
  }),
  KeyValueStore.layerMemory,
);

/** The services every atom in state/ runs with. */
export const appRuntime = Atom.runtime(unwired);
