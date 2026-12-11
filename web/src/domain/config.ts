import { Match, Predicate } from "effect";

/** One recipe setting; nested recipe sections arrive flattened into dotted keys. */
export type ConfigValue = string | number | boolean;
export type ConfigEntry = { readonly key: string; readonly value: ConfigValue };
/** A run's recipe, sorted by key, each key once (the contract guarantees both). */
export type Config = ReadonlyArray<ConfigEntry>;

/** A setting's value in one run, or absent when that run's recipe has no such key. */
export type ConfigCell =
  | { readonly _tag: "Set"; readonly value: ConfigValue }
  | { readonly _tag: "Absent" };

/** One key across several runs, in the order the runs were given. */
export type ConfigRow = { readonly key: string; readonly cells: ReadonlyArray<ConfigCell> };

const cellOf = (config: Config, key: string): ConfigCell => {
  const entry = config.find((candidate) => candidate.key === key);
  return entry === undefined ? { _tag: "Absent" } : { _tag: "Set", value: entry.value };
};

const sameCell = (a: ConfigCell, b: ConfigCell): boolean =>
  Match.value(a).pipe(
    Match.tagsExhaustive({
      Absent: () => Predicate.isTagged(b, "Absent"),
      Set: (left) =>
        Match.value(b).pipe(
          Match.tagsExhaustive({
            Absent: () => false,
            // Values come from JSON: finite numbers only, and no -0 to tell apart.
            Set: (right) => left.value === right.value,
          }),
        ),
    }),
  );

/** Every key any of the configs sets, sorted. */
const allKeys = (configs: ReadonlyArray<Config>): ReadonlyArray<string> =>
  [...new Set(configs.flatMap((config) => config.map((entry) => entry.key)))].sort();

/** All keys with each run's value, sorted by key. */
export const alignConfigs = (configs: ReadonlyArray<Config>): ReadonlyArray<ConfigRow> =>
  allKeys(configs).map((key) => ({ key, cells: configs.map((config) => cellOf(config, key)) }));

/** Whether a row holds at least two different values (absent counts as a value). */
export const rowDiffers = (row: ConfigRow): boolean => {
  const [first, ...rest] = row.cells;
  return first !== undefined && rest.some((cell) => !sameCell(first, cell));
};

/** Only the keys whose values differ between the runs: the config diff. */
export const diffConfigs = (configs: ReadonlyArray<Config>): ReadonlyArray<ConfigRow> =>
  alignConfigs(configs).filter(rowDiffers);

/** How a recipe changed from one version to the next. */
export type ConfigChange =
  | { readonly _tag: "Added"; readonly key: string; readonly value: ConfigValue }
  | { readonly _tag: "Removed"; readonly key: string; readonly value: ConfigValue }
  | {
      readonly _tag: "Changed";
      readonly key: string;
      readonly from: ConfigValue;
      readonly to: ConfigValue;
    };

/** The edits that turn `before` into `after`, sorted by key. */
export const configChanges = (before: Config, after: Config): ReadonlyArray<ConfigChange> =>
  diffConfigs([before, after]).flatMap((row): ReadonlyArray<ConfigChange> => {
    const [from, to] = row.cells;
    if (from === undefined || to === undefined) return [];
    return Match.value(from).pipe(
      Match.tagsExhaustive({
        Absent: () =>
          Match.value(to).pipe(
            Match.tagsExhaustive({
              Absent: (): ReadonlyArray<ConfigChange> => [],
              Set: ({ value }): ReadonlyArray<ConfigChange> => [
                { _tag: "Added", key: row.key, value },
              ],
            }),
          ),
        Set: (old) =>
          Match.value(to).pipe(
            Match.tagsExhaustive({
              Absent: (): ReadonlyArray<ConfigChange> => [
                { _tag: "Removed", key: row.key, value: old.value },
              ],
              Set: ({ value }): ReadonlyArray<ConfigChange> => [
                { _tag: "Changed", key: row.key, from: old.value, to: value },
              ],
            }),
          ),
      }),
    );
  });

/** A value as a recipe file would spell it: strings quoted, numbers and booleans bare. */
export const formatConfigValue = (value: ConfigValue): string =>
  Match.value(value).pipe(
    Match.when(Match.string, (text) => JSON.stringify(text)),
    Match.orElse((other) => String(other)),
  );

export const formatConfigCell = (cell: ConfigCell): string =>
  Match.value(cell).pipe(
    Match.tagsExhaustive({
      Absent: () => "(not set)",
      Set: ({ value }) => formatConfigValue(value),
    }),
  );
