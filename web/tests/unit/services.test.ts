import { readFileSync } from "node:fs";
import { assert, describe, it } from "@effect/vitest";
import { Effect, Exit, Fiber, Layer, Schema } from "effect";
import { HttpClient, HttpClientError, HttpClientResponse } from "effect/http";
import { KeyValueStore } from "effect/persistence";
import { TestClock } from "effect/testing";
import fc from "fast-check";
import { defaultLayout, panelIds } from "../../src/domain/layout.ts";
import type { SavedView } from "../../src/domain/layout.ts";
import { ApiClient, makeApiClient } from "../../src/services/api-client.ts";
import { ApiUnavailable } from "../../src/services/errors.ts";
import { PackedSequence } from "../../src/schema/generated/lineage.ts";
import { LineageClient, replayLineageClient } from "../../src/services/lineage-client.ts";
import {
  browserViewStore,
  parseViewFile,
  viewFileText,
  ViewStore,
} from "../../src/services/view-store.ts";
import { sequenceIndex, shardId } from "./support/arbitraries.ts";

/** A fake server: answers each request with the next scripted reply and counts calls. */
const fakeServer = (replies: ReadonlyArray<"down" | Response>) => {
  const seen: Array<string> = [];
  const client = HttpClient.make((request, url) => {
    const reply = replies[Math.min(seen.length, replies.length - 1)];
    seen.push(`${request.method} ${url.pathname}`);
    return reply === undefined || reply === "down"
      ? Effect.fail(
          new HttpClientError.HttpClientError({
            reason: new HttpClientError.TransportError({ request, description: "down" }),
          }),
        )
      : Effect.succeed(HttpClientResponse.fromWeb(request, reply.clone()));
  });
  const layer = Layer.effect(ApiClient, makeApiClient("http://galactus.test")).pipe(
    Layer.provide(Layer.succeed(HttpClient.HttpClient, client)),
  );
  return { seen, layer };
};

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });

const Numbers = Schema.Array(Schema.Finite);

describe("ApiClient", () => {
  it.effect("decodes a good response once", () => {
    const server = fakeServer([json([1, 2, 3])]);
    return Effect.gen(function* () {
      const api = yield* ApiClient;
      assert.deepStrictEqual(yield* api.getJson("/api/x", Numbers), [1, 2, 3]);
      assert.deepStrictEqual(server.seen, ["GET /api/x"]);
    }).pipe(Effect.provide(server.layer));
  });

  it.effect("rides out a restart: retries an unreachable server with backoff", () => {
    const server = fakeServer(["down", "down", json([7])]);
    return Effect.gen(function* () {
      const api = yield* ApiClient;
      const fiber = yield* Effect.forkChild(api.getJson("/api/x", Numbers));
      // Backoff is 200 ms then 400 ms; nothing is retried before the clock moves.
      yield* TestClock.adjust("199 millis");
      assert.strictEqual(server.seen.length, 1);
      yield* TestClock.adjust("1 millis");
      assert.strictEqual(server.seen.length, 2);
      yield* TestClock.adjust("400 millis");
      assert.deepStrictEqual(yield* Fiber.join(fiber), [7]);
      assert.strictEqual(server.seen.length, 3);
    }).pipe(Effect.provide(server.layer));
  });

  it.effect("gives up after three retries with ApiUnavailable", () => {
    const server = fakeServer(["down"]);
    return Effect.gen(function* () {
      const api = yield* ApiClient;
      const fiber = yield* Effect.forkChild(Effect.flip(api.getJson("/api/x", Numbers)));
      yield* TestClock.adjust("10 seconds");
      const error = yield* Fiber.join(fiber);
      assert.strictEqual(error._tag, "ApiUnavailable");
      assert.strictEqual(server.seen.length, 4);
    }).pipe(Effect.provide(server.layer));
  });

  it.effect("a 404 is NotFound and is not retried", () => {
    const server = fakeServer([json({}, 404)]);
    return Effect.gen(function* () {
      const api = yield* ApiClient;
      const error = yield* Effect.flip(api.getJson("/api/missing", Numbers));
      assert.strictEqual(error._tag, "NotFound");
      assert.strictEqual(server.seen.length, 1);
    }).pipe(Effect.provide(server.layer));
  });

  it.effect("data of the wrong shape is SchemaMismatch and is not retried", () => {
    const server = fakeServer([json(["not a number"])]);
    return Effect.gen(function* () {
      const api = yield* ApiClient;
      const error = yield* Effect.flip(api.getJson("/api/x", Numbers));
      assert.strictEqual(error._tag, "SchemaMismatch");
      assert.strictEqual(server.seen.length, 1);
    }).pipe(Effect.provide(server.layer));
  });

  it.effect("PUT sends once and maps a server error to ApiUnavailable", () => {
    const server = fakeServer([json({}, 500)]);
    return Effect.gen(function* () {
      const api = yield* ApiClient;
      const error = yield* Effect.flip(api.putJson("/api/views/a", Numbers, [1]));
      assert.strictEqual(error._tag, "ApiUnavailable");
      assert.deepStrictEqual(server.seen, ["PUT /api/views/a"]);
    }).pipe(Effect.provide(server.layer));
  });
});

