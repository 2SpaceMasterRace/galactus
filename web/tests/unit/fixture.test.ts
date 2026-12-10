import { readFileSync } from "node:fs";
import { describe, expect, it } from "vite-plus/test";
import { Effect } from "effect";
import type { Seq } from "../../src/domain/ids.ts";
import { funnelOf } from "../../src/domain/funnel.ts";
import { applyEvent, emptyWorkspace } from "../../src/domain/run.ts";
import { classifyArrival } from "../../src/domain/sequence.ts";
import { decodeEvent } from "../../src/services/wire-event.ts";

const read = (name: string) =>
  readFileSync(new URL(`../fixtures/${name}/events.jsonl`, import.meta.url), "utf8")
    .split("\n")
    .filter((line) => line.length > 0);

describe.each(["synthetic", "stress"])("%s fixture", (name) => {
  const lines = read(name);
  const events = lines.map((line) => Effect.runSync(decodeEvent(line)));

  it("decodes every line against the contract in schemas/", () => {
    expect(events).toHaveLength(lines.length);
  });

  it("is a gap-free log in seq order", () => {
    let last: Seq | undefined;
    for (const event of events) {
      expect(classifyArrival(last, event.seq)._tag).toBe("Next");
      last = event.seq;
    }
  });

  it("keeps finished funnels non-increasing", () => {
    const workspace = events.reduce(applyEvent, emptyWorkspace);
    if (name === "synthetic") {
      expect(workspace.runs.map((run) => run.status._tag)).toEqual([
        "Succeeded",
        "Failed",
        "Running",
      ]);
    }
    for (const run of workspace.runs) {
      const kept = funnelOf(run).flatMap((row) =>
        row._tag === "Measured" && row.done ? [row.kept] : [],
      );
      for (let i = 1; i < kept.length; i++) expect(kept[i]).toBeLessThanOrEqual(kept[i - 1] ?? 0);
    }
  });
});

describe("contract decoding", () => {
  it("rejects events that break the contract", () => {
    const bad = [
      '{"seq":0,"at":1,"type":"run_finished","run_id":"r-1"}',
      '{"seq":1,"at":1,"type":"run_finished","run_id":""}',
      '{"seq":1,"at":1,"type":"stage_progress","run_id":"r-1","stage":"bogus","docs_in":1,"docs_out":1,"elapsed_ms":1}',
      '{"seq":1,"at":1,"type":"stage_progress","run_id":"r-1","stage":"dedup","docs_in":-1,"docs_out":1,"elapsed_ms":1}',
      '{"seq":1.5,"at":1,"type":"run_finished","run_id":"r-1"}',
      '{"seq":1,"at":1,"type":"something_new","run_id":"r-1"}',
      "not json",
    ];
    for (const line of bad) {
      const exit = Effect.runSyncExit(decodeEvent(line));
      expect(exit._tag, line).toBe("Failure");
    }
  });
});
