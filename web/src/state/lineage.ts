import { Effect, Match, Random } from "effect";
import { Atom } from "effect/reactivity";
import { isSequenceIndex, isShardId } from "../domain/ids.ts";
import type { SequenceRef } from "../domain/route.ts";
import { LineageClient } from "../services/lineage-client.ts";
import { appRuntime } from "./runtime.ts";
import { routeAtom } from "./route.ts";

/** Opening the lineage page with nothing selected shows the first sequence of shard 0. */
const firstSequence = (): SequenceRef | undefined => {
  const shard = 0;
  const index = 0;
  return isShardId(shard) && isSequenceIndex(index) ? { shard, index } : undefined;
};

/** The sequence the URL names, as "shard/index": a string, so equal refs do not refetch. */
const sequenceKeyAtom = Atom.make((get): string | undefined =>
  Match.value(get(routeAtom)).pipe(
    Match.discriminator("page")("lineage", (route) => {
      const ref = route.sequence ?? firstSequence();
      return ref === undefined ? undefined : `${ref.shard}/${ref.index}`;
    }),
    Match.orElse(() => undefined),
  ),
);

const refOf = (key: string): SequenceRef | undefined => {
  const [shard, index] = key.split("/").map(Number);
  return isShardId(shard) && isSequenceIndex(index) ? { shard, index } : undefined;
};

/**
 * The packed sequence on screen, fetched when the URL names a new one. Moving
 * between segments or views changes the URL but not the key, so it does not
 * refetch; the previous sequence stays on screen while the next one loads.
 */
export const sequenceAtom = appRuntime.atom((get) => {
  const key = get(sequenceKeyAtom);
  const ref = key === undefined ? undefined : refOf(key);
  if (ref === undefined) return Effect.die("the lineage page has no sequence to show");
  return LineageClient.use((client) => client.sequence(ref));
});

/** Jump to a uniformly random other sequence of the shard on screen (itself if it is alone). */
export const randomSequenceAtom = Atom.fn(
  (input: { readonly ref: SequenceRef; readonly count: number }, get) =>
    Effect.gen(function* () {
      const others = input.count - 1;
      const pick = others < 1 ? input.ref.index : yield* Random.nextIntBetween(0, others - 1);
      // Skip over the current sequence so "random" always moves when it can.
      const index = others >= 1 && pick >= input.ref.index ? pick + 1 : pick;
      if (!isSequenceIndex(index)) return;
      const route = get(routeAtom);
      get.set(routeAtom, {
        runs: route.runs,
        page: "lineage",
        sequence: { shard: input.ref.shard, index },
        segment: 0,
        view: Match.value(route).pipe(
          Match.discriminator("page")("lineage", (r) => r.view),
          Match.orElse(() => "text" as const),
        ),
      });
    }),
);
