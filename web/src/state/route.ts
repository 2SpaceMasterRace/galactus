import { Atom } from "effect/reactivity";
import { defaultRoute } from "../domain/route.ts";
import type { Route } from "../domain/route.ts";

/** The current route. app/router.ts keeps it and the URL in step; features write it to navigate. */
export const routeAtom = Atom.keepAlive(Atom.make<Route>(defaultRoute));
