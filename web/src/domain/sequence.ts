import type { Seq } from "./ids.ts";

/**
 * How an incoming event relates to the last one applied. After a reconnect the
 * server replays from the last seq we saw, so overlap is normal and is dropped;
 * a gap means events were lost and the client must resynchronise.
 */
export type Arrival =
  | { readonly _tag: "Next" }
  | { readonly _tag: "Duplicate" }
  | { readonly _tag: "Gap"; readonly missing: number };

/** `lastSeq` is undefined before the first event. */
export const classifyArrival = (lastSeq: Seq | undefined, seq: Seq): Arrival => {
  const expected = (lastSeq ?? 0) + 1;
  if (seq < expected) return { _tag: "Duplicate" };
  if (seq === expected) return { _tag: "Next" };
  return { _tag: "Gap", missing: seq - expected };
};
