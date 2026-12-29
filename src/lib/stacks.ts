/**
 * Parallel stacks (Labs flag `parallel-stacks`, docs/specs/w3-parallel-stacks.md): a compose file in
 * a linked git worktree runs as a stack of its own, named `<project>-<branch>`, with host ports of its
 * own. The app list carries each app's checkout and stack (`AppModel.git`, `AppModel.stack`), so the
 * Apps page groups stacks under their repository without another call.
 */
import { Channel } from "@tauri-apps/api/core";
import { call, type AppModel, type EngineKind } from "./api";
import { t } from "./i18n";

/** One published port of a stack: the port its compose file asks for, and the one it has here. */
export interface StackPort {
  service: string;
  /** The port inside the container. */
  container: number;
  protocol: string;
  /** Which of the service's ports with this container port and protocol it is; 0 when left out. */
  nth?: number;
  /** The host port the compose file asks for. */
  requested: number;
  /** The host port the stack publishes it on, on 127.0.0.1 unless the file names an address. */
  host: number;
}

export interface Stack {
  /** The project name the compose file gives. */
  base: string;
  /** The repository's main folder. */
  repo: string;
  repoName: string;
  /** The worktree's folder. */
  worktree: string;
  /** The branch it's on, or the worktree's name while HEAD is detached. */
  branch: string;
  ports: StackPort[];
  /** With local domains on, each service's name under .localhost. */
  domains: { service: string; name: string }[];
  /** The worktree's folder is gone. */
  missing: boolean;
}

/** The git checkout an app's compose file is in. */
export interface Checkout {
  repo: string;
  /** The repository's folder as the file system compares it, to group by. */
  repoKey: string;
  repoName: string;
  /** A linked worktree's folder; null in the main checkout. */
  worktree: string | null;
  branch: string | null;
}

/** A stack's Compose override in Quayside's data folder, and the command that runs the stack with it. */
export interface OverrideFile {
  path: string;
  command: string;
}

export const stacksApi = {
  /** Writes the stack's Compose override and returns the `docker compose` command that uses it. */
  override: (file: string) => call<OverrideFile>("stack_override", { file }),
  /** Removes a stack's containers, networks and volumes, then forgets it. */
  remove: (engine: EngineKind, name: string, jobId: string, onOutput: (line: string) => void) => {
    const channel = new Channel<string>();
    channel.onmessage = onOutput;
    return call<void>("stack_remove", { engine, name, jobId, onOutput: channel });
  },
};

/** A repository with at least one stack: its main checkout's app first, then its stacks. */
export interface RepoBay {
  key: string;
  name: string;
  repo: string;
  apps: AppModel[];
  stacks: number;
  /** Apps in it with something running. */
  running: number;
}

/**
 * Groups apps by repository. Each repository with a stack gets a bay: its main checkout's app first,
 * then its stacks in the order given. Every other app stays in `rest`, in the order given.
 */
export function bayApps(apps: AppModel[]): { bays: RepoBay[]; rest: AppModel[] } {
  const keys = new Set(apps.flatMap((a) => (a.stack && a.git ? [a.git.repoKey] : [])));
  if (keys.size === 0) return { bays: [], rest: apps };
  const bays = new Map<string, RepoBay>();
  const rest: AppModel[] = [];
  for (const app of apps) {
    const git = app.git;
    if (!git || !keys.has(git.repoKey)) {
      rest.push(app);
      continue;
    }
    const bay = bays.get(git.repoKey) ?? { key: git.repoKey, name: git.repoName, repo: git.repo, apps: [], stacks: 0, running: 0 };
    bay.apps.push(app);
    if (app.stack) bay.stacks += 1;
    if (app.running > 0) bay.running += 1;
    bays.set(git.repoKey, bay);
  }
  for (const bay of bays.values()) bay.apps.sort((a, b) => Number(!!a.stack) - Number(!!b.stack));
  return { bays: [...bays.values()].sort((a, b) => a.name.localeCompare(b.name) || a.repo.localeCompare(b.repo)), rest };
}

/** `web 3000 → 43000`: what a stack did with one port, in words a screen reader reads as "moved to". */
export function portMove(p: StackPort): { service: string; from: number; to: number; label: string } {
  return { service: p.service, from: p.requested, to: p.host, label: t("stacks.portMove.label", "{{service}} {{from}}, moved to {{to}}", { service: p.service, from: String(p.requested), to: String(p.host) }) };
}

/** The ports a stack publishes, once per service and port, in the order its file lists them. */
export function stackPorts(stack: Pick<Stack, "ports">): StackPort[] {
  return stack.ports.filter((p) => !p.nth);
}

/** A file in a linked worktree that runs as the file says, because Parallel stacks is off. */
export function worktreeWithoutStack(app: Pick<AppModel, "git" | "stack">): boolean {
  return !!app.git?.worktree && !app.stack;
}
