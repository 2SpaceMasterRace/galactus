import type { Config } from "./config.ts";
import type { ArtifactId, Bytes, Count, Instant, Millis, RunId, Seq } from "./ids.ts";
import type { Stage } from "./stage.ts";

/**
 * What happened in a run, in the app's own terms. services/ maps the decoded
 * wire events onto this union with an exhaustive match, so a new wire variant
 * fails type checking there instead of being silently ignored here.
 */
export type RunEvent =
  | {
      readonly _tag: "RunStarted";
      readonly seq: Seq;
      readonly runId: RunId;
      readonly at: Instant;
      readonly name: string;
      readonly stages: ReadonlyArray<Stage>;
      readonly config: Config;
    }
  | {
      readonly _tag: "StageProgressed";
      readonly seq: Seq;
      readonly runId: RunId;
      readonly at: Instant;
      readonly stage: Stage;
      readonly docsIn: Count;
      readonly docsOut: Count;
      readonly elapsed: Millis;
    }
  | {
      readonly _tag: "StageFinished";
      readonly seq: Seq;
      readonly runId: RunId;
      readonly at: Instant;
      readonly stage: Stage;
      readonly docsIn: Count;
      readonly docsOut: Count;
      readonly elapsed: Millis;
      readonly artifact: ArtifactId;
    }
  | {
      readonly _tag: "SystemSampled";
      readonly seq: Seq;
      readonly runId: RunId;
      readonly at: Instant;
      readonly cpuPercent: number;
      readonly rss: Bytes;
    }
  | { readonly _tag: "RunFinished"; readonly seq: Seq; readonly runId: RunId; readonly at: Instant }
  | {
      readonly _tag: "RunFailed";
      readonly seq: Seq;
      readonly runId: RunId;
      readonly at: Instant;
      readonly message: string;
    };
