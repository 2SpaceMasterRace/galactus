import { Clock, Schedule, Stream } from "effect";
import { Atom, AsyncResult } from "effect/reactivity";

/**
 * Wall-clock time, ticking once a second. Only the few labels that count down
 * or up read it, so a tick touches a handful of text nodes.
 */
const ticks = Atom.make(
  Stream.fromSchedule(Schedule.spaced("1 second")).pipe(
    Stream.mapEffect(() => Clock.currentTimeMillis),
  ),
);

export const nowAtom = Atom.make((get): number =>
  AsyncResult.getOrElse(get(ticks), () => Date.now()),
);
