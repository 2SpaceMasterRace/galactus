import { useAtom, useAtomValue } from "@effect/atom-solid";
import { Match } from "effect";
import { For, Show } from "solid-js";
import { configChanges, formatConfigValue } from "../../domain/config.ts";
import type { ConfigChange } from "../../domain/config.ts";
import { formatDuration } from "../../domain/format.ts";
import { runColorSlot } from "../../domain/palette.ts";
import { runElapsed, runOrder } from "../../domain/run.ts";
import type { Run } from "../../domain/run.ts";
import { routeAtom } from "../../state/route.ts";
import { workspaceAtom } from "../../state/workspace.ts";
import { Button } from "../../ui/button.tsx";
import { ColorChip } from "../../ui/color-chip.tsx";
import { Panel } from "../../ui/panel.tsx";
import { Slider } from "../../ui/slider.tsx";

/**
 * Runs are versions of one recipe. The scrubber steps through them in the
 * order they started and shows what changed from the version before, so a
 * change in results can be traced to the edit that caused it.
 */
export function RecipeHistory() {
  const workspace = useAtomValue(() => workspaceAtom);
  const [route, setRoute] = useAtom(() => routeAtom);
  const versions = () => workspace().runs;
  const selected = () => {
    const version = Match.value(route()).pipe(
      Match.discriminator("page")("compare", (r) => r.version),
      Match.orElse(() => undefined),
    );
    const index = versions().findIndex((run) => run.id === version);
    return index >= 0 ? index : versions().length - 1;
  };
  const current = () => versions()[selected()];
  const previous = () => versions()[selected() - 1];
  const choose = (index: number) => {
    const run = versions()[index];
    if (run !== undefined) setRoute({ runs: route().runs, page: "compare", version: run.id });
  };
  const slot = (run: Run) => runColorSlot(runOrder(workspace()), run.id);

  return (
    <Panel
      title="Recipe history"
      aside={<span class="text-xs text-ink-muted">every run is a version</span>}
    >
      <Show
        when={current()}
        fallback={<p class="font-serif text-sm text-ink-muted">No runs yet.</p>}
      >
        {(run) => (
          <div class="flex flex-col gap-3">
            <Show
              when={versions().length > 1}
              fallback={
                <p class="max-w-prose font-serif text-sm text-ink-muted">
                  Only one version so far. Start another run with an edited recipe to see what
                  changed between them.
                </p>
              }
            >
              <div class="max-w-md">
                <Slider
                  label="Version"
                  min={0}
                  max={versions().length - 1}
                  value={selected()}
                  onChange={choose}
                  describe={(index) =>
                    `${versions()[index]?.id ?? ""}, version ${index + 1} of ${versions().length}`
                  }
                />
              </div>
            </Show>
            <p class="num flex flex-wrap items-center gap-x-3 text-sm">
              <ColorChip slot={slot(run())} label={`colour of ${run().id}`} />
              <span class="font-semibold">{run().id}</span>
              <span class="max-w-[40ch] truncate text-ink-muted">{run().name}</span>
              <span class="text-ink-muted">{statusOf(run())}</span>
            </p>
            <Show
              when={previous()}
              fallback={
                <p class="font-serif text-sm text-ink-muted">
                  The first version: {run().config.length} settings, nothing to compare against.
                </p>
              }
            >
              {(before) => (
                <>
                  <ChangeList
                    changes={configChanges(before().config, run().config)}
                    from={before().id}
                  />
                  <div>
                    <Button
                      size="sm"
                      onClick={() =>
                        setRoute({
                          runs: [before().id, run().id],
                          page: "compare",
                          version: run().id,
                        })
                      }
                    >
                      Compare {before().id} and {run().id} below
                    </Button>
                  </div>
                </>
              )}
            </Show>
          </div>
        )}
      </Show>
    </Panel>
  );
}

function ChangeList(props: {
  readonly changes: ReadonlyArray<ConfigChange>;
  readonly from: string;
}) {
  return (
    <Show
      when={props.changes.length > 0}
      fallback={
        <p class="font-serif text-sm text-ink-muted">
          Same recipe as {props.from}: no setting changed.
        </p>
      }
    >
      <ul class="num text-sm" aria-label={`Changes since ${props.from}`}>
        <For each={props.changes}>
          {(change) => (
            <li class="break-all">
              {Match.value(change).pipe(
                Match.tagsExhaustive({
                  Changed: (c) => (
                    <>
                      <span class="text-ink-muted">changed</span> {c.key}{" "}
                      {formatConfigValue(c.from)} → <strong>{formatConfigValue(c.to)}</strong>
                    </>
                  ),
                  Added: (c) => (
                    <>
                      <span class="text-ink-muted">added</span> {c.key} ={" "}
                      <strong>{formatConfigValue(c.value)}</strong>
                    </>
                  ),
                  Removed: (c) => (
                    <>
                      <span class="text-ink-muted">removed</span> {c.key} (was{" "}
                      {formatConfigValue(c.value)})
                    </>
                  ),
                }),
              )}
            </li>
          )}
        </For>
      </ul>
    </Show>
  );
}

const statusOf = (run: Run) =>
  Match.value(run.status).pipe(
    Match.tagsExhaustive({
      Running: () => `running ${formatDuration(runElapsed(run))}`,
      Succeeded: () => `done ${formatDuration(runElapsed(run))}`,
      Failed: () => `failed after ${formatDuration(runElapsed(run))}`,
    }),
  );
