import { useAtom, useAtomValue } from "@effect/atom-solid";
import { AsyncResult } from "effect/reactivity";
import { createSignal, For, Show } from "solid-js";
import {
  defaultLayout,
  isViewName,
  movePanel,
  toggleHidden,
  togglePinned,
  visiblePanels,
} from "../../domain/layout.ts";
import type { PanelId, PanelSlot, SavedView } from "../../domain/layout.ts";
import {
  importViewAtom,
  overviewLayoutAtom,
  saveViewAtom,
  savedViewsAtom,
  viewFileTextOf,
} from "../../state/layout.ts";
import { Button } from "../../ui/button.tsx";

const panelNames: { readonly [P in PanelId]: string } = {
  pipeline: "pipeline",
  throughput: "throughput",
  cpu: "CPU",
  memory: "memory",
  artifacts: "artifacts",
};

/**
 * The note and the arranging controls in a panel's header: pin to the top,
 * move earlier or later, hide. Plain buttons, no motion: rearranging is a
 * frequent, deliberate act and the result should simply be there.
 */
export function PanelAside(props: { readonly slot: PanelSlot; readonly note: string }) {
  const [layout, setLayout] = useAtom(() => overviewLayoutAtom);
  const name = () => panelNames[props.slot.id];
  const group = () => visiblePanels(layout()).filter((other) => other.pinned === props.slot.pinned);
  const position = () => group().findIndex((other) => other.id === props.slot.id);
  return (
    <span class="flex items-center gap-1 text-xs text-ink-muted">
      <Show when={props.note.length > 0}>
        <span class="mr-2">{props.note}</span>
      </Show>
      <Button
        size="sm"
        label={
          props.slot.pinned ? `Unpin the ${name()} panel` : `Pin the ${name()} panel to the top`
        }
        onClick={() => setLayout(togglePinned(layout(), props.slot.id))}
      >
        {props.slot.pinned ? "unpin" : "pin"}
      </Button>
      <Button
        size="sm"
        label={`Move the ${name()} panel earlier`}
        disabled={position() <= 0}
        onClick={() => setLayout(movePanel(layout(), props.slot.id, -1))}
      >
        ↑
      </Button>
      <Button
        size="sm"
        label={`Move the ${name()} panel later`}
        disabled={position() >= group().length - 1}
        onClick={() => setLayout(movePanel(layout(), props.slot.id, 1))}
      >
        ↓
      </Button>
      <Button
        size="sm"
        label={`Hide the ${name()} panel`}
        onClick={() => setLayout(toggleHidden(layout(), props.slot.id))}
      >
        hide
      </Button>
    </span>
  );
}

/**
 * Hidden panels, and saving the arrangement as a named view: a plain file in
 * .galactus/views/ (through galactus serve), or in this browser in replay builds.
 */
