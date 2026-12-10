import { useAtom, useAtomValue } from "@effect/atom-solid";
import { Match } from "effect";
import { createMemo, createSignal, For, Show } from "solid-js";
import { formatDuration } from "../domain/format.ts";
import { runColorSlot } from "../domain/palette.ts";
import { runElapsed, runOrder } from "../domain/run.ts";
import type { Run } from "../domain/run.ts";
import { routeAtom } from "../state/route.ts";
import { workspaceAtom } from "../state/workspace.ts";
import { ColorChip } from "../ui/color-chip.tsx";

const statusText = (run: Run) =>
  Match.value(run.status).pipe(
    Match.tagsExhaustive({
      Running: () => `running ${formatDuration(runElapsed(run))}`,
      Succeeded: () => `done ${formatDuration(runElapsed(run))}`,
      Failed: () => `failed ${formatDuration(runElapsed(run))}`,
    }),
  );

const statusTone = (run: Run) =>
  Match.value(run.status).pipe(
    Match.tagsExhaustive({
      Running: () => "text-accent",
      Succeeded: () => "text-ink-muted",
      Failed: () => "text-danger",
    }),
  );

/** Every run, newest first, with its colour, status and a checkbox that selects it in the URL. */
export function RunsRail() {
  const workspace = useAtomValue(() => workspaceAtom);
  const [route, setRoute] = useAtom(() => routeAtom);
  const [filter, setFilter] = createSignal("");
  const order = createMemo(() => runOrder(workspace()));
  const visible = createMemo(() => {
    const needle = filter().trim().toLowerCase();
    return [...workspace().runs]
      .reverse()
      .filter((run) => needle === "" || `${run.id} ${run.name}`.toLowerCase().includes(needle));
  });

  const toggle = (run: Run, selected: boolean) => {
    const runs = route().runs.filter((id) => id !== run.id);
    setRoute({ ...route(), runs: selected ? [...runs, run.id] : runs });
  };

  return (
    <aside aria-label="Runs" class="flex min-h-0 flex-col border-r border-rule">
      <h2 class="px-3 pt-3 pb-1 text-xs font-semibold tracking-wider text-ink-muted uppercase">
        Runs
      </h2>
      <ol class="min-h-0 flex-1 overflow-y-auto">
        <For
          each={visible()}
          keyed={(run) => run.id}
          fallback={
            <li class="px-3 py-2 font-serif text-sm text-ink-muted">
              {workspace().runs.length === 0
                ? "No runs yet. A run appears here as soon as its first event arrives."
                : "No run matches the filter."}
            </li>
          }
        >
          {(run) => {
            const id = `run-${run().id}`;
            return (
              <li class="border-b border-rule/60 px-3 py-2">
                <label for={id} class="flex cursor-pointer items-start gap-2">
                  <input
                    id={id}
                    type="checkbox"
                    class="mt-0.5 accent-[var(--accent)]"
                    checked={route().runs.includes(run().id)}
                    onChange={(event) => toggle(run(), event.currentTarget.checked)}
                  />
                  <ColorChip
                    slot={runColorSlot(order(), run().id)}
                    label={`colour of ${run().id}`}
                  />
                  <span class="min-w-0 flex-1">
                    <span class="num block text-sm">{run().id}</span>
                    <span class="block truncate text-xs" title={run().name}>
                      {run().name}
                    </span>
                    <span class={`num block text-xs ${statusTone(run())}`}>
                      {statusText(run())}
                    </span>
                  </span>
                </label>
              </li>
            );
          }}
        </For>
      </ol>
      <Show when={workspace().runs.length > 0}>
        <input
          type="search"
          aria-label="Filter runs"
          placeholder="filter runs…"
          class="border-t border-rule bg-transparent px-3 py-2 text-sm outline-none focus:bg-paper-raised"
          value={filter()}
          onInput={(event) => setFilter(event.currentTarget.value)}
        />
      </Show>
    </aside>
  );
}
