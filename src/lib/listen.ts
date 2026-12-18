import { recordUiError } from "./diagnostics";

/**
 * Ties a Tauri listener to an effect's lifetime. The returned cleanup removes the listener even
 * when registration finishes after the component is gone, and a failed registration is logged.
 */
export function bindListener(registration: Promise<() => void>, name: string): () => void {
  let disposed = false;
  let off: (() => void) | null = null;
  registration.then(
    (unlisten) => {
      if (disposed) unlisten();
      else off = unlisten;
    },
    (error: unknown) => recordUiError(`listen ${name}`, error),
  );
  return () => {
    disposed = true;
    off?.();
    off = null;
  };
}
