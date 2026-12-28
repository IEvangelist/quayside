import { Channel } from "@tauri-apps/api/core";
import { useSyncExternalStore } from "react";
import { call, supportOf, type Container, type EngineInfo, type EngineKind } from "./api";

/** Rename, duplicate, commit and export (docs/specs/w1-container-ops.md): the backend calls, and what the row menu, detail header and palette share. */

export type ContainerOp = "rename" | "duplicate" | "commit" | "export";

export interface CommitSpec {
  /** The new image's name, like `web:debug`. */
  reference: string;
  message?: string | null;
  author?: string | null;
  /** Pause the container while the image is written. */
  pause: boolean;
}

/** Bytes written so far, and the container's size on disk when the engine reports it. */
export interface ExportProgress {
  bytes: number;
  total: number | null;
}

export type MountKind = "volume" | "bind" | "anonymous" | "tmpfs";
export type MountMode = "share" | "copy" | "empty";

export interface PlannedPort {
  containerPort: number;
  protocol: string;
  /** The address the original publishes on, which the copy keeps; null is the engine's default. */
  hostIp: string | null;
  /** The original's host port; null when the engine picked one. */
  hostPort: number | null;
  /** A free host port for the copy; null lets the engine pick. */
  suggested: number | null;
}

export interface PlannedMount {
  kind: MountKind;
  /** The volume's name or the folder's path. Empty for anonymous volumes and memory. */
  source: string;
  target: string;
  readOnly: boolean;
  /** A free name for a volume of the copy's own. */
  newName: string | null;
}

/** One thing the copy keeps, by key, with what it is. */
export interface Kept {
  key: string;
  value: string;
}

export interface DuplicatePlan {
  source: string;
  image: string;
  name: string;
  running: boolean;
  app: string | null;
  ports: PlannedPort[];
  mounts: PlannedMount[];
  networks: string[];
  kept: Kept[];
  leftOut: string[];
}

export interface DuplicateRequest {
  name: string;
  ports: { containerPort: number; protocol: string; hostPort: number | null }[];
  volumes: { target: string; mode: MountMode; name: string | null }[];
  start: boolean;
}

export const opsApi = {
  rename: (engine: EngineKind, id: string, name: string) => call<void>("container_rename", { engine, id, name }),
  duplicatePlan: (engine: EngineKind, id: string) => call<DuplicatePlan>("container_duplicate_plan", { engine, id }),
  duplicate: (engine: EngineKind, id: string, request: DuplicateRequest, jobId: string, onOutput: (line: string) => void) => {
    const channel = new Channel<string>();
    channel.onmessage = onOutput;
    return call<string>("container_duplicate", { engine, id, request, jobId, onOutput: channel });
  },
  commit: (engine: EngineKind, id: string, spec: CommitSpec, jobId: string, onOutput: (line: string) => void) => {
    const channel = new Channel<string>();
    channel.onmessage = onOutput;
    return call<string>("container_commit", { engine, id, spec, jobId, onOutput: channel });
  },
  exportFiles: (engine: EngineKind, id: string, path: string, jobId: string, onProgress: (progress: ExportProgress) => void) => {
    const channel = new Channel<ExportProgress>();
    channel.onmessage = onProgress;
    return call<number>("container_export", { engine, id, path, jobId, onProgress: channel });
  },
};

const NAME = /^[A-Za-z0-9][A-Za-z0-9_.-]*$/;

/** What's wrong with a container name, as the engines check it, or null. */
export function containerNameProblem(value: string, taken: readonly string[], current?: string): string | null {
  const name = value.trim();
  if (!name) return "Enter a name.";
  if (!NAME.test(name)) return "Start with a letter or number, then use letters, numbers, _ . and -.";
  if (name.length > 128) return "Keep it to 128 characters or fewer.";
  if (name === current) return "That's its name now.";
  if (taken.includes(name)) return `A container named ${name} already exists.`;
  return null;
}

