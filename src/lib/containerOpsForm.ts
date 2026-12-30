import type { Container, Image } from "./api";
import type { DuplicateChanges, DuplicatePlan, DuplicateRequest, MountMode, PlannedPort } from "./containerOps";
import { formatBytes } from "./format";
import { gpusLabel } from "./gpus";
import { t } from "./i18n";
import { restartPolicyLabel } from "./inspect";

/**
 * What the Rename, Commit and Duplicate dialogs check and build (docs/specs/w1-container-ops.md).
 * Kept apart from containerOps.ts, which the menus load at startup, since only the dialogs need it.
 */

const NAME = /^[A-Za-z0-9][A-Za-z0-9_.-]*$/;

/** What's wrong with a container name, as the engines check it, or null. */
export function containerNameProblem(value: string, taken: readonly string[], current?: string): string | null {
  const name = value.trim();
  if (!name) return t("containerOpsForm.containerName.empty", "Enter a name.");
  if (!NAME.test(name)) return t("containerOpsForm.containerName.format", "Start with a letter or number, then use letters, numbers, _ . and -.");
  if (name.length > 128) return t("containerOpsForm.containerName.tooLong", "Keep it to 128 characters or fewer.");
  if (name === current) return t("containerOpsForm.containerName.same", "That's its name now.");
  if (taken.includes(name)) return t("containerOpsForm.containerName.taken", "A container named {{name}} already exists.", { name });
  return null;
}

/** What's wrong with a volume name for the copy, or null. */
export function volumeNameProblem(value: string, taken: readonly string[]): string | null {
  const name = value.trim();
  if (!name) return t("containerOpsForm.volumeName.empty", "Enter a name for the new volume.");
  if (!NAME.test(name)) return t("containerOpsForm.volumeName.format", "Start with a letter or number, then use letters, numbers, _ . and -.");
  if (taken.includes(name)) return t("containerOpsForm.volumeName.taken", "A volume named {{name}} already exists.", { name });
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
  get image() { return t("containerOpsForm.keptLabel.image", "Image"); },
  get env() { return t("containerOpsForm.keptLabel.env", "Environment"); },
  get labels() { return t("containerOpsForm.keptLabel.labels", "Labels"); },
  get entrypoint() { return t("containerOpsForm.keptLabel.entrypoint", "Entrypoint"); },
  get command() { return t("containerOpsForm.keptLabel.command", "Command"); },
  get user() { return t("containerOpsForm.keptLabel.user", "User"); },
  get workdir() { return t("containerOpsForm.keptLabel.workdir", "Working folder"); },
  get hostname() { return t("containerOpsForm.keptLabel.hostname", "Hostname"); },
  get terminal() { return t("containerOpsForm.keptLabel.terminal", "Terminal"); },
  get health() { return t("containerOpsForm.keptLabel.health", "Health check"); },
  get restart() { return t("containerOpsForm.keptLabel.restart", "Restart policy"); },
  get limits() { return t("containerOpsForm.keptLabel.limits", "Limits"); },
  get networks() { return t("containerOpsForm.keptLabel.networks", "Networks"); },
  get dns() { return t("containerOpsForm.keptLabel.dns", "DNS"); },
  get hosts() { return t("containerOpsForm.keptLabel.hosts", "Hosts"); },
  get capabilities() { return t("containerOpsForm.keptLabel.capabilities", "Capabilities"); },
  get runtime() { return t("containerOpsForm.keptLabel.runtime", "Runtime"); },
  get gpus() { return t("containerOpsForm.keptLabel.gpus", "GPUs"); },
  get init() { return t("containerOpsForm.keptLabel.init", "Init process"); },
  get privileged() { return t("containerOpsForm.keptLabel.privileged", "Privileged"); },
  get readOnly() { return t("containerOpsForm.keptLabel.readOnly", "Read-only files"); },
};

/** What the copy keeps, as the dialog lists it: CPUs and memory joined as Limits, and the networks it joins. */
export function keptFacts(plan: Pick<DuplicatePlan, "kept" | "networks">): { key: string; label: string; value: string }[] {
  const facts: { key: string; label: string; value: string }[] = [];
  const limits: string[] = [];
  for (const { key, value } of plan.kept) {
    if (key === "cpus") limits.push(t("containerOpsForm.keptFacts.cpus", { one: "{{cpus}} CPU", other: "{{cpus}} CPUs" }, { count: Number(value), cpus: value }));
    else if (key === "memory") limits.push(formatBytes(Number(value)));
    else {
      const shown =
        key === "env" ? t("containerOpsForm.keptFacts.variables", { one: "{{count}} variable", other: "{{count}} variables" }, { count: Number(value) })
        : key === "labels" ? t("containerOpsForm.keptFacts.labels", { one: "{{count}} label", other: "{{count}} labels" }, { count: Number(value) })
        : key === "restart" ? (restartPolicyLabel[value] ?? value)
        : key === "terminal" ? t("containerOpsForm.keptFacts.interactive", "Interactive")
        : key === "gpus" ? gpusLabel(value === "all" ? "all" : /^\d+$/.test(value) ? Number(value) : value.split(","))
        : value || t("containerOpsForm.keptFacts.on", "On");
      facts.push({ key, label: KEPT_LABELS[key] ?? key, value: shown });
    }
  }
  if (limits.length) facts.push({ key: "limits", label: KEPT_LABELS.limits, value: limits.join(" · ") });
  if (plan.networks.length) facts.push({ key: "networks", label: KEPT_LABELS.networks, value: plan.networks.join(", ") });
  return facts;
}

