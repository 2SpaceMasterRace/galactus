import { Button as KButton } from "@kobalte/core/button";
import type { JSX } from "@solidjs/web";

const sizes = { sm: "px-2 py-0.5 text-xs", md: "px-3 py-1 text-sm" } as const;
const tones = {
  neutral: "border-rule bg-paper-raised text-ink hover:border-ink-muted",
  accent: "border-accent bg-accent text-paper hover:opacity-90",
} as const;

/**
 * A command. Kobalte gives it native button semantics, keyboard activation and
 * a disabled state that stays focusable-safe; the look comes from the maps above.
 */
export function Button(props: {
  readonly onClick: () => void;
  readonly children: JSX.Element;
  readonly size?: keyof typeof sizes;
  readonly tone?: keyof typeof tones;
  readonly disabled?: boolean;
  /** Shown to assistive technology when the visible label is only a symbol. */
  readonly label?: string;
  /** Keyboard shortcut announced to assistive technology, for example "J". */
  readonly shortcut?: string;
}) {
  return (
    <KButton
      class={`inline-flex items-center gap-1 rounded-sm border font-sans disabled:opacity-50 ${sizes[props.size ?? "md"]} ${tones[props.tone ?? "neutral"]}`}
      onClick={() => props.onClick()}
      disabled={props.disabled ?? false}
      aria-label={props.label}
      aria-keyshortcuts={props.shortcut}
    >
      {props.children}
    </KButton>
  );
}
