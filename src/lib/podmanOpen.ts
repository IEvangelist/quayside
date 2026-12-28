import { useSyncExternalStore } from "react";
import type { Container } from "./api";

/**
 * Which Podman dialog is open (docs/specs/w2-podman-extras.md), so a menu, a page or the palette can
 * open one and `PodmanHost` (always mounted) shows it. Kept apart from `./podman`, so the startup
 * bundle carries only this.
 */
export type PodmanDialog =
  | { kind: "play"; yaml?: string }
  | { kind: "generate"; names: string[]; title: string }
  | { kind: "createPod"; containers?: string[] }
  | { kind: "secret" }
  | { kind: "quadlet"; container?: Container }
  | { kind: "checkpoint"; container: Container }
  | { kind: "restore"; container: Container };

export type OpenPodmanDialog = PodmanDialog & { key: number };

let opened: OpenPodmanDialog | null = null;
const listeners = new Set<() => void>();

export function openPodmanDialog(dialog: PodmanDialog) {
  opened = { ...dialog, key: Date.now() };
  listeners.forEach((l) => l());
}

export function closePodmanDialog() {
  opened = null;
  listeners.forEach((l) => l());
}

export function useOpenPodmanDialog(): OpenPodmanDialog | null {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => opened,
  );
}
