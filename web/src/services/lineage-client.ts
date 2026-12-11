import { Context, Effect, Layer, Schema } from "effect";
import type { PackedSequence as Sequence } from "../domain/lineage.ts";
import { sequenceProblems } from "../domain/lineage.ts";
import type { SequenceRef } from "../domain/route.ts";
import { PackedSequence } from "../schema/generated/lineage.ts";
import { ApiClient } from "./api-client.ts";
import type { ApiUnavailable } from "./errors.ts";
import { NotFound, SchemaMismatch } from "./errors.ts";

type LineageError = ApiUnavailable | NotFound | SchemaMismatch;

/** Packed sequences and the lineage of every document in them. */
export class LineageClient extends Context.Service<
  LineageClient,
  { readonly sequence: (ref: SequenceRef) => Effect.Effect<Sequence, LineageError> }
>()("galactus/LineageClient") {}

/** Wire to domain, then the invariants the JSON Schema cannot state. */
const toSequence = (wire: PackedSequence): Effect.Effect<Sequence, SchemaMismatch> => {
  const sequence: Sequence = {
    runId: wire.run_id,
    shard: wire.shard,
    index: wire.index,
    count: wire.sequence_count,
    length: wire.length,
    segments: wire.segments.map((segment) => ({
      docId: segment.doc_id,
      start: segment.start,
      end: segment.end,
      source: segment.source,
      dedup: { clusterId: segment.dedup.cluster_id, clusterSize: segment.dedup.cluster_size },
      filters: segment.filters,
      decontam: segment.decontam,
      mix: segment.mix,
      text: segment.text,
      runs: segment.runs,
    })),
  };
  const problems = sequenceProblems(sequence);
  return problems.length === 0
    ? Effect.succeed(sequence)
    : Effect.fail(new SchemaMismatch({ detail: problems.join("; ") }));
};

const pathOf = (ref: SequenceRef) => `/api/lineage/shards/${ref.shard}/sequences/${ref.index}`;

/** Live layer. DRAFT endpoint until the Python PRD fixes it. */
export const liveLineageClient: Layer.Layer<LineageClient, never, ApiClient> = Layer.effect(
  LineageClient,
  Effect.gen(function* () {
    const api = yield* ApiClient;
    return LineageClient.of({
      sequence: (ref) => api.getJson(pathOf(ref), PackedSequence).pipe(Effect.flatMap(toSequence)),
    });
  }),
);

/**
 * Replay layer: serves recorded responses (a JSON array of PackedSequence)
 * as if galactus serve answered them. `load` is called once, on first use,
 * so the fixture is only downloaded when the lineage page is opened.
 */
export const replayLineageClient = (
  load: () => Effect.Effect<string, ApiUnavailable>,
): Layer.Layer<LineageClient> =>
  Layer.effect(
    LineageClient,
    Effect.gen(function* () {
      const all = yield* Effect.cached(
        load().pipe(
          Effect.flatMap((text) =>
            Schema.decodeEffect(Schema.fromJsonString(Schema.Array(PackedSequence)))(text).pipe(
              Effect.mapError((error) => new SchemaMismatch({ detail: error.message })),
            ),
          ),
        ),
      );
      return LineageClient.of({
        sequence: (ref) =>
          all.pipe(
            Effect.flatMap((sequences): Effect.Effect<Sequence, LineageError> => {
              const wire = sequences.find((s) => s.shard === ref.shard && s.index === ref.index);
              return wire === undefined
                ? Effect.fail(new NotFound({ url: pathOf(ref) }))
                : toSequence(wire);
            }),
          ),
      });
    }),
  );
