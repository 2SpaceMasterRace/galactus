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
