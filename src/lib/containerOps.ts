import { Channel } from "@tauri-apps/api/core";
import { useSyncExternalStore } from "react";
import { call, supportOf, type Container, type EngineInfo, type EngineKind } from "./api";
import { t } from "./i18n";

/** Rename, duplicate, commit and export (docs/specs/w1-container-ops.md): the backend calls, and what the row menu, detail header and palette share. */

export const CONTAINER_OPS = ["rename", "duplicate", "commit", "export"] as const;
export type ContainerOp = (typeof CONTAINER_OPS)[number];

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
  /** What the copy gets that the original doesn't, from Duplicate with This Changed. */
  changes?: DuplicateChanges;
}

/** What a copy gets that its original doesn't (`engine::ops::duplicate::Changes`). */
export interface DuplicateChanges {
  /** Every port published on 127.0.0.1. */
  loopback: boolean;
  /** Settings the copy leaves out: privileged, init, readOnly, securityOpt, sysctls, devices. */
  drop: string[];
  /** The copy's restart policy, instead of the original's. */
  restart: string | null;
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

/** A file name for an export: the container's name, safe on every OS. */
export function exportFileName(container: Pick<Container, "name">): string {
  return `${container.name.replace(/[\\/:*?"<>|]+/g, "-")}.tar`;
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
  get rename() { return t("containerOps.menu.rename", "Rename…"); },
  get duplicate() { return t("containerOps.menu.duplicate", "Duplicate…"); },
  get commit() { return t("containerOps.menu.commit", "Commit to Image…"); },
  get export() { return t("containerOps.menu.export", "Export Filesystem…"); },
};

/**
 * The palette's commands for container ops: every op for the container whose page is open, and
 * for the others only once something is typed, so the palette stays short when it opens. Ops the
 * engine can't do are left out.
 */
export function paletteOps(
  containers: readonly Container[],
  onScreen: string | null,
  typed: boolean,
  info: EngineInfo | undefined,
): { op: ContainerOp; container: Container; label: string }[] {
  const ops = CONTAINER_OPS.filter((op) => opSupport(info, op).ok);
  const shown = containers.filter((c) => typed || c.id === onScreen || c.name === onScreen || (!!onScreen && c.id.startsWith(onScreen)));
  return shown.flatMap((container) =>
    ops.map((op) => ({
      op,
      container,
      label: t(
        "containerOps.palette.label",
        { rename: "Rename {{name}}…", duplicate: "Duplicate {{name}}…", commit: "Commit {{name}} to an Image…", other: "Export {{name}}'s Filesystem…" },
        { select: op, name: container.name },
      ),
    })),
  );
}

// ───────────── Opening one from anywhere ─────────────

export interface OpenOp {
  op: ContainerOp;
  container: Container;
  key: number;
  /** Duplicate with This Changed: the changes a Portability finding asks of the copy. */
  changes?: OfferedChanges;
}

/** The changes a container's Portability finding offers a copy, by id (`loopback`, `drop:init`, `restart:always`), and the engine they're for. */
export interface OfferedChanges {
  ids: string[];
  /** The engine's name: Podman, or a remote engine's own. */
  for: string;
}

type Listener = () => void;
let opened: OpenOp | null = null;
const listeners = new Set<Listener>();

/** Opens an op's dialog (or, for export, the save dialog) from a menu or the palette; Duplicate with This Changed fills in the changes. */
export function openContainerOp(op: ContainerOp, container: Container, changes?: OfferedChanges) {
  opened = { op, container, key: Date.now(), changes };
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
