import { ToggleGroup as KToggleGroup } from "@kobalte/core/toggle-group";
import { For } from "solid-js";

const sizes = { sm: "px-2 py-0.5 text-xs", md: "px-3 py-1 text-sm" } as const;

/**
 * Pick exactly one of a few options, for example which view of an item to show.
 * Kobalte supplies roving focus with the arrow keys and the pressed state;
 * pressing the selected option again keeps it selected, so there is never no view.
 */
export function ToggleGroup<V extends string>(props: {
  readonly label: string;
  readonly options: ReadonlyArray<{ readonly value: V; readonly label: string }>;
  readonly value: V;
  readonly onChange: (value: V) => void;
  readonly size?: keyof typeof sizes;
}) {
  const choose = (value: string | null) => {
    const option = props.options.find((candidate) => candidate.value === value);
    if (option !== undefined) props.onChange(option.value);
  };
  return (
    <KToggleGroup
      aria-label={props.label}
      value={props.value}
      onChange={choose}
      class="inline-flex rounded-sm border border-rule"
    >
      <For each={props.options} keyed={(option) => option.value}>
        {(option) => (
          <KToggleGroup.Item
            value={option().value}
            class={`font-sans text-ink-muted not-first:border-l not-first:border-rule data-[pressed]:bg-ink data-[pressed]:text-paper ${sizes[props.size ?? "sm"]}`}
          >
            {option().label}
          </KToggleGroup.Item>
        )}
      </For>
    </KToggleGroup>
  );
}
