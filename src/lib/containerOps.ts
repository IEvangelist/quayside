import { Channel } from "@tauri-apps/api/core";
import { useSyncExternalStore } from "react";
import { call, supportOf, type Container, type EngineInfo, type EngineKind, type Image } from "./api";
import { formatBytes, pluralize } from "./format";
import { restartPolicyLabel } from "./inspect";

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

/** Whether an image already has this name, reading `web` as `web:latest` and Docker Hub's prefixes as optional. */
export function referenceTaken(images: readonly Pick<Image, "repository" | "tag">[], reference: string): boolean {
  const key = (r: string) => {
    const bare = r.trim().replace(/^docker\.io\/(library\/)?/, "");
    return /:[^/]+$/.test(bare) ? bare : `${bare}:latest`;
  };
  const wanted = key(reference);
  return images.some((i) => !!i.repository && !!i.tag && key(`${i.repository}:${i.tag}`) === wanted);
}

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
  rename: "Rename…",
  duplicate: "Duplicate…",
  commit: "Commit to Image…",
  export: "Export Filesystem…",
};

// ───────────── Duplicate ─────────────

const KEPT_LABELS: Record<string, string> = {
  image: "Image",
  env: "Environment",
  labels: "Labels",
  entrypoint: "Entrypoint",
  command: "Command",
  user: "User",
  workdir: "Working folder",
  hostname: "Hostname",
  terminal: "Terminal",
  health: "Health check",
  restart: "Restart policy",
  limits: "Limits",
  networks: "Networks",
  dns: "DNS",
  hosts: "Hosts",
  capabilities: "Capabilities",
  runtime: "Runtime",
  init: "Init process",
  privileged: "Privileged",
  readOnly: "Read-only files",
};

/** What the copy keeps, as the dialog lists it: CPUs and memory joined as Limits, and the networks it joins. */
export function keptFacts(plan: Pick<DuplicatePlan, "kept" | "networks">): { key: string; label: string; value: string }[] {
  const facts: { key: string; label: string; value: string }[] = [];
  const limits: string[] = [];
  for (const { key, value } of plan.kept) {
    if (key === "cpus") limits.push(`${value} ${Number(value) === 1 ? "CPU" : "CPUs"}`);
    else if (key === "memory") limits.push(formatBytes(Number(value)));
    else {
      const shown =
        key === "env" ? pluralize(Number(value), "variable")
        : key === "labels" ? pluralize(Number(value), "label")
        : key === "restart" ? (restartPolicyLabel[value] ?? value)
        : key === "terminal" ? "Interactive"
        : value || "On";
      facts.push({ key, label: KEPT_LABELS[key] ?? key, value: shown });
    }
  }
  if (limits.length) facts.push({ key: "limits", label: KEPT_LABELS.limits, value: limits.join(" · ") });
  if (plan.networks.length) facts.push({ key: "networks", label: KEPT_LABELS.networks, value: plan.networks.join(", ") });
  return facts;
}

export const portKey = (p: Pick<PlannedPort, "containerPort" | "protocol">) => `${p.containerPort}/${p.protocol}`;

/** The form's starting values: the plan's name and free ports, and every named volume shared under a free name of its own. */
export function duplicateDraft(plan: DuplicatePlan) {
  return {
    name: plan.name,
    ports: Object.fromEntries(plan.ports.map((p) => [portKey(p), p.suggested ? String(p.suggested) : ""])) as Record<string, string>,
    volumes: Object.fromEntries(plan.mounts.filter((m) => m.kind === "volume").map((m) => [m.target, { mode: "share" as MountMode, name: m.newName ?? "" }])) as Record<
      string,
      { mode: MountMode; name: string }
    >,
    start: plan.running,
  };
}

export type DuplicateDraft = ReturnType<typeof duplicateDraft>;

/** What's wrong with each host port the form has, by port key. Empty lets the engine pick one. */
export function portProblems(plan: DuplicatePlan, ports: Record<string, string>): Record<string, string> {
  const problems: Record<string, string> = {};
  const seen = new Map<string, string>();
  for (const p of plan.ports) {
    const key = portKey(p);
    const text = (ports[key] ?? "").trim();
    if (!text) continue;
    const n = Number(text);
    if (!/^\d+$/.test(text) || n < 1 || n > 65535) problems[key] = "Use a port from 1 to 65535, or leave it empty for any free one.";
    else if (plan.running && n === p.hostPort) problems[key] = `${plan.source} uses ${n}. Choose another.`;
    else {
      const slot = `${p.hostIp ?? ""}:${n}/${p.protocol}`;
      const other = seen.get(slot);
      if (other) problems[key] = `${other} uses ${n} too. Give each port its own.`;
      else seen.set(slot, key);
    }
  }
  return problems;
}

/** Every problem in the form, keyed by field: `name`, a port key, or `volume:<target>`. */
export function duplicateProblems(plan: DuplicatePlan, draft: DuplicateDraft, containers: readonly string[], volumes: readonly string[]): Record<string, string> {
  const problems: Record<string, string> = { ...portProblems(plan, draft.ports) };
  const name = containerNameProblem(draft.name, containers);
  if (name) problems.name = name;
  const fresh: string[] = [];
  for (const [target, choice] of Object.entries(draft.volumes)) {
    if (choice.mode === "share") continue;
    const problem = volumeNameProblem(choice.name, [...volumes, ...fresh]);
    if (problem) problems[`volume:${target}`] = fresh.includes(choice.name.trim()) ? "Another volume here has this name. Give each its own." : problem;
    fresh.push(choice.name.trim());
  }
  return problems;
}

/** The request for the backend from the form. */
export function duplicateRequest(plan: DuplicatePlan, draft: DuplicateDraft): DuplicateRequest {
  return {
    name: draft.name.trim(),
    ports: plan.ports.map((p) => {
      const text = (draft.ports[portKey(p)] ?? "").trim();
      return { containerPort: p.containerPort, protocol: p.protocol, hostPort: text ? Number(text) : null };
    }),
    volumes: Object.entries(draft.volumes).map(([target, choice]) => ({ target, mode: choice.mode, name: choice.mode === "share" ? null : choice.name.trim() })),
    start: draft.start,
  };
}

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
  const label: Record<ContainerOp, (name: string) => string> = {
    rename: (n) => `Rename ${n}…`,
    duplicate: (n) => `Duplicate ${n}…`,
    commit: (n) => `Commit ${n} to an Image…`,
    export: (n) => `Export ${n}'s Filesystem…`,
  };
  const ops = CONTAINER_OPS.filter((op) => opSupport(info, op).ok);
  const shown = containers.filter((c) => typed || c.id === onScreen || c.name === onScreen || (!!onScreen && c.id.startsWith(onScreen)));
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
