import fc from "fast-check";
import { Match } from "effect";
import { describe, expect, it } from "vite-plus/test";
import {
  alignConfigs,
  configChanges,
  diffConfigs,
  formatConfigCell,
  formatConfigValue,
} from "../../src/domain/config.ts";
import type { Config, ConfigChange, ConfigEntry } from "../../src/domain/config.ts";

// A small key space so generated configs share keys often.
const key = fc.constantFrom("dedup.threshold", "filters.min_words", "seed", "tokenizer.vocab_size");
const value = fc.oneof(
  fc.string({ maxLength: 4 }),
  fc.double({ noNaN: true, noDefaultInfinity: true }),
  fc.boolean(),
  fc.integer({ min: -3, max: 3 }),
);
const config: fc.Arbitrary<Config> = fc
  .uniqueArray(fc.record({ key, value }), { selector: (entry) => entry.key, maxLength: 4 })
  .map((entries) => [...entries].sort((a, b) => (a.key < b.key ? -1 : a.key > b.key ? 1 : 0)));

/** Replay a change list onto a config, as a user would edit the recipe. */
const applyChanges = (before: Config, changes: ReadonlyArray<ConfigChange>): Config => {
  const out = new Map(before.map((entry) => [entry.key, entry.value]));
  for (const change of changes) {
    Match.value(change).pipe(
      Match.tagsExhaustive({
        Added: ({ key, value }) => out.set(key, value),
        Removed: ({ key }) => out.delete(key),
        Changed: ({ key, to }) => out.set(key, to),
      }),
    );
  }
  return [...out]
    .map(([key, value]): ConfigEntry => ({ key, value }))
    .sort((a, b) => (a.key < b.key ? -1 : a.key > b.key ? 1 : 0));
};

describe("config diff", () => {
  it("keeps exactly the keys whose values are not all equal", () => {
    fc.assert(
      fc.property(fc.array(config, { minLength: 1, maxLength: 4 }), (configs) => {
        const all = alignConfigs(configs);
        const diff = diffConfigs(configs);
        for (const row of all) {
          const shown = row.cells.map(formatConfigCell);
          const differs = new Set(row.cells.map((cell) => JSON.stringify(cell))).size > 1;
          expect(diff.some((d) => d.key === row.key)).toBe(differs);
          expect(shown).toHaveLength(configs.length);
        }
      }),
    );
  });

  it("is empty for one run and for identical runs", () => {
    fc.assert(
      fc.property(config, (c) => {
        expect(diffConfigs([c])).toEqual([]);
        expect(diffConfigs([c, c, c])).toEqual([]);
      }),
    );
  });

  it("lists changes that turn the old recipe into the new one", () => {
    fc.assert(
      fc.property(config, config, (before, after) => {
        const changes = configChanges(before, after);
        expect(applyChanges(before, changes)).toEqual(after);
        // Nothing unchanged is reported.
        expect(changes.length).toBe(diffConfigs([before, after]).length);
      }),
    );
  });

  it("spells values as a recipe file would", () => {
    expect(formatConfigValue("en")).toBe('"en"');
    expect(formatConfigValue(0.8)).toBe("0.8");
    expect(formatConfigValue(false)).toBe("false");
    expect(formatConfigCell({ _tag: "Absent" })).toBe("(not set)");
  });
});