export function ViewBar() {
  const [layout, setLayout] = useAtom(() => overviewLayoutAtom);
  const saved = useAtomValue(() => savedViewsAtom);
  const [saveResult, save] = useAtom(() => saveViewAtom);
  const [importResult, importView] = useAtom(() => importViewAtom);
  const [name, setName] = createSignal("");
  const hidden = () => layout().filter((slot) => slot.hidden);
  const nameValid = () => isViewName(name());
  const fileName = () => (nameValid() ? name() : "overview");

  return (
    <section aria-label="Layout" class="flex flex-col gap-2 text-sm">
      <div class="flex flex-wrap items-center gap-2">
        <span class="text-xs font-semibold tracking-wider text-ink-muted uppercase">Layout</span>
        <Show
          when={hidden().length > 0}
          fallback={<span class="text-xs text-ink-muted">all panels shown</span>}
        >
          <span class="text-xs text-ink-muted">hidden:</span>
          <For each={hidden()} keyed={(slot) => slot.id}>
            {(slot) => (
              <Button
                size="sm"
                label={`Show the ${panelNames[slot().id]} panel again`}
                onClick={() => setLayout(toggleHidden(layout(), slot().id))}
              >
                + {panelNames[slot().id]}
              </Button>
            )}
          </For>
        </Show>
        <Button size="sm" onClick={() => setLayout(defaultLayout)}>
          reset
        </Button>
      </div>

      <details class="group">
        <summary class="cursor-pointer text-xs text-ink-muted">Saved views</summary>
        <div class="mt-2 flex flex-col gap-3 border-l border-rule pl-3">
          <form
            class="flex flex-wrap items-center gap-2"
            onSubmit={(event) => {
              event.preventDefault();
              if (nameValid()) save(name());
            }}
          >
            <label class="text-xs text-ink-muted" for="view-name">
              Save this layout as
            </label>
            <input
              id="view-name"
              class="num rounded-sm border border-rule bg-paper px-2 py-0.5 text-sm"
              value={name()}
              onInput={(event) => setName(event.currentTarget.value)}
              aria-describedby="view-name-help"
              placeholder="debug-memory"
            />
            <Button size="sm" tone="accent" disabled={!nameValid()} onClick={() => save(name())}>
              Save
            </Button>
            <a
              class="text-xs underline"
              download={`${fileName()}.json`}
              href={`data:application/json;charset=utf-8,${encodeURIComponent(
                viewFileTextOf({ name: fileName(), panels: layout() }),
              )}`}
            >
              Export {fileName()}.json
            </a>
            <span id="view-name-help" class="w-full text-xs text-ink-muted">
              {name().length > 0 && !nameValid()
                ? "Use letters, digits, dot, dash or underscore, starting with a letter or digit."
                : "Saved as .galactus/views/<name>.json when galactus serve is running."}
            </span>
          </form>
          <p role="status" class="text-xs text-ink-muted">
            {statusOf(saveResult(), { busy: "Saving…", done: "Saved." })}
          </p>

          <div class="flex flex-wrap items-center gap-2">
            <span class="text-xs text-ink-muted">Open:</span>
            {AsyncResult.matchWithError(saved(), {
              onInitial: () => <span class="text-xs text-ink-muted">loading…</span>,
              onError: (error) => <span class="text-xs text-warning">{error.message}</span>,
              onDefect: (defect) => {
                throw defect;
              },
              onSuccess: (views) => (
                <Show
                  when={views.value.length > 0}
                  fallback={<span class="text-xs text-ink-muted">no saved views yet</span>}
                >
                  <For each={views.value} keyed={(view) => view.name}>
                    {(view) => <ApplyView view={view()} />}
                  </For>
                </Show>
              ),
            })}
          </div>

          <div class="flex flex-wrap items-center gap-2">
            <label class="text-xs text-ink-muted" for="view-file">
              Import a view file
            </label>
            <input
              id="view-file"
              type="file"
              accept=".json,application/json"
              class="text-xs"
              onChange={(event) => {
                const file = event.currentTarget.files?.[0];
                if (file !== undefined) importView(file);
              }}
            />
            <span role="status" class="text-xs text-ink-muted">
              {statusOf(importResult(), { busy: "Reading…", done: "Applied." })}
            </span>
          </div>
        </div>
      </details>
    </section>
  );
}

function ApplyView(props: { readonly view: SavedView }) {
  const [, setLayout] = useAtom(() => overviewLayoutAtom);
  return (
    <Button
      size="sm"
      label={`Apply the view ${props.view.name}`}
      onClick={() => setLayout(props.view.panels)}
    >
      {props.view.name}
    </Button>
  );
}

/** One line for the result of a save or an import: busy, done, or what went wrong. */
const statusOf = (
  result: AsyncResult.AsyncResult<unknown, { readonly message: string }>,
  labels: { readonly busy: string; readonly done: string },
): string =>
  result.waiting
    ? labels.busy
    : AsyncResult.matchWithError(result, {
        onInitial: () => "",
        onError: (error) => error.message,
        onDefect: (defect) => {
          throw defect;
        },
        onSuccess: () => labels.done,
      });