const fixture = (name: string) =>
  readFileSync(new URL(`../fixtures/${name}/lineage.json`, import.meta.url), "utf8");

describe("replayLineageClient", () => {
  for (const name of ["synthetic", "stress"]) {
    it.effect(`serves every sequence in the ${name} fixture and they pass the invariants`, () => {
      let loads = 0;
      const text = fixture(name);
      const layer = replayLineageClient(() =>
        Effect.sync(() => {
          loads += 1;
          return text;
        }),
      );
      return Effect.gen(function* () {
        const lineage = yield* LineageClient;
        const first = yield* lineage.sequence({ shard: shardId(0), index: sequenceIndex(0) });
        for (let i = 0; i < first.count; i += 1) {
          const sequence = yield* lineage.sequence({ shard: shardId(0), index: sequenceIndex(i) });
          assert.strictEqual(sequence.index, i);
        }
        // The fixture is loaded and decoded once, however many sequences are read.
        assert.strictEqual(loads, 1);
        const missing = yield* Effect.flip(
          lineage.sequence({ shard: shardId(0), index: sequenceIndex(first.count) }),
        );
        assert.strictEqual(missing._tag, "NotFound");
      }).pipe(Effect.provide(layer));
    });
  }

  it.effect("a sequence whose segments overlap is a SchemaMismatch, not a page", () => {
    const [first] = Schema.decodeSync(Schema.fromJsonString(Schema.Array(PackedSequence)))(
      fixture("synthetic"),
    );
    assert.isDefined(first);
    // The second segment now starts at token 0, on top of the first.
    const broken = {
      ...first,
      segments: first.segments.map((segment, i) => (i === 1 ? { ...segment, start: 0 } : segment)),
    };
    const layer = replayLineageClient(() => Effect.succeed(JSON.stringify([broken])));
    return Effect.gen(function* () {
      const lineage = yield* LineageClient;
      const error = yield* Effect.flip(
        lineage.sequence({ shard: shardId(0), index: sequenceIndex(0) }),
      );
      assert.strictEqual(error._tag, "SchemaMismatch");
    }).pipe(Effect.provide(layer));
  });

  it.effect("a fixture that fails to load surfaces ApiUnavailable", () =>
    Effect.gen(function* () {
      const lineage = yield* LineageClient;
      const error = yield* Effect.flip(
        lineage.sequence({ shard: shardId(0), index: sequenceIndex(0) }),
      );
      assert.strictEqual(error._tag, "ApiUnavailable");
    }).pipe(
      Effect.provide(
        replayLineageClient(() => Effect.fail(new ApiUnavailable({ url: "lineage.json" }))),
      ),
    ),
  );
});

const layoutArb = fc
  .shuffledSubarray([...panelIds], { minLength: panelIds.length })
  .chain((ids) =>
    fc.tuple(
      ...ids.map((id) =>
        fc.record({ id: fc.constant(id), hidden: fc.boolean(), pinned: fc.boolean() }),
      ),
    ),
  );
const viewArb = fc.record({
  name: fc.stringMatching(/^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/),
  panels: layoutArb,
});

describe("view files", () => {
  it("a view survives export and import unchanged", () =>
    fc.assert(
      fc.property(viewArb, (view: SavedView) => {
        const back = Effect.runSync(parseViewFile(viewFileText(view)));
        assert.deepStrictEqual(back, view);
      }),
    ));

  it("rejects names that are not safe file names, and malformed JSON", () => {
    for (const text of [
      JSON.stringify({ name: "../etc", page: "overview", panels: defaultLayout }),
      JSON.stringify({ name: "ok", page: "overview", panels: [{ id: "nope" }] }),
      "{not json",
    ]) {
      const exit = Effect.runSyncExit(parseViewFile(text));
      assert.isTrue(Exit.isFailure(exit), text);
    }
  });
});

describe("browserViewStore", () => {
  const layer = browserViewStore.pipe(Layer.provide(KeyValueStore.layerMemory));
  const view = (name: string, hidden: boolean): SavedView => ({
    name,
    panels: defaultLayout.map((slot) => ({ ...slot, hidden: slot.id === "cpu" ? hidden : false })),
  });

  it.effect("saves, lists and replaces views by name", () =>
    Effect.gen(function* () {
      const store = yield* ViewStore;
      assert.deepStrictEqual(yield* store.list, []);
      yield* store.save(view("a", false));
      yield* store.save(view("b", false));
      yield* store.save(view("a", true));
      const views = yield* store.list;
      assert.deepStrictEqual(
        views.map((v) => v.name),
        ["b", "a"],
      );
      assert.deepStrictEqual(views[1], view("a", true));
    }).pipe(Effect.provide(layer)),
  );

  it.effect("corrupt storage starts over instead of failing forever", () =>
    Effect.gen(function* () {
      const kv = yield* KeyValueStore.KeyValueStore;
      yield* kv.set("galactus.views", "{corrupt");
      const store = yield* ViewStore;
      assert.deepStrictEqual(yield* store.list, []);
      yield* store.save(view("fresh", false));
      assert.strictEqual((yield* store.list).length, 1);
    }).pipe(Effect.provide(Layer.provideMerge(browserViewStore, KeyValueStore.layerMemory))),
  );
});
