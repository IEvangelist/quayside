import { useEffect, useState } from "react";
import { whenIdle } from "../lib/idle";

/**
 * A part of the window the first paint doesn't show, kept out of the startup bundle the way the
 * command palette's commands are: it loads once Quayside is idle, or the moment it's needed, so it's
 * almost always there before anyone reaches for it (docs/performance.md).
 */
export function afterStartup<T>(load: () => Promise<T>) {
  let part: T | undefined;
  let loading: Promise<T> | undefined;
  /** Starts loading, once. A load that fails is tried again the next time. */
  const start = (): Promise<T> =>
    (loading ??= load().then(
      (loaded) => (part = loaded),
      (error: unknown) => {
        loading = undefined;
        throw error;
      },
    ));
  return {
    start,
    /** The part, if it has loaded. */
    get: (): T | undefined => part,
    /** The part once it has loaded, rendering again when it arrives: at once while `needed`, otherwise when Quayside is idle. */
    useLoaded(needed: boolean): T | undefined {
      const [, arrived] = useState(0);
      useEffect(() => {
        if (part !== undefined) return;
        let live = true;
        const fetch = () => void start().then(() => live && arrived((n) => n + 1), () => undefined);
        const cancel = needed ? (fetch(), undefined) : whenIdle(fetch, 3000);
        return () => {
          live = false;
          cancel?.();
        };
      }, [needed]);
      return part;
    },
  };
}