/** What's wrong with a volume name for the copy, or null. */
export function volumeNameProblem(value: string, taken: readonly string[]): string | null {
  const name = value.trim();
  if (!name) return "Enter a name for the new volume.";
  if (!NAME.test(name)) return "Start with a letter or number, then use letters, numbers, _ . and -.";
  if (taken.includes(name)) return `A volume named ${name} already exists.`;
  return null;
}

/** A name for a commit to start from: the container's, lowercased for an image, tagged `snapshot`. */
export function suggestedReference(container: Pick<Container, "name">): string {
  const repo = container.name.toLowerCase().replace(/[^a-z0-9._-]+/g, "-").replace(/^[._-]+|[._-]+$/g, "") || "container";
  return `${repo}:snapshot`;
}

/** A file name for an export: the container's name, safe on every OS. */
export function exportFileName(container: Pick<Container, "name">): string {
  return `${container.name.replace(/[\\/:*?"<>|]+/g, "-")}.tar`;
}

/** "45 MB of 168 MB", or "45 MB written" until the engine says how big the container is. */
export function exportSummary(progress: ExportProgress | undefined, format: (bytes: number) => string): string {
  if (!progress || progress.bytes === 0) return "Starting the export…";
  if (!progress.total) return `${format(progress.bytes)} written`;
  return `${format(progress.bytes)} of about ${format(progress.total)}`;
}

/** How far an export has got, as a fraction kept under 1 until it ends: the size is an estimate. */
export function exportFraction(progress: ExportProgress | undefined): number | null {
  if (!progress?.total) return null;
  return Math.min(0.99, progress.bytes / progress.total);
}

/** Whether the engine can do an op, and why not. */
export function opSupport(info: EngineInfo | undefined, op: ContainerOp): { ok: true } | { ok: false; reason: string } {
  const feature = { rename: "containers.rename", duplicate: "containers.duplicate", commit: "containers.commit", export: "containers.export" }[op];
  const support = supportOf(info, feature);
  return support?.support === "unsupported" ? { ok: false, reason: support.reason } : { ok: true };
}

/** The container whose page is open, from the route: `/containers/<id>`. */
export function containerOnScreen(pathname: string): string | null {
  const match = /^\/containers\/([^/]+)$/.exec(pathname);
  return match ? decodeURIComponent(match[1]) : null;
}

export const OP_LABELS: Record<ContainerOp, string> = {
  rename: "Rename…",
  duplicate: "Duplicate…",
  commit: "Commit to Image…",
  export: "Export Filesystem…",
};

/**
 * The palette's commands for container ops: every op for the container whose page is open, and
 * for the others only once something is typed, so the palette stays short when it opens.
 */
export function paletteOps(containers: readonly Container[], onScreen: string | null, typed: boolean): { op: ContainerOp; container: Container; label: string }[] {
  const ops: ContainerOp[] = ["rename", "duplicate", "commit", "export"];
  const label: Record<ContainerOp, (name: string) => string> = {
    rename: (n) => `Rename ${n}…`,
    duplicate: (n) => `Duplicate ${n}…`,
    commit: (n) => `Commit ${n} to an Image…`,
    export: (n) => `Export ${n}'s Filesystem…`,
  };
  const shown = containers.filter((c) => typed || c.id === onScreen || c.name === onScreen);
  return shown.flatMap((container) => ops.map((op) => ({ op, container, label: label[op](container.name) })));
}

// ───────────── Opening one from anywhere ─────────────

export interface OpenOp {
  op: ContainerOp;
  container: Container;
  key: number;
}

type Listener = () => void;
let opened: OpenOp | null = null;
const listeners = new Set<Listener>();

/** Opens an op's dialog (or, for export, the save dialog) from a menu or the palette. */
export function openContainerOp(op: ContainerOp, container: Container) {
  opened = { op, container, key: Date.now() };
  listeners.forEach((l) => l());
}

export function closeContainerOp() {
  opened = null;
  listeners.forEach((l) => l());
}

export function useOpenContainerOp(): OpenOp | null {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => opened,
  );
}
