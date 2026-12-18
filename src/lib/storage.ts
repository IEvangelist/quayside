/**
 * Remembered choices in localStorage. Storage is a nicety: it can be full, blocked or hold
 * something an older version wrote, so nothing here throws and reads fall back to a default.
 */

export function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** Without a validator, a stored value must at least be the same kind of thing as the fallback. */
function sameShape(value: unknown, fallback: unknown) {
  if (Array.isArray(fallback)) return Array.isArray(value);
  if (isRecord(fallback)) return isRecord(value);
  return fallback === null || typeof value === typeof fallback;
}

export function readJson<T>(key: string, fallback: T, validate?: (value: unknown) => boolean): T {
  try {
    const raw = localStorage.getItem(key);
    if (raw == null) return fallback;
    const value: unknown = JSON.parse(raw);
    return (validate ? validate(value) : sameShape(value, fallback)) ? (value as T) : fallback;
  } catch {
    return fallback;
  }
}

/** Returns whether the value was saved. */
export function writeJson(key: string, value: unknown): boolean {
  try {
    localStorage.setItem(key, JSON.stringify(value));
    return true;
  } catch {
    return false;
  }
}

export function readString(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

export function writeString(key: string, value: string): boolean {
  try {
    localStorage.setItem(key, value);
    return true;
  } catch {
    return false;
  }
}

/** Forgets every key that starts with `prefix`. */
export function removeKeys(prefix: string) {
  try {
    for (const key of Object.keys(localStorage)) if (key.startsWith(prefix)) localStorage.removeItem(key);
  } catch {
    // Nothing more to do; what's left is only remembered choices.
  }
}
