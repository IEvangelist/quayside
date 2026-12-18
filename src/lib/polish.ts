import { useSyncExternalStore } from "react";

/**
 * The Polish Lab: candidate visual directions you can switch on live and compare. Each one is a
 * root `data-polish` token that CSS keys off, so turning it off restores today's look exactly.
 * Nothing here is a decision yet; kept directions graduate into the real styles.
 */
export const POLISH = [
  { id: "grain", group: "Surfaces", label: "Fine grain", hint: "A whisper of noise on the title bar, sidebar and status bar, so the chrome reads as material." },
  { id: "gradients", group: "Color", label: "Accent light", hint: "Primary buttons, the selected nav item and segments pick up a soft top light and gradient." },
  { id: "lamps", group: "Color", label: "Glowing lamps", hint: "Running lamps glow, and light up when something starts." },
  { id: "transitions", group: "Motion", label: "Page transitions", hint: "Pages slide and fade by direction; a row's name flies up into the detail title." },
  { id: "lighting", group: "Depth", label: "Lighting", hint: "Tables, tiles, cards and buttons get a top highlight and softer, deeper shadows." },
] as const;

export type PolishId = (typeof POLISH)[number]["id"];

const KEY = "berth.polishLab.v1";
const listeners = new Set<() => void>();

function read(): PolishId[] {
  try {
    const ids = JSON.parse(localStorage.getItem(KEY) ?? "[]") as string[];
    return POLISH.map((p) => p.id).filter((id) => ids.includes(id));
  } catch {
    return [];
  }
}

let active = read();

function apply() {
  if (active.length) document.documentElement.dataset.polish = active.join(" ");
  else delete document.documentElement.dataset.polish;
}
apply();

export function setPolish(next: PolishId[]) {
  active = POLISH.map((p) => p.id).filter((id) => next.includes(id));
  localStorage.setItem(KEY, JSON.stringify(active));
  apply();
  for (const l of listeners) l();
}

export function togglePolish(id: PolishId, on: boolean) {
  setPolish(on ? [...active, id] : active.filter((x) => x !== id));
}

const subscribe = (l: () => void) => (listeners.add(l), () => void listeners.delete(l));

export function usePolish() {
  return useSyncExternalStore(subscribe, () => active);
}

export function usePolishFlag(id: PolishId) {
  return usePolish().includes(id);
}

export const OPEN_LAB_EVENT = "berth:polish-lab";
