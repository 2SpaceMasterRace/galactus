import type { ClusterId, DocId, RunId, SequenceIndex, ShardId, Tokens } from "./ids.ts";
import { isSequenceIndex } from "./ids.ts";
import type { SequenceRef } from "./route.ts";

/** One quality filter: the document's score, the recipe's threshold and the outcome. */
type FilterCheck = {
  readonly name: string;
  readonly value: number;
  readonly threshold: number;
  readonly passed: boolean;
};

/** A document inside a packed sequence, with where it came from and every decision about it. */
export type Segment = {
  readonly docId: DocId;
  readonly start: Tokens;
  /** Exclusive. */
  readonly end: Tokens;
  readonly source: { readonly path: string; readonly offset: number; readonly url: string };
  readonly dedup: { readonly clusterId: ClusterId; readonly clusterSize: number };
  readonly filters: ReadonlyArray<FilterCheck>;
  readonly decontam: { readonly ngram: number; readonly overlaps: number };
  readonly mix: { readonly bucket: string; readonly weight: number };
  readonly text: string;
  /** Runs whose output contains this document (backlinks). */
  readonly runs: ReadonlyArray<RunId>;
};

/** One packed training sequence. */
export type PackedSequence = {
  readonly runId: RunId;
  readonly shard: ShardId;
  readonly index: SequenceIndex;
  /** Sequences in the shard. */
  readonly count: number;
  /** Token capacity; whatever the segments leave is padding. */
  readonly length: Tokens;
  readonly segments: ReadonlyArray<Segment>;
};

/**
 * What the contract cannot say in JSON Schema: segments sit inside the
 * sequence, in order, without overlapping, and the index is inside the shard.
 * An empty list means the sequence is well formed.
 */
export const sequenceProblems = (sequence: PackedSequence): ReadonlyArray<string> => {
  const problems: Array<string> = [];
  if (sequence.index >= sequence.count) {
    problems.push(`index ${sequence.index} is outside a shard of ${sequence.count} sequences`);
  }
  let cursor = 0;
  sequence.segments.forEach((segment, i) => {
    // A packed document holds at least one token; an empty segment could not be drawn or picked.
    if (segment.end <= segment.start) problems.push(`segment ${i} holds no tokens`);
    if (segment.start < cursor) problems.push(`segment ${i} overlaps the one before it`);
    if (segment.end > sequence.length) problems.push(`segment ${i} runs past the sequence`);
    cursor = Math.max(cursor, segment.end);
  });
  return problems;
};

export const segmentTokens = (segment: Segment): number => segment.end - segment.start;

/** Tokens after the last segment. */
export const paddingTokens = (sequence: PackedSequence): number =>
  sequence.length - (sequence.segments.at(-1)?.end ?? 0);

/** Share of the sequence's tokens that carry text; the packer's fill rate. */
export const fillShare = (sequence: PackedSequence): number =>
  sequence.length === 0
    ? 0
    : sequence.segments.reduce((sum, segment) => sum + segmentTokens(segment), 0) / sequence.length;

/** Spreadsheet-style letters: A ... Z, AA, AB ...; segment labels in the mockup. */
export const segmentLabel = (index: number): string => {
  let n = index + 1;
  let label = "";
  while (n > 0) {
    const rest = (n - 1) % 26;
    label = String.fromCharCode(65 + rest) + label;
    n = Math.floor((n - 1) / 26);
  }
  return label;
};

/** The neighbouring sequence in the shard, or undefined at either end. */
export const stepSequence = (
  ref: SequenceRef,
  count: number,
  delta: -1 | 1,
): SequenceRef | undefined => {
  const index = ref.index + delta;
  return isSequenceIndex(index) && index < count ? { shard: ref.shard, index } : undefined;
};

/** A segment index kept inside the sequence; 0 for an empty sequence. */
export const clampSegment = (index: number, segments: number): number =>
  Math.max(0, Math.min(segments - 1, Math.trunc(index)));

/**
 * The segment holding token position `token`, or undefined for padding and
 * positions outside the sequence. Segments are sorted and disjoint
 * (sequenceProblems checks that), so a binary search is enough.
 */
export const segmentAt = (sequence: PackedSequence, token: number): number | undefined => {
  let low = 0;
  let high = sequence.segments.length - 1;
  while (low <= high) {
    const mid = (low + high) >> 1;
    const segment = sequence.segments[mid];
    if (segment === undefined) return undefined;
    if (token < segment.start) high = mid - 1;
    else if (token >= segment.end) low = mid + 1;
    else return mid;
  }
  return undefined;
};
