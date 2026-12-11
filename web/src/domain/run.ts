import { Match, Predicate } from "effect";
import type { Config } from "./config.ts";
import type { ArtifactId, Bytes, Count, Instant, Millis, RunId, Seq } from "./ids.ts";
import type { RunEvent } from "./run-event.ts";
import type { Stage } from "./stage.ts";

type StageCounts = {
  readonly docsIn: Count;
  readonly docsOut: Count;
  readonly elapsed: Millis;
};

/** Progress of one stage: not started, running with cumulative counts, or done with its artifact. */
export type StageState =
  | { readonly _tag: "Pending"; readonly stage: Stage }
  | {
      readonly _tag: "Running";
      readonly stage: Stage;
      readonly counts: StageCounts;
      readonly updatedAt: Instant;
    }
  | {
      readonly _tag: "Done";
      readonly stage: Stage;
      readonly counts: StageCounts;
      readonly artifact: ArtifactId;
    };

type RunStatus =
  | { readonly _tag: "Running" }
  | { readonly _tag: "Succeeded"; readonly at: Instant }
  | { readonly _tag: "Failed"; readonly at: Instant; readonly message: string };

type SystemPoint = {
  readonly at: Instant;
  readonly cpuPercent: number;
  readonly rss: Bytes;
};

/** Documents a stage took in per second, measured between two consecutive reports. */
type ThroughputPoint = {
  readonly at: Instant;
  readonly stage: Stage;
  readonly docsPerSecond: number;
};

export type Run = {
  readonly id: RunId;
  readonly name: string;
  /** The recipe the run was started with. */
  readonly config: Config;
  readonly startedAt: Instant;
  readonly lastEventAt: Instant;
  readonly stages: ReadonlyArray<StageState>;
  readonly status: RunStatus;
  /** Most recent samples, oldest first; capped at `systemHistory`. */
  readonly system: ReadonlyArray<SystemPoint>;
  /** Most recent throughput measurements, oldest first; capped at `systemHistory`. */
  readonly throughput: ReadonlyArray<ThroughputPoint>;
};

/**
 * Samples kept per run for the live panels. At one sample per second this is
 * ten minutes, which is what the overview panels show; older history comes
 * from a query, not from the stream.
 */
const systemHistory = 600;

/** All runs seen on the stream, in the order they started. */
export type Workspace = {
  readonly lastSeq: Seq | undefined;
  readonly runs: ReadonlyArray<Run>;
};

export const emptyWorkspace: Workspace = { lastSeq: undefined, runs: [] };

const updateStage = (
  run: Run,
  stage: Stage,
  f: (state: StageState) => StageState,
): ReadonlyArray<StageState> =>
  run.stages.map((state) => (state.stage === stage ? f(state) : state));

const countsOf = (state: StageState | undefined): StageCounts | undefined =>
  state === undefined || Predicate.isTagged(state, "Pending") ? undefined : state.counts;

/**
 * Append the rate implied by a stage's new cumulative counts. Counts are
 * cumulative, so the rate is the change since the stage's previous report;
 * a report with no elapsed time adds no point instead of an infinite rate.
 */
const recordThroughput = (
  run: Run,
  stage: Stage,
  next: StageCounts,
  at: Instant,
): ReadonlyArray<ThroughputPoint> => {
  const previous = countsOf(run.stages.find((state) => state.stage === stage));
  const docs = next.docsIn - (previous?.docsIn ?? 0);
  const ms = next.elapsed - (previous?.elapsed ?? 0);
  if (ms <= 0 || docs < 0) return run.throughput;
  return [...run.throughput, { at, stage, docsPerSecond: (docs * 1000) / ms }].slice(
    -systemHistory,
  );
};

/** Apply one event to a run. Events for a stage the run did not declare are ignored. */
const applyToRun = (run: Run, event: Exclude<RunEvent, { _tag: "RunStarted" }>): Run => {
  const touched = { ...run, lastEventAt: event.at };
  return Match.value(event).pipe(
    Match.tagsExhaustive({
      StageProgressed: (event): Run => ({
        ...touched,
        throughput: Predicate.isTagged(
          run.stages.find((state) => state.stage === event.stage) ?? { _tag: "Pending" },
          "Done",
        )
          ? run.throughput
          : recordThroughput(run, event.stage, event, event.at),
        stages: updateStage(run, event.stage, (state) =>
          // A late progress event never reopens a finished stage.
          Predicate.isTagged(state, "Done")
            ? state
            : {
                _tag: "Running",
                stage: event.stage,
                updatedAt: event.at,
                counts: { docsIn: event.docsIn, docsOut: event.docsOut, elapsed: event.elapsed },
              },
        ),
      }),
      StageFinished: (event): Run => ({
        ...touched,
        throughput: recordThroughput(run, event.stage, event, event.at),
        stages: updateStage(run, event.stage, () => ({
          _tag: "Done",
          stage: event.stage,
          artifact: event.artifact,
          counts: { docsIn: event.docsIn, docsOut: event.docsOut, elapsed: event.elapsed },
        })),
      }),
      SystemSampled: (event): Run => ({
        ...touched,
        system: [
          ...run.system,
          { at: event.at, cpuPercent: event.cpuPercent, rss: event.rss },
        ].slice(-systemHistory),
      }),
      RunFinished: (event): Run => ({ ...touched, status: { _tag: "Succeeded", at: event.at } }),
      RunFailed: (event): Run => ({
        ...touched,
        status: { _tag: "Failed", at: event.at, message: event.message },
      }),
    }),
  );
};

const startRun = (event: Extract<RunEvent, { _tag: "RunStarted" }>): Run => ({
  id: event.runId,
  name: event.name,
  config: event.config,
  startedAt: event.at,
  lastEventAt: event.at,
  stages: event.stages.map((stage) => ({ _tag: "Pending", stage })),
  status: { _tag: "Running" },
  system: [],
  throughput: [],
});

/**
 * Fold one event into the workspace. The caller has already dropped
 * duplicates with `classifyArrival`; events for unknown runs are ignored
 * because the run list is refetched on resynchronisation.
 */
export const applyEvent = (workspace: Workspace, event: RunEvent): Workspace => {
  const lastSeq = event.seq;
  if (Predicate.isTagged(event, "RunStarted")) {
    if (workspace.runs.some((run) => run.id === event.runId)) return { ...workspace, lastSeq };
    return { lastSeq, runs: [...workspace.runs, startRun(event)] };
  }
  return {
    lastSeq,
    runs: workspace.runs.map((run) => (run.id === event.runId ? applyToRun(run, event) : run)),
  };
};

export const findRun = (workspace: Workspace, id: RunId): Run | undefined =>
  workspace.runs.find((run) => run.id === id);

/**
 * Time the run's events cover. Measured from event timestamps rather than the
 * browser clock, so a replayed or paused log reads the same as it did live.
 */
export const runElapsed = (run: Run): number => run.lastEventAt - run.startedAt;

/** The order runs started in; the key for run colours. */
export const runOrder = (workspace: Workspace): ReadonlyArray<RunId> =>
  workspace.runs.map((run) => run.id);
