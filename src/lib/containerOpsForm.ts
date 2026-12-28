import type { Container, Image } from "./api";
import type { DuplicatePlan, DuplicateRequest, MountMode, PlannedPort } from "./containerOps";
import { formatBytes, pluralize } from "./format";
import { gpusLabel } from "./gpus";
import { restartPolicyLabel } from "./inspect";

/**
 * What the Rename, Commit and Duplicate dialogs check and build (docs/specs/w1-container-ops.md).
 * Kept apart from containerOps.ts, which the menus load at startup, since only the dialogs need it.
 */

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
  gpus: "GPUs",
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
        : key === "gpus" ? gpusLabel(value === "all" ? "all" : /^\d+$/.test(value) ? Number(value) : value.split(","))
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
