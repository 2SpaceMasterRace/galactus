import type { Instant, Seq } from "./ids.ts";

/** The state of the event stream from `galactus serve`. */
export type Connection =
  | { readonly _tag: "Connecting"; readonly attempt: number; readonly lastSeq: Seq | undefined }
  | { readonly _tag: "Live"; readonly lastSeq: Seq | undefined }
  /** The server is unreachable; the last state stays on screen. */
  | { readonly _tag: "Lost"; readonly lastSeq: Seq | undefined; readonly retryAt: Instant }
  /** The server sent something this UI cannot decode; retrying will not help. */
  | { readonly _tag: "Incompatible"; readonly lastSeq: Seq | undefined; readonly detail: string }
  /** A recorded event log was replayed to the end. */
  | { readonly _tag: "Ended"; readonly lastSeq: Seq | undefined };

/**
 * Delay before reconnect attempt `attempt` (0-based): 0.5 s doubling to a 10 s
 * cap. Short enough that a restarted server is picked up almost at once, long
 * enough that a dead one is not hammered.
 */
export const reconnectDelay = (attempt: number): number => Math.min(10_000, 500 * 2 ** attempt);
