import type { Brand } from "./brand.ts";

/** Position in the event stream of `galactus serve`; starts at 1. */
export type Seq = Brand<number, "Seq">;
export type RunId = Brand<string, "RunId">;
export type ArtifactId = Brand<string, "ArtifactId">;
/** Milliseconds since the Unix epoch. */
export type Instant = Brand<number, "Instant">;
/** A number of documents. */
export type Count = Brand<number, "Count">;
export type Bytes = Brand<number, "Bytes">;
/** A duration in milliseconds. */
export type Millis = Brand<number, "Millis">;

const isNatural = (u: unknown): u is number => Number.isSafeInteger(u) && Number(u) >= 0;
const isNonEmpty = (u: unknown): u is string => typeof u === "string" && u.length > 0;

export const isSeq = (u: unknown): u is Seq => isNatural(u) && u >= 1;
export const isRunId = (u: unknown): u is RunId => isNonEmpty(u);
export const isArtifactId = (u: unknown): u is ArtifactId => isNonEmpty(u);
export const isInstant = (u: unknown): u is Instant => isNatural(u);
export const isCount = (u: unknown): u is Count => isNatural(u);
export const isBytes = (u: unknown): u is Bytes => isNatural(u);
export const isMillis = (u: unknown): u is Millis => isNatural(u);

/** Stable document identifier, for example d-3e81. */
export type DocId = Brand<string, "DocId">;
/** Near-duplicate cluster identifier, for example c-20017. */
export type ClusterId = Brand<string, "ClusterId">;
/** Number of a packed output shard; starts at 0. */
export type ShardId = Brand<number, "ShardId">;
/** Position of a packed sequence inside its shard; starts at 0. */
export type SequenceIndex = Brand<number, "SequenceIndex">;
/** A number of tokens, or a token offset inside a sequence. */
export type Tokens = Brand<number, "Tokens">;

export const isDocId = (u: unknown): u is DocId => isNonEmpty(u);
export const isClusterId = (u: unknown): u is ClusterId => isNonEmpty(u);
export const isShardId = (u: unknown): u is ShardId => isNatural(u);
export const isSequenceIndex = (u: unknown): u is SequenceIndex => isNatural(u);
export const isTokens = (u: unknown): u is Tokens => isNatural(u);
