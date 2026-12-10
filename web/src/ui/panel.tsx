import type { JSX } from "@solidjs/web";

/** A titled region of a page. Titles are uppercase labels, as in the mockups. */
export function Panel(props: {
  readonly title: string;
  readonly aside?: JSX.Element;
  readonly children: JSX.Element;
}) {
  return (
    <section class="border-t border-rule pt-3">
      <header class="mb-2 flex items-baseline justify-between gap-4">
        <h2 class="text-xs font-semibold tracking-wider text-ink-muted uppercase">{props.title}</h2>
        {props.aside}
      </header>
      {props.children}
    </section>
  );
}
