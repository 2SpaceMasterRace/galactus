import { Atom, AsyncResult } from "effect/reactivity";
import type { Connection } from "../domain/connection.ts";
import { emptyWorkspace } from "../domain/run.ts";
import type { Workspace } from "../domain/run.ts";
import { workspaceFeed } from "../services/workspace-feed.ts";
import type { Snapshot } from "../services/workspace-feed.ts";
import { appRuntime } from "./runtime.ts";

const initial: Snapshot = {
  connection: { _tag: "Connecting", attempt: 0, lastSeq: undefined },
  workspace: emptyWorkspace,
};

/** The latest snapshot of the event feed. Kept alive: the shell always shows it. */
export const snapshotAtom = Atom.keepAlive(appRuntime.atom(workspaceFeed));

const latest = Atom.make((get): Snapshot =>
  AsyncResult.getOrElse(get(snapshotAtom), () => initial),
);

export const connectionAtom = Atom.make((get): Connection => get(latest).connection);
export const workspaceAtom = Atom.make((get): Workspace => get(latest).workspace);
