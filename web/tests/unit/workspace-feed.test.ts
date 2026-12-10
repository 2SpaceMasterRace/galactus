import { assert, describe, it } from "@effect/vitest";
import { Effect, Fiber, Layer, Stream } from "effect";
import { TestClock } from "effect/testing";
import type { Seq } from "../../src/domain/ids.ts";
import type { RunEvent } from "../../src/domain/run-event.ts";
import { applyEvent, emptyWorkspace } from "../../src/domain/run.ts";
import { stages } from "../../src/domain/stage.ts";
import { ApiUnavailable, SchemaMismatch } from "../../src/services/errors.ts";
import { EventStream } from "../../src/services/event-stream.ts";
import { workspaceFeed } from "../../src/services/workspace-feed.ts";
import { at, bytes, runId, seq } from "./support/arbitraries.ts";

const id = runId("r-001");
const log: ReadonlyArray<RunEvent> = [
  { _tag: "RunStarted", seq: seq(1), runId: id, at: at(0), name: "synthetic", stages, config: [] },
  ...[2, 3, 4, 5, 6].map((n): RunEvent => ({
    _tag: "SystemSampled",
    seq: seq(n),
    runId: id,
    at: at(n),
    cpuPercent: n,
    rss: bytes(n),
  })),
];

type Connection = (
  after: Seq | undefined,
) => Stream.Stream<RunEvent, ApiUnavailable | SchemaMismatch>;

/** A test EventStream whose nth connection behaves as `connections[n]` does. */
const scripted = (connections: ReadonlyArray<Connection>) => {
  let n = 0;
  return Layer.succeed(EventStream, {
    events: (after) => {
      const connection = connections[Math.min(n, connections.length - 1)];
      n += 1;
      if (connection === undefined) return Stream.empty;
      return connection(after);
    },
  });
};

const from = (after: Seq | undefined) => log.filter((event) => event.seq > (after ?? 0));
const lost = new ApiUnavailable({ url: "http://test/api/events" });

const runFeed = (layer: Layer.Layer<EventStream>, advance: number) =>
  Effect.gen(function* () {
    const fiber = yield* workspaceFeed.pipe(
      Stream.runCollect,
      Effect.provide(layer),
      Effect.forkChild,
    );
    yield* TestClock.adjust(advance);
    return yield* Fiber.join(fiber);
  });

describe("workspaceFeed", () => {
  it.effect("resumes after a dropped connection without losing or repeating events", () =>
    Effect.gen(function* () {
      const snapshots = yield* runFeed(
        scripted([
          // First connection: three events, then the server goes away.
          () => Stream.fromIterable(log.slice(0, 3)).pipe(Stream.concat(Stream.fail(lost))),
          // Second: the server replays from one event earlier than asked.
          (after) =>
            Stream.fromIterable(
              from(after === undefined ? undefined : seq(Math.max(1, after - 1))),
            ),
        ]),
        500,
      );
      const tags = snapshots.map((snapshot) => snapshot.connection._tag);
      assert.deepStrictEqual(tags, [
        "Connecting",
        "Live",
        "Live",
        "Live",
        "Lost",
        "Connecting",
        "Live",
        "Live",
        "Live",
        "Ended",
      ]);
      const expected = log.reduce(applyEvent, emptyWorkspace);
      assert.deepStrictEqual(snapshots.at(-1)?.workspace, expected);
    }),
  );

  it.effect("waits longer after each consecutive failure", () =>
    Effect.gen(function* () {
      const fiber = yield* workspaceFeed.pipe(
        Stream.take(8),
        Stream.runCollect,
        Effect.provide(scripted([() => Stream.fail(lost)])),
        Effect.forkChild,
      );
      // 0.5 s + 1 s + 2 s covers three retries; the fourth Lost appears at once.
      yield* TestClock.adjust(3_500);
      const snapshots = yield* Fiber.join(fiber);
      const retries = snapshots.flatMap((s) =>
        s.connection._tag === "Lost" ? [s.connection.retryAt] : [],
      );
      assert.deepStrictEqual(retries, [500, 500 + 1_000, 1_500 + 2_000, 3_500 + 4_000]);
    }),
  );

  it.effect("stops and says so when the server speaks a different contract", () =>
    Effect.gen(function* () {
      const snapshots = yield* runFeed(
        scripted([() => Stream.fail(new SchemaMismatch({ detail: "missing seq" }))]),
        0,
      );
      const last = snapshots.at(-1)?.connection;
      assert.strictEqual(last?._tag, "Incompatible");
      assert.strictEqual(snapshots.length, 2);
    }),
  );

  it.effect("reconnects instead of skipping a gap", () =>
    Effect.gen(function* () {
      const snapshots = yield* runFeed(
        scripted([
          () => Stream.fromIterable([log[0], log[3]].filter((e) => e !== undefined)),
          (after) => Stream.fromIterable(from(after)),
        ]),
        500,
      );
      const tags = snapshots.map((snapshot) => snapshot.connection._tag);
      assert.deepStrictEqual(tags.slice(0, 4), ["Connecting", "Live", "Lost", "Connecting"]);
      assert.deepStrictEqual(snapshots.at(-1)?.workspace, log.reduce(applyEvent, emptyWorkspace));
    }),
  );
});
