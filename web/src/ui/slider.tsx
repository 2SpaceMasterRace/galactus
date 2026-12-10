import { Slider as KSlider } from "@kobalte/core/slider";

/**
 * One value on a range, for example a step in a history. Kobalte supplies the
 * slider role, arrow/Home/End/PageUp keys and pointer dragging; `describe`
 * gives the text that assistive technology and the visible label read out.
 */
export function Slider(props: {
  readonly label: string;
  readonly min: number;
  readonly max: number;
  readonly step?: number;
  readonly value: number;
  readonly onChange: (value: number) => void;
  readonly describe: (value: number) => string;
}) {
  return (
    <KSlider
      class="flex w-full flex-col gap-1"
      minValue={props.min}
      maxValue={props.max}
      step={props.step ?? 1}
      value={[props.value]}
      onChange={(values: Array<number>) => {
        const [next] = values;
        if (next !== undefined) props.onChange(next);
      }}
      getValueLabel={(params) => props.describe(params.values[0] ?? props.min)}
    >
      <div class="flex items-baseline justify-between gap-4 font-sans text-xs text-ink-muted">
        <KSlider.Label>{props.label}</KSlider.Label>
        <KSlider.ValueLabel class="num text-ink" />
      </div>
      <KSlider.Track class="relative h-1.5 w-full rounded-full bg-rule">
        <KSlider.Fill class="absolute h-full rounded-full bg-accent" />
        {/* No <KSlider.Input>: it only serves form posts, and a range input inside the
            thumb is an interactive control nested in another (axe nested-interactive). */}
        <KSlider.Thumb
          class="-top-1 block size-3.5 rounded-full border-2 border-accent bg-paper"
          aria-valuetext={props.describe(props.value)}
        />
      </KSlider.Track>
    </KSlider>
  );
}
