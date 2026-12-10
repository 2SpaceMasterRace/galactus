import { Atom } from "effect/reactivity";

/** Where events come from; main.tsx seeds the real value. */
export type DataSource =
  | { readonly _tag: "Live"; readonly url: string }
  | { readonly _tag: "Replay"; readonly name: string; readonly synthetic: boolean };

export const dataSourceAtom = Atom.keepAlive(Atom.make<DataSource>({ _tag: "Live", url: "unset" }));
