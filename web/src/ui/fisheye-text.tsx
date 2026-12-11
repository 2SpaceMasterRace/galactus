import { createEffect, createMemo, createSignal, For } from "solid-js";
import { fisheyeScale, splitPassages } from "./fisheye.ts";

/**
 * Long text with a fish-eye focus: the passage under the pointer (or chosen
 * with the arrow keys) at full size, its neighbours smaller, the rest a
 * texture you can still scan. Every passage keeps its full text, so screen
 * readers and find-in-page see the whole document. No transition: the focus
 * follows the pointer many times a second, and keyboard moves never animate.
 */
export function FisheyeText(props: { readonly text: string; readonly label: string }) {
  const passages = createMemo(() => splitPassages(props.text));
  const [focus, setFocus] = createSignal(0);
  // A new document starts focused on its first passage.
  createEffect(
    () => props.text,
    () => {
      setFocus(0);
    },
  );
  const last = () => Math.max(0, passages().length - 1);
  const move = (event: KeyboardEvent) => {
    const next =
      event.key === "ArrowDown"
        ? focus() + 1
        : event.key === "ArrowUp"
          ? focus() - 1
          : event.key === "Home"
            ? 0
            : event.key === "End"
              ? last()
              : undefined;
    if (next === undefined) return;
    event.preventDefault();
    setFocus(Math.max(0, Math.min(last(), next)));
  };
  const follow = (event: PointerEvent) => {
    const target = event.target;
    if (!(target instanceof HTMLElement)) return;
    const index = Number(target.dataset["passage"]);
    if (Number.isInteger(index)) setFocus(index);
  };

  return (
    <div
      tabindex={0}
      role="group"
      aria-label={`${props.label}. Up and down arrows move the focus between sentences.`}
      class="max-w-prose font-serif leading-snug break-words text-ink"
      onKeyDown={move}
      onPointerMove={follow}
    >
      <For each={passages()}>
        {(passage, index) => (
          <span
            data-passage={index()}
            data-focus={index() === focus() ? "" : undefined}
            class="block data-[focus]:bg-accent/10"
            style={{ "font-size": `${fisheyeScale(index() - focus())}em` }}
          >
            {passage}
          </span>
        )}
      </For>
    </div>
  );
}
