/**
 * A horizontal bar whose length is `value` in [0, 1]. Width is the only thing
 * that changes, so updates are a single style write. Colour is never the only
 * signal: callers print the number next to it.
 */
export function Meter(props: {
  readonly value: number;
  readonly label: string;
  readonly tone?: "accent" | "muted";
  /** Use categorical palette colour --run-N instead of the tone; for bars that stand for one series. */
  readonly colorSlot?: number;
}) {
  const clamped = () => Math.max(0, Math.min(1, props.value));
  return (
    <div
      role="meter"
      aria-label={props.label}
      aria-valuemin={0}
      aria-valuemax={1}
      aria-valuenow={clamped()}
      class="h-3 w-full bg-rule/50"
    >
      <div
        class={props.tone === "muted" ? "h-full bg-ink-muted/60" : "h-full bg-accent"}
        // Grows on change; 180 ms ease-out, interrupted by the next update.
        style={{
          width: `${clamped() * 100}%`,
          transition: "width 180ms ease-out",
          ...(props.colorSlot === undefined
            ? {}
            : { "background-color": `var(--run-${props.colorSlot})` }),
        }}
      />
    </div>
  );
}
