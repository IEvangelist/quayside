/** Small helpers shared by the demo fixtures: time, stable fake IDs and randomness. */

/** When the demo loaded; every "ago" in the fixtures is relative to it, so the world always looks recent. */
export const NOW = Date.now();
export const MIN = 60;
export const HOUR = 60 * MIN;
export const DAY = 24 * HOUR;

/** Unix seconds, `seconds` before the demo loaded. */
export const ago = (seconds: number) => Math.floor(NOW / 1000) - Math.round(seconds);
/** ISO time, `seconds` before the demo loaded. */
export const isoAgo = (seconds: number) => new Date(NOW - seconds * 1000).toISOString();
/** Unix milliseconds, `seconds` before the demo loaded. */
export const msAgo = (seconds: number) => NOW - Math.round(seconds * 1000);

function fnv(text: string) {
  let h = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) {
    h ^= text.charCodeAt(i);
    h = Math.imul(h, 0x01000193);
  }
  return h >>> 0;
}

/** A seeded generator, so fixtures come out the same on every load. */
export function rng(seed: string) {
  let a = fnv(seed) || 1;
  return () => {
    a |= 0;
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/** Stable lowercase hex derived from `seed`, like a container ID or digest. */
export function hex(seed: string, length = 64) {
  const next = rng(seed);
  let out = "";
  while (out.length < length) out += Math.floor(next() * 16).toString(16);
  return out;
}

export const sha = (seed: string) => `sha256:${hex(seed)}`;

export function pick<T>(next: () => number, list: readonly T[]): T {
  return list[Math.floor(next() * list.length)];
}

export function encode(text: string): ArrayBuffer {
  const bytes = new TextEncoder().encode(text);
  return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer;
}

export const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

/** Docker's `Up 3 hours` style, from seconds. */
export function upFor(seconds: number) {
  if (seconds < 60) return "Less than a second";
  if (seconds < 3600) return `${Math.round(seconds / 60)} minutes`;
  if (seconds < 2 * 3600) return "About an hour";
  if (seconds < 2 * DAY) return `${Math.round(seconds / 3600)} hours`;
  return `${Math.round(seconds / DAY)} days`;
}
