import { Tooltip as KTooltip } from "@kobalte/core/tooltip";
import type { JSX } from "@solidjs/web";

/**
 * The first tooltip waits 400 ms so passing the pointer over the page does not
 * flash labels; once one is open, its neighbours open at once for 300 ms after
 * it closes (Emil Kowalski's rule in DESIGN.md). It appears without animation:
 * a tooltip is read many times a day.
 */
const openDelay = 400;
const skipDelay = 300;

/**
 * The full text of a truncated value, on hover and on keyboard focus. The
 * trigger is the text itself, made focusable so keyboard users can read it;
 * wrap text, not buttons or links (they would nest two focus stops).
 */
export function Tooltip(props: { readonly content: string; readonly children: JSX.Element }) {
  return (
    <KTooltip openDelay={openDelay} skipDelayDuration={skipDelay} closeDelay={0}>
      <KTooltip.Trigger as="span" tabindex={0} class="inline-flex min-w-0">
        {props.children}
      </KTooltip.Trigger>
      <KTooltip.Portal>
        <KTooltip.Content class="z-50 max-w-sm rounded-sm border border-rule bg-paper-raised px-2 py-1 font-sans text-xs break-words text-ink shadow-sm">
          {props.content}
        </KTooltip.Content>
      </KTooltip.Portal>
    </KTooltip>
  );
}
