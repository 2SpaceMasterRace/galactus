import fc from "fast-check";
import { describe, expect, it } from "vite-plus/test";
import { fisheyeScale, splitPassages, textureScale } from "../../src/ui/fisheye.ts";
import {
  segmentAt,
  clampSegment,
  fillShare,
  paddingTokens,
  segmentLabel,
  segmentTokens,
  sequenceProblems,
  stepSequence,
} from "../../src/domain/lineage.ts";
import type { PackedSequence, Segment } from "../../src/domain/lineage.ts";
import { clusterId, docId, runId, sequenceIndex, shardId, tokens } from "./support/arbitraries.ts";

const segmentOf = (start: number, end: number): Segment => ({
  docId: docId(`d-${start}`),
  start: tokens(start),
  end: tokens(end),
  source: { path: "synthetic.jsonl", offset: 0, url: "" },
  dedup: { clusterId: clusterId("c-1"), clusterSize: 1 },
  filters: [],
  decontam: { ngram: 13, overlaps: 0 },
  mix: { bucket: "web", weight: 1 },
  text: "",
  runs: [],
});

/** Well-formed sequences: cut points sorted inside [0, length]. */
const sequence: fc.Arbitrary<PackedSequence> = fc
  .record({
    length: fc.integer({ min: 1, max: 10_000 }),
    cuts: fc.array(fc.double({ min: 0, max: 1, noNaN: true }), { maxLength: 12 }),
    count: fc.integer({ min: 1, max: 100 }),
  })
  .chain(({ length, cuts, count }) =>
    fc.integer({ min: 0, max: count - 1 }).map((index) => {
      // Distinct cut points, so every segment holds at least one token.
      const points = [...new Set(cuts.map((c) => Math.floor(c * length)))].sort((a, b) => a - b);
      const segments: Array<Segment> = [];
      for (let i = 0; i + 1 < points.length; i += 2) {
        segments.push(segmentOf(points[i] ?? 0, points[i + 1] ?? 0));
      }
      return {
        runId: runId("r-1"),
        shard: shardId(0),
        index: sequenceIndex(index),
        count,
        length: tokens(length),
        segments,
      };
    }),
  );

describe("packed sequences", () => {
  it("accepts every well-formed sequence and accounts for every token", () => {
    fc.assert(
      fc.property(sequence, (s) => {
        expect(sequenceProblems(s)).toEqual([]);
        const used = s.segments.reduce((sum, seg) => sum + segmentTokens(seg), 0);
        expect(fillShare(s)).toBeCloseTo(used / s.length, 10);
        expect(fillShare(s)).toBeGreaterThanOrEqual(0);
        expect(fillShare(s)).toBeLessThanOrEqual(1);
        expect(paddingTokens(s)).toBeGreaterThanOrEqual(0);
      }),
    );
  });

  it("rejects overlaps, empty or reversed segments, overruns and out-of-shard indices", () => {
    const base = {
      runId: runId("r-1"),
      shard: shardId(0),
      index: sequenceIndex(0),
      count: 1,
      length: tokens(100),
    };
    expect(sequenceProblems({ ...base, segments: [segmentOf(0, 50), segmentOf(40, 60)] })).toEqual([
      "segment 1 overlaps the one before it",
    ]);
    expect(sequenceProblems({ ...base, segments: [segmentOf(10, 5)] })).toEqual([
      "segment 0 holds no tokens",
    ]);
    expect(sequenceProblems({ ...base, segments: [segmentOf(7, 7)] })).toEqual([
      "segment 0 holds no tokens",
    ]);
    expect(sequenceProblems({ ...base, segments: [segmentOf(90, 101)] })).toEqual([
      "segment 0 runs past the sequence",
    ]);
    expect(sequenceProblems({ ...base, index: sequenceIndex(1), segments: [] })).toEqual([
      "index 1 is outside a shard of 1 sequences",
    ]);
  });

  it("steps through the shard without leaving it", () => {
    fc.assert(
      fc.property(fc.integer({ min: 1, max: 50 }), fc.nat(60), (count, raw) => {
        const index = raw % count;
        const ref = { shard: shardId(3), index: sequenceIndex(index) };
        const next = stepSequence(ref, count, 1);
        const previous = stepSequence(ref, count, -1);
        expect(next === undefined).toBe(index === count - 1);
        expect(previous === undefined).toBe(index === 0);
        if (next !== undefined) expect(stepSequence(next, count, -1)).toEqual(ref);
      }),
    );
  });

  it("labels segments A..Z, then AA, AB, all distinct", () => {
    expect([0, 1, 25, 26, 27, 701, 702].map(segmentLabel)).toEqual([
      "A",
      "B",
      "Z",
      "AA",
      "AB",
      "ZZ",
      "AAA",
    ]);
    const labels = Array.from({ length: 1000 }, (_, i) => segmentLabel(i));
    expect(new Set(labels).size).toBe(1000);
  });

  it("finds the segment under every token and none in padding or outside", () => {
    fc.assert(
      fc.property(sequence, (packed) => {
        packed.segments.forEach((segment, index) => {
          for (const token of new Set([
            segment.start,
            (segment.start + segment.end) >> 1,
            segment.end - 1,
          ])) {
            expect(segmentAt(packed, token)).toBe(index);
          }
        });
        const used = packed.segments.at(-1)?.end ?? 0;
        expect(segmentAt(packed, -1)).toBeUndefined();
        expect(segmentAt(packed, packed.length)).toBeUndefined();
        if (used < packed.length) expect(segmentAt(packed, used)).toBeUndefined();
      }),
    );
  });

  it("clamps a segment index into the sequence", () => {
    expect(clampSegment(5, 3)).toBe(2);
    expect(clampSegment(-1, 3)).toBe(0);
    expect(clampSegment(4, 0)).toBe(0);
  });
});

describe("fish-eye text", () => {
  it("loses and reorders nothing when splitting into passages", () => {
    fc.assert(
      fc.property(
        fc.string({ unit: fc.constantFrom("a", " ", ".", "!", "?", "\n", "é", "x") }),
        (text) => {
          const passages = splitPassages(text);
          expect(passages.join("")).toBe(text);
          expect(passages.every((p) => p.length > 0)).toBe(true);
        },
      ),
    );
  });

  it("is full size at the focus and shrinks monotonically to the texture", () => {
    expect(fisheyeScale(0)).toBe(1);
    fc.assert(
      fc.property(fc.nat(1000), (d) => {
        expect(fisheyeScale(d + 1)).toBeLessThanOrEqual(fisheyeScale(d));
        expect(fisheyeScale(d)).toBeGreaterThanOrEqual(textureScale);
        expect(fisheyeScale(-d)).toBe(fisheyeScale(d));
      }),
    );
  });
});
