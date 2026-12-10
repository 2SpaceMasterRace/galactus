import { For, Show } from "solid-js";
import { alignConfigs, formatConfigCell, rowDiffers } from "../../domain/config.ts";
import type { Run } from "../../domain/run.ts";
import { ColorChip } from "../../ui/color-chip.tsx";
import { Panel } from "../../ui/panel.tsx";
import { Tooltip } from "../../ui/tooltip.tsx";

/** Values longer than this are cut in the table; the tooltip shows them whole. */
const cellLimit = 24;

/** Only the recipe keys whose values differ, one column per run in its colour. */
export function ConfigDiff(props: {
  readonly runs: ReadonlyArray<Run>;
  readonly slot: (run: Run) => number;
}) {
  const rows = () => alignConfigs(props.runs.map((run) => run.config));
  const differing = () => rows().filter(rowDiffers);
  return (
    <Panel
      title={`Config diff (${differing().length} of ${rows().length} keys differ)`}
      aside={<span class="text-xs text-ink-muted">only the keys that differ</span>}
    >
      <Show
        when={differing().length > 0}
        fallback={
          <p class="max-w-prose font-serif text-sm text-ink-muted">
            {rows().length === 0
              ? "None of these runs reported a recipe."
              : "These runs used the same recipe; any difference in their results comes from elsewhere (the input, the machine or chance)."}
          </p>
        }
      >
        <div class="overflow-x-auto">
          <table class="num border-collapse text-sm">
            <caption class="sr-only">Recipe settings that differ between the selected runs</caption>
            <thead>
              <tr class="text-left text-xs text-ink-muted">
                <th scope="col" class="pr-6 pb-1 font-normal">
                  key
                </th>
                <For each={props.runs}>
                  {(run) => (
                    <th scope="col" class="pr-6 pb-1 font-normal">
                      <span class="flex items-center gap-1.5">
                        <ColorChip slot={props.slot(run)} label={`colour of ${run.id}`} />
                        {run.id}
                      </span>
                    </th>
                  )}
                </For>
              </tr>
            </thead>
            <tbody>
              <For each={differing()} keyed={(row) => row.key}>
                {(row) => (
                  <tr class="border-t border-rule/50">
                    <th scope="row" class="max-w-[28ch] py-1 pr-6 text-left font-normal break-all">
                      {row().key}
                    </th>
                    <For each={row().cells}>
                      {(cell) => {
                        const text = formatConfigCell(cell);
                        return (
                          <td class="py-1 pr-6 whitespace-nowrap">
                            <Show when={text.length > cellLimit} fallback={text}>
                              <Tooltip content={text}>{`${text.slice(0, cellLimit - 1)}…`}</Tooltip>
                            </Show>
                          </td>
                        );
                      }}
                    </For>
                  </tr>
                )}
              </For>
            </tbody>
          </table>
        </div>
      </Show>
    </Panel>
  );
}
