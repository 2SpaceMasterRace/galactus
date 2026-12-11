# Stress event log

`events.jsonl` is **synthetic** worst-case data from `tools/gen-fixture.ts`
(`pnpm gen:fixture`): a 200-character run name, markup and right-to-left text
in names, a run that never reports, ten-billion-document counts with 10-hour
stages, a stage that removes every document, a two-stage recipe, and 60 extra
runs. Open it with `?fixture=stress` in a replay build. No number in it is a
measurement.

`lineage.json` holds worst-case packed sequences: one that is all padding, one
with 200 one-token documents, and one single 6,000-character document with a
very deep source path. All synthetic.