export const portKey = (p: Pick<PlannedPort, "containerPort" | "protocol">) => `${p.containerPort}/${p.protocol}`;

/** The form's starting values: the plan's name and free ports, every named volume shared under a free name of its own, and the changes Duplicate with This Changed offered (by id). */
export function duplicateDraft(plan: DuplicatePlan, changes: readonly string[] = []) {
  return {
    name: plan.name,
    ports: Object.fromEntries(plan.ports.map((p) => [portKey(p), p.suggested ? String(p.suggested) : ""])) as Record<string, string>,
    volumes: Object.fromEntries(plan.mounts.filter((m) => m.kind === "volume").map((m) => [m.target, { mode: "share" as MountMode, name: m.newName ?? "" }])) as Record<
      string,
      { mode: MountMode; name: string }
    >,
    start: plan.running,
    changes: [...changes],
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
    if (!/^\d+$/.test(text) || n < 1 || n > 65535) problems[key] = t("containerOpsForm.portProblem.range", "Use a port from 1 to 65535, or leave it empty for any free one.");
    else if (plan.running && n === p.hostPort) problems[key] = t("containerOpsForm.portProblem.inUse", "{{container}} uses {{port}}. Choose another.", { container: plan.source, port: String(n) });
    else {
      const slot = `${p.hostIp ?? ""}:${n}/${p.protocol}`;
      const other = seen.get(slot);
      if (other) problems[key] = t("containerOpsForm.portProblem.twice", "{{otherPort}} uses {{port}} too. Give each port its own.", { otherPort: other, port: String(n) });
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
    if (problem) problems[`volume:${target}`] = fresh.includes(choice.name.trim()) ? t("containerOpsForm.volumeProblem.duplicate", "Another volume here has this name. Give each its own.") : problem;
    fresh.push(choice.name.trim());
  }
  return problems;
}

/** The request for the backend from the form. */
export function duplicateRequest(plan: DuplicatePlan, draft: DuplicateDraft): DuplicateRequest {
  const changes = duplicateChanges(draft.changes);
  return {
    name: draft.name.trim(),
    ports: plan.ports.map((p) => {
      const text = (draft.ports[portKey(p)] ?? "").trim();
      return { containerPort: p.containerPort, protocol: p.protocol, hostPort: text ? Number(text) : null };
    }),
    volumes: Object.entries(draft.volumes).map(([target, choice]) => ({ target, mode: choice.mode, name: choice.mode === "share" ? null : choice.name.trim() })),
    start: draft.start,
    ...(hasChanges(changes) ? { changes } : {}),
  };
}

// ───────────── Duplicate with This Changed ─────────────

/** What Duplicate can leave out of a copy (`engine::ops::duplicate::apply_changes`). */
const DROPPABLE = ["privileged", "init", "readOnly", "securityOpt", "sysctls", "devices"];

/** The changes a Portability finding's ids ask for (`loopback`, `drop:init`, `restart:always`); ids Duplicate can't make are left out. */
export function duplicateChanges(ids: readonly string[]): DuplicateChanges {
  const changes: DuplicateChanges = { loopback: false, drop: [], restart: null };
  for (const id of ids) {
    const at = id.indexOf(":");
    const [kind, value] = at < 0 ? [id, ""] : [id.slice(0, at), id.slice(at + 1)];
    if (id === "loopback") changes.loopback = true;
    else if (kind === "drop" && DROPPABLE.includes(value) && !changes.drop.includes(value)) changes.drop.push(value);
    else if (kind === "restart" && RESTART_POLICIES.includes(value)) changes.restart = value;
  }
  return changes;
}

const RESTART_POLICIES = ["no", "always", "unless-stopped", "on-failure"];

/** The ids Duplicate can make, in the order the dialog lists them. */
export function offeredChanges(ids: readonly string[]): string[] {
  const changes = duplicateChanges(ids);
  return [...(changes.loopback ? ["loopback"] : []), ...changes.drop.map((d) => `drop:${d}`), ...(changes.restart ? [`restart:${changes.restart}`] : [])];
}

export function hasChanges(changes: DuplicateChanges | null | undefined): changes is DuplicateChanges {
  return !!changes && (changes.loopback || changes.drop.length > 0 || changes.restart !== null);
}

// i18n-ignore-start: compose keys, as a compose file spells them
const SETTING_NAMES: Record<string, string> = {
  privileged: "privileged: true",
  init: "init: true",
  readOnly: "read_only: true",
  securityOpt: "security_opt",
  sysctls: "sysctls",
  devices: "devices",
};
// i18n-ignore-end

/** A setting Duplicate leaves out, as a compose file spells it. */
export function settingName(setting: string): string {
  return SETTING_NAMES[setting] ?? setting;
}
