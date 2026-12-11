import { Cause, Context, Effect, Layer, Queue, Stream } from "effect";
import type { Duration } from "effect";
import type { Seq } from "../domain/ids.ts";
import type { RunEvent } from "../domain/run-event.ts";
import { ApiUnavailable, SchemaMismatch } from "./errors.ts";
import { decodeEvent } from "./wire-event.ts";

/**
 * The event log of `galactus serve`. `events(after)` yields every event with a
 * seq greater than `after`, then keeps the connection open for new ones. The
 * stream ends only when the source has no more events (a finished replay).
 */
export class EventStream extends Context.Service<
  EventStream,
  {
    readonly events: (
      after: Seq | undefined,
    ) => Stream.Stream<RunEvent, ApiUnavailable | SchemaMismatch>;
  }
>()("galactus/EventStream") {}

/**
 * Live layer: Server-Sent Events from `galactus serve`. The browser's own
 * EventSource retry is turned off by closing on the first error, because only
 * the feed knows the last seq it applied and can resume without duplicates.
 * DRAFT endpoint: `/api/events?after=<seq>` until the Python PRD fixes it.
 */
export const liveEventStream = (baseUrl: string): Layer.Layer<EventStream> =>
  Layer.succeed(EventStream, {
    events: (after) => {
      const url = new URL("/api/events", baseUrl);
      if (after !== undefined) url.searchParams.set("after", String(after));
      return Stream.callback<string, ApiUnavailable>((queue) =>
        Effect.acquireRelease(
          Effect.sync(() => {
            const source = new EventSource(url);
            source.onmessage = (message: MessageEvent<unknown>) => {
              if (typeof message.data === "string") Queue.offerUnsafe(queue, message.data);
            };
            source.onerror = () => {
              source.close();
              Queue.failCauseUnsafe(queue, Cause.fail(new ApiUnavailable({ url: url.href })));
            };
            return source;
          }),
          (source) => Effect.sync(() => source.close()),
        ),
      ).pipe(Stream.mapEffect(decodeEvent));
    },
  });

/**
 * Replay layer: a recorded events.jsonl played back with `pace` between
 * events, so the UI can be built and tested without a backend.
 */
export const replayEventStream = (
  log: string,
  options: { readonly pace: Duration.Input },
): Layer.Layer<EventStream> =>
  Layer.succeed(EventStream, {
    events: (after) =>
      Stream.fromIterable(log.split("\n")).pipe(
        Stream.filter((line) => line.trim().length > 0),
        Stream.mapEffect(decodeEvent),
        Stream.filter((event) => after === undefined || event.seq > after),
        Stream.tap(() => Effect.sleep(options.pace)),
      ),
  });
