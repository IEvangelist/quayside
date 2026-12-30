import { useEffect, useSyncExternalStore } from "react";

/** The name of the object the open detail page shows, kept by the page while it's on screen. */
let subject: { name: string; key: symbol } | null = null;
const listeners = new Set<() => void>();
const changed = () => listeners.forEach((l) => l());

/** Puts `name` first in the window's title while the calling page shows it. Nothing for null. */
export function useTitleSubject(name: string | null | undefined) {
  useEffect(() => {
    if (!name) return;
    const key = Symbol(name);
    subject = { name, key };
    changed();
    return () => {
      // A page that replaced this one may have set its own already.
      if (subject?.key !== key) return;
      subject = null;
      changed();
    };
  }, [name]);
}

/** The open detail page's object, for the window title. */
export function useTitleSubjectName(): string | null {
  return useSyncExternalStore(
    (listener) => (listeners.add(listener), () => void listeners.delete(listener)),
    () => subject?.name ?? null,
    () => null,
  );
}
