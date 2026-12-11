/** A run's colour as a small square. `slot` indexes --run-0 ... --run-7 in tokens.css. */
export function ColorChip(props: { readonly slot: number; readonly label: string }) {
  return (
    <span
      role="img"
      aria-label={props.label}
      class="inline-block size-2.5 shrink-0 rounded-[2px]"
      style={{ "background-color": `var(--run-${props.slot})` }}
    />
  );
}
