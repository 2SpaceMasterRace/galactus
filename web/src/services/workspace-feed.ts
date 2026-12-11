import { Clock, Effect, Match, Queue, Stream } from "effect";
import { reconnectDelay } from "../domain/connection.ts";
import type { Connection } from "../domain/connection.ts";
import { isInstant } from "../domain/ids.ts";
import type { RunEvent } from "../domain/run-event.ts";
import { applyEvent, emptyWorkspace } from "../domain/run.ts";
import type { Workspace } from "../domain/run.ts";
import { classifyArrival } from "../domain/sequence.ts";
import { SequenceGap } from "./errors.ts";
import { EventStream } from "./event-stream.ts";

export type Snapshot = { readonly connection: Connection; readonly workspace: Workspace };

/** Why one connection attempt stopped. */
type Outcome =
  | { readonly _tag: "Ended" }
  | { readonly _tag: "Retry" }
  | { readonly _tag: "Incompatible"; readonly detail: string };

/**
 * The workspace as it changes: connects, applies each new event exactly once,
 * and on any failure keeps the last workspace on screen, waits, and resumes
 * from the last applied seq. Duplicates from the overlap are dropped; a gap
 * forces a reconnect so the server replays what was missed.
 */
export const workspaceFeed: Stream.Stream<Snapshot, never, EventStream> = Stream.callback<
  Snapshot,
  never,
  EventStream
>((queue) =>
  Effect.gen(function* () {
    const source = yield* EventStream;
    let workspace = emptyWorkspace;
    let attempt = 0;
    const emit = (connection: Connection) => Queue.offerUnsafe(queue, { connection, workspace });

    const apply = (event: RunEvent): Effect.Effect<void, SequenceGap> =>
      Match.value(classifyArrival(workspace.lastSeq, event.seq)).pipe(
        Match.tagsExhaustive({
          Duplicate: () => Effect.void,
          Gap: (gap) => Effect.fail(new SequenceGap({ missing: gap.missing })),
          Next: () =>
            Effect.sync(() => {
              workspace = applyEvent(workspace, event);
              attempt = 0;
              emit({ _tag: "Live", lastSeq: workspace.lastSeq });
            }),
        }),
      );

    while (true) {
      emit({ _tag: "Connecting", attempt, lastSeq: workspace.lastSeq });
      const outcome: Outcome = yield* source.events(workspace.lastSeq).pipe(
        Stream.runForEach(apply),
        Effect.as<Outcome>({ _tag: "Ended" }),
        Effect.catchTags({
          SchemaMismatch: (error) =>
            Effect.succeed<Outcome>({ _tag: "Incompatible", detail: error.message }),
          ApiUnavailable: () => Effect.succeed<Outcome>({ _tag: "Retry" }),
          SequenceGap: () => Effect.succeed<Outcome>({ _tag: "Retry" }),
        }),
      );
      const stop = yield* Match.value(outcome).pipe(
        Match.tagsExhaustive({
          Ended: () =>
            Effect.sync(() => {
              emit({ _tag: "Ended", lastSeq: workspace.lastSeq });
              return true;
            }),
          Incompatible: ({ detail }) =>
            Effect.sync(() => {
              emit({ _tag: "Incompatible", lastSeq: workspace.lastSeq, detail });
              return true;
            }),
          Retry: () =>
            Effect.gen(function* () {
              const delay = reconnectDelay(attempt);
              const retryAt = (yield* Clock.currentTimeMillis) + delay;
              if (!isInstant(retryAt)) return yield* Effect.die("the clock went before 1970");
              emit({ _tag: "Lost", lastSeq: workspace.lastSeq, retryAt });
              yield* Effect.sleep(delay);
              attempt += 1;
              return false;
            }),
        }),
      );
      if (stop) {
        // Close the stream so consumers see it complete instead of waiting forever.
        Queue.endUnsafe(queue);
        return;
      }
    }
  }),
);
