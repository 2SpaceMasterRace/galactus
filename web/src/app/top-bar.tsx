import { useAtom, useAtomValue } from "@effect/atom-solid";
import { Match } from "effect";
import { For } from "solid-js";
import type { Connection } from "../domain/connection.ts";
import { formatCount } from "../domain/format.ts";
import { formatRoute, pages } from "../domain/route.ts";
import type { Page } from "../domain/route.ts";
import { nowAtom } from "../state/clock.ts";
import { dataSourceAtom } from "../state/data-source.ts";
import type { DataSource } from "../state/data-source.ts";
import { routeAtom } from "../state/route.ts";
import { connectionAtom } from "../state/workspace.ts";

const titles: { readonly [P in Page]: string } = {
  overview: "Overview",
  stages: "Stages",
  compare: "Compare",
  lineage: "Lineage",
  benchmarks: "Benchmarks",
};

const seqLabel = (connection: Connection) =>
  connection.lastSeq === undefined ? "" : ` · seq ${formatCount(connection.lastSeq)}`;

/** One line that says where the data comes from and whether it is current. */
export const describeConnection = (connection: Connection, source: DataSource, now: number) =>
  Match.value(connection).pipe(
    Match.tagsExhaustive({
      Connecting: ({ attempt }) =>
        attempt === 0 ? "Connecting…" : `Reconnecting (attempt ${attempt + 1})…`,
      Live: (c) =>
        Match.value(source).pipe(
          Match.tagsExhaustive({
            Live: () => `● live${seqLabel(c)}`,
            Replay: ({ synthetic }) =>
              `▶ replay${synthetic ? " · synthetic data" : ""}${seqLabel(c)}`,
          }),
        ),
      Lost: ({ retryAt }) =>
        `Lost connection to galactus serve. Retrying in ${Math.max(0, Math.ceil((retryAt - now) / 1000))} s; the last state stays on screen.`,
      Incompatible: ({ detail }) => detail,
      Ended: (c) => `■ replay ended${seqLabel(c)}`,
    }),
  );

export function TopBar() {
  const [route, setRoute] = useAtom(() => routeAtom);
  const connection = useAtomValue(() => connectionAtom);
  const source = useAtomValue(() => dataSourceAtom);
  const now = useAtomValue(() => nowAtom);
  const tone = () =>
    Match.value(connection()).pipe(
      Match.tags({ Lost: () => "text-warning", Incompatible: () => "text-danger" }),
      Match.orElse(() => "text-ink-muted"),
    );

  return (
    <header class="col-span-2 flex items-center gap-6 border-b border-rule px-4 py-2">
      <span class="text-sm font-bold tracking-[0.2em]">GALACTUS</span>
      <nav aria-label="Pages">
        <ul class="flex gap-4 text-sm">
          <For each={pages}>
            {(page) => {
              const target = () => ({ ...route(), page, stage: undefined });
              return (
                <li>
                  <a
                    href={formatRoute(target())}
                    aria-current={route().page === page ? "page" : undefined}
                    class="text-ink-muted hover:text-ink aria-[current=page]:text-ink aria-[current=page]:underline"
                    onClick={(event) => {
                      event.preventDefault();
                      setRoute(target());
                    }}
                  >
                    {titles[page]}
                  </a>
                </li>
              );
            }}
          </For>
        </ul>
      </nav>
      <p role="status" aria-live="polite" class={`num ml-auto truncate text-xs ${tone()}`}>
        {describeConnection(connection(), source(), now())}
      </p>
    </header>
  );
}
