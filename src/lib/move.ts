import { useSyncExternalStore } from "react";
import type { EngineKind, MovePlan, MoveProgress, MoveRequest } from "./api";

/** What Move Here asked Move for (`?from=docker&to=wslc&app=storefront`): engines Move can use, and one item to tick. */
export interface MoveAsk {
  from: EngineKind | null;
  to: EngineKind | null;
  app: string | null;
  container: string | null;
  image: string | null;
}

/** Reads Move Here's request from the page's query, keeping only engines in `ready`. */
export function moveAsk(params: URLSearchParams, ready: EngineKind[]): MoveAsk {
  const engine = (key: string) => {
    const value = params.get(key);
    return ready.find((kind) => kind === value) ?? null;
  };
  const from = engine("from");
  const to = engine("to");
  const name = (key: string) => params.get(key)?.trim() || null;
  return { from, to: to !== from ? to : null, app: name("app"), container: name("container"), image: name("image") };
}

/** Whether a plan has what Move Here asked for, and it can move: the sets to tick. */
export function askedPicks(plan: MovePlan, ask: MoveAsk): { apps: string[]; containers: string[]; images: string[] } {
  const apps = plan.apps.filter((a) => a.name === ask.app && !a.skip).map((a) => a.name);
  const containers = plan.containers.filter((c) => c.name === ask.container && !c.skip).map((c) => c.name);
  const images = plan.images.filter((i) => i.reference === ask.image).map((i) => i.reference);
  return { apps, containers, images };
}

/** What a selection moves once its apps' and containers' volumes and images come along, as the
 * backend computes it. Items that come along are listed with the app or container they belong to. */
export function moveSelection(plan: MovePlan, apps: Set<string>, containers: Set<string>, volumes: Set<string>, images: Set<string>) {
  const known = new Set(plan.images.map((i) => i.reference));
  const volumesWith = new Map<string, string>();
  const imagesWith = new Map<string, string>();
  for (const a of plan.apps.filter((a) => apps.has(a.name) && !a.skip)) {
    a.volumes.forEach((v) => volumesWith.set(v, volumesWith.get(v) ?? a.name));
    a.images.filter((i) => known.has(i)).forEach((i) => imagesWith.set(i, imagesWith.get(i) ?? a.name));
  }
  for (const c of plan.containers.filter((c) => containers.has(c.name) && !c.skip)) {
    c.volumes.forEach((v) => volumesWith.set(v, volumesWith.get(v) ?? c.name));
    if (known.has(c.image)) imagesWith.set(c.image, imagesWith.get(c.image) ?? c.name);
  }
  const allVolumes = new Set([...volumes, ...volumesWith.keys()]);
  const allImages = new Set([...images, ...imagesWith.keys()]);
  const bytes = plan.images.filter((i) => allImages.has(i.reference)).reduce((sum, i) => sum + (i.sizeBytes ?? 0), 0);
  return { volumesWith, imagesWith, volumes: allVolumes, images: allImages, bytes };
}

interface MoveState {
  jobId: string | null;
  request: MoveRequest | null;
  progress: MoveProgress | null;
  running: boolean;
  error: string | null;
}

let state: MoveState = { jobId: null, request: null, progress: null, running: false, error: null };
const listeners = new Set<() => void>();

/** The move in progress or just finished, kept outside the page so leaving it doesn't lose it. */
export function useMoveState(): MoveState {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => state,
  );
}

export function setMoveState(patch: Partial<MoveState>) {
  state = { ...state, ...patch };
  listeners.forEach((l) => l());
}
