import { useRef, useState } from "react";

/**
 * A stable stand-in for `value` whose methods call the latest `value`'s. React Aria keeps a table's
 * rows until their item or dependencies change, so a row built renders ago still runs today's
 * handlers when pressed, and handler objects made anew each render needn't be dependencies.
 */
export function useLatestMethods<T extends object>(value: T): T {
  const latest = useRef(value);
  latest.current = value;
  const [stable] = useState(
    () =>
      new Proxy({} as T, {
        get: (_, key) => {
          const found: unknown = Reflect.get(latest.current, key);
          return typeof found === "function" ? (...args: unknown[]) => Reflect.apply(found, latest.current, args) : found;
        },
      }),
  );
  return stable;
}
