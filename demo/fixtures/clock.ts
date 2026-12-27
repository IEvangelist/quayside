/**
 * `?now=` starts the demo's clock at a fixed moment, so the dates and times it shows read the same on
 * every load: flows' review images and screenshots stay comparable from run to run. The clock then
 * runs on in real time, so elapsed times, progress and staleness behave as they always do.
 *
 * `demo/main.tsx` imports this first, before any fixture reads the time.
 */
import { fixedNow } from "./params";

if (fixedNow !== null) {
  const RealDate = Date;
  const offset = fixedNow - RealDate.now();
  const now = () => RealDate.now() + offset;
  globalThis.Date = new Proxy(RealDate, {
    // `new Date()` is now; `new Date(x)` is x, as always.
    construct: (target, args, newTarget) => Reflect.construct(target, args.length ? args : [now()], newTarget),
    // `Date()` called as a function returns the current time as text.
    apply: () => new RealDate(now()).toString(),
    get: (target, key, receiver) => (key === "now" ? now : Reflect.get(target, key, receiver)),
  });
}
