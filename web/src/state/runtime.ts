import { Layer, Stream } from "effect";
import { Atom } from "effect/reactivity";
import { EventStream } from "../services/event-stream.ts";

/**
 * Placeholder until main.tsx seeds `appRuntime.layer` with the live or replay
 * layer. Reaching it is a wiring bug, so it dies instead of failing.
 */
const unwired: Layer.Layer<EventStream> = Layer.succeed(EventStream, {
  events: () => Stream.die("EventStream layer not provided: seed appRuntime.layer in main.tsx"),
});

/** The services every atom in state/ runs with. */
export const appRuntime = Atom.runtime(unwired);
