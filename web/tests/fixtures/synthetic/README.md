# Synthetic event log

`events.jsonl` is **synthetic**. `tools/gen-fixture.ts` generates it from a toy
model and a fixed seed (`pnpm gen:fixture`). No number in it was measured from a
real pipeline, and none may be quoted as a result.

It exists so the UI can be built and tested before `galactus serve` exists. It
covers a finished run, a run that fails in `filters`, and a run that is still
running when the log ends, with a 79-character name to stress the runs rail.

Replace it with a log recorded by `galactus run` as soon as one exists; keep
this file next to any synthetic log that remains.

`lineage.json` is **synthetic** too: six packed sequences of shard 0 in the
shape of `GET /api/lineage/shards/{shard}/sequences/{index}`
(`schemas/lineage.schema.json`, a draft). The prose was written for the
fixture; document IDs, URLs, scores, cluster sizes and token counts are made
up (tokens are estimated as four characters each).
