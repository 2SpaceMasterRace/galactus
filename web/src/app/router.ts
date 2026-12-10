import { useAtom } from "@effect/atom-solid";
import { createEffect, onCleanup } from "solid-js";
import { formatRoute, parseRoute } from "../domain/route.ts";
import { routeAtom } from "../state/route.ts";

const here = () => `${location.pathname}${location.search}`;

/**
 * Keep routeAtom and the URL in step: the URL is the source of truth on load
 * and on back/forward; writes to routeAtom push a history entry.
 */
export function useUrlSync() {
  const [route, setRoute] = useAtom(() => routeAtom);
  setRoute(parseRoute(location.pathname, location.search));
  const onPopState = () => setRoute(parseRoute(location.pathname, location.search));
  window.addEventListener("popstate", onPopState);
  onCleanup(() => window.removeEventListener("popstate", onPopState));

  createEffect(
    () => formatRoute(route()),
    (url) => {
      if (url === here()) return;
      // The bare root is not a page of its own; replace it instead of adding history.
      if (location.pathname === "/") history.replaceState(null, "", url);
      else history.pushState(null, "", url);
    },
  );
}
