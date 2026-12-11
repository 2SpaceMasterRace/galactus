import { Effect, Match, Schema } from "effect";
import type { RunEvent } from "../domain/run-event.ts";
import { Event } from "../schema/generated/events.ts";
import { SchemaMismatch } from "./errors.ts";

const decodeLine = Schema.decodeUnknownEffect(Schema.fromJsonString(Event));

/** Map a decoded wire event onto the domain union; exhaustive over the contract. */
const toRunEvent: (event: Event) => RunEvent = Match.type<Event>().pipe(
  Match.discriminatorsExhaustive("type")({
    run_started: (e): RunEvent => ({
      _tag: "RunStarted",
      seq: e.seq,
      runId: e.run_id,
      at: e.at,
      name: e.name,
      stages: e.stages,
      config: e.config,
    }),
    stage_progress: (e): RunEvent => ({
      _tag: "StageProgressed",
      seq: e.seq,
      runId: e.run_id,
      at: e.at,
      stage: e.stage,
      docsIn: e.docs_in,
      docsOut: e.docs_out,
      elapsed: e.elapsed_ms,
    }),
    stage_finished: (e): RunEvent => ({
      _tag: "StageFinished",
      seq: e.seq,
      runId: e.run_id,
      at: e.at,
      stage: e.stage,
      docsIn: e.docs_in,
      docsOut: e.docs_out,
      elapsed: e.elapsed_ms,
      artifact: e.artifact_id,
    }),
    system_sample: (e): RunEvent => ({
      _tag: "SystemSampled",
      seq: e.seq,
      runId: e.run_id,
      at: e.at,
      cpuPercent: e.cpu_percent,
      rss: e.rss_bytes,
    }),
    run_finished: (e): RunEvent => ({ _tag: "RunFinished", seq: e.seq, runId: e.run_id, at: e.at }),
    run_failed: (e): RunEvent => ({
      _tag: "RunFailed",
      seq: e.seq,
      runId: e.run_id,
      at: e.at,
      message: e.message,
    }),
  }),
);

/** Decode one JSON line (an events.jsonl line or an SSE data field). */
export const decodeEvent = (line: string): Effect.Effect<RunEvent, SchemaMismatch> =>
  decodeLine(line).pipe(
    Effect.map(toRunEvent),
    Effect.mapError((error) => new SchemaMismatch({ detail: error.message })),
  );
