/**
 * Storage's WSL disks and WSL memory, and Settings > WSL memory (docs/specs/w2-wsl-doctor.md): every
 * disk WSL keeps with what it takes on the drive against what it holds, the memory WSL's VMs hold,
 * and .wslconfig, answered from memory so Compact Now, Make Sparse, Reclaim Now and saving
 * .wslconfig play out. Plans follow `src-tauri/src/wsldoctor/actions.rs` step for step.
 */
import type { DiffLine } from "../../../src/lib/ai";
import type { EngineErrorPayload, EngineKind } from "../../../src/lib/api";
import type { Insight } from "../../../src/lib/insights";
import type {
  ConfigChange,
  ConfigPreview,
  DiskAction,
  DiskDone,
  DiskPlan,
  ManualStep,
  PlanItem,
  Reclaim,
  Reclaimed,
  RestartPlan,
  Stopping,
  WslBreakdown,
  WslConfig,
  WslDisk,
  WslVm,
} from "../../../src/lib/wsldoctor";
import { job, sender, type Args, type Handler } from "../plumbing";
import { onLinux, onMac, scenario } from "../world";

const id = "w2-wsl-doctor";
export const scenarios = {
  [`${id}-off`]: "WSL isn't running: disks show what was used inside when last read, and WSL holds none of this PC's memory.",
  [`${id}-empty`]: "WSL keeps no disks on this PC yet.",
  [`${id}-error`]: "Measuring WSL's disks fails.",
  [`${id}-slow`]: "Looking inside the running distros takes 4 seconds, so the sizes on the drive show first.",
  [`${id}-declined`]: "Windows' administrator prompt is declined, so Compact Now changes nothing.",
  [`${id}-old-wsl`]: "This WSL is too old to make a disk sparse, so Make Sparse says to update it.",
  [`${id}-no-config`]: "This PC has no .wslconfig yet, so saving creates one.",
  [`${id}-docker-desktop`]: "Docker Desktop's data disk is here too, with the steps to shrink it yourself.",
  [`${id}-insights`]: "The AI page has both WSL insights: WSL Containers' session disk can shrink, and WSL holds far more memory than its containers use.",
};
const is = (name: string) => scenario === `${id}-${name}`;

const GB = 1_000_000_000;
const GIB = 2 ** 30;
const MIB = 2 ** 20;
const HOUR = 3_600_000;

const HOME = "C:\\Users\\you";
const SESSION = "wslc-cli-you";
const DOCKER = "Ubuntu-24.04";
const K3S = "quayside-k3s";
const PODMAN = "podman-machine-default";
const TOOL = "Optimize-VHD";
const HOST_MEMORY = 32 * GIB;
const ELSEWHERE = "WSL runs only on Windows.";

const fail = (code: EngineErrorPayload["code"], message: string, detail: string | null = null): Promise<never> => Promise.reject({ code, message, detail } satisfies EngineErrorPayload);
const later = <T>(ms: number, value: () => T) => new Promise<T>((resolve) => window.setTimeout(() => resolve(value()), ms));

/** About what compacting frees: the file, less what's used, a 5% margin and 256 MiB (`measure::reclaimable`). */
function reclaimable(onDisk: number, used: number | null): number | null {
  return used == null ? null : Math.max(0, onDisk - (used + Math.floor(used / 20) + 256 * MIB));
}

const listOf = (names: string[]) => (names.length <= 1 ? (names[0] ?? "") : `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`);
const fileName = (path: string) => path.split(/[\\/]/).pop() ?? path;

// ───────────── The world ─────────────

interface Kept {
  id: string;
  owner: WslDisk["owner"];
  role: WslDisk["role"];
  label: string;
  distro: string;
  path: string;
  onDisk: number;
  sparse: boolean;
  /** What `df` inside says now. */
  used: number | null;
  limit: number | null;
  managed: boolean;
}

const off = is("off");
/** WSL distros running now. */
const running = new Set<string>(off ? [] : [DOCKER, K3S, "Alpine", ...(is("docker-desktop") ? ["docker-desktop"] : [])]);
let sessionUp = !off;

const kept: Kept[] = is("empty")
  ? []
  : [
      {
        id: `wslc:${SESSION}`,
        owner: "wslc",
        role: "session",
        label: "WSL Containers",
        distro: SESSION,
        path: `${HOME}\\AppData\\Local\\wslc\\sessions\\${SESSION}\\storage.vhdx`,
        onDisk: 18.6 * GB,
        sparse: false,
        used: 4.6 * GB,
        limit: 1007 * GB,
        managed: true,
      },
      { id: "distro:Alpine", owner: "distro", role: "system", label: "Alpine", distro: "Alpine", path: `${HOME}\\AppData\\Local\\wsl\\{4c1d07}\\ext4.vhdx`, onDisk: 0.42 * GB, sparse: false, used: 0.19 * GB, limit: 1007 * GB, managed: false },
      { id: "distro:Debian", owner: "distro", role: "system", label: "Debian", distro: "Debian", path: `${HOME}\\AppData\\Local\\wsl\\{9e2f44}\\ext4.vhdx`, onDisk: 6.8 * GB, sparse: false, used: 3.1 * GB, limit: 1007 * GB, managed: false },
      ...(is("docker-desktop")
        ? [
            {
              id: "docker-desktop:docker_data",
              owner: "dockerDesktop",
              role: "data",
              label: "Docker Desktop",
              distro: "docker-desktop",
              path: `${HOME}\\AppData\\Local\\Docker\\wsl\\disk\\docker_data.vhdx`,
              onDisk: 61.4 * GB,
              sparse: false,
              used: null,
              limit: null,
              managed: false,
            } satisfies Kept,
          ]
        : []),
      {
        id: `podman:${PODMAN}`,
        owner: "podman",
        role: "system",
        label: "Podman",
        distro: PODMAN,
        path: `${HOME}\\.local\\share\\containers\\podman\\machine\\wsl\\wsldist\\${PODMAN}\\ext4.vhdx`,
        onDisk: 4.3 * GB,
        sparse: false,
        used: 2.1 * GB,
        limit: 1007 * GB,
        managed: true,
      },
      { id: "kubernetes:system", owner: "kubernetes", role: "system", label: "Kubernetes", distro: K3S, path: `${HOME}\\.quayside\\k3s\\ext4.vhdx`, onDisk: 3.9 * GB, sparse: false, used: 2.4 * GB, limit: 1007 * GB, managed: true },
      { id: "docker:system", owner: "docker", role: "system", label: "Docker Engine", distro: DOCKER, path: `${HOME}\\AppData\\Local\\wsl\\{ba83c1}\\ext4.vhdx`, onDisk: 9.1 * GB, sparse: false, used: 7.3 * GB, limit: 1007 * GB, managed: true },
      // As Storage's data disks say: near its limit, so there's little to free.
      { id: "docker:data", owner: "docker", role: "data", label: "Docker Engine", distro: DOCKER, path: `${HOME}\\AppData\\Local\\wsl\\{ba83c1}\\quayside-data.vhdx`, onDisk: 29.4 * GB, sparse: false, used: 28.7 * GB, limit: 32 * GB, managed: true },
    ];

/** What a look inside read, by disk, and when: Podman's from when its machine last ran. */
const seen = new Map<string, { used: number; limit: number | null; at: number }>([[`podman:${PODMAN}`, { used: 2.1 * GB, limit: 1007 * GB, at: Date.now() - 2 * HOUR }]]);
if (off) for (const k of kept.filter((k) => k.owner !== "podman" && k.used != null)) seen.set(k.id, { used: k.used!, limit: k.limit, at: Date.now() - 3 * HOUR });
/** Which distros ran at the last look inside; the quick look starts from it, as the app does. */
let lastRunning: string[] = [];

const memory = {
  wsl: { held: 7.9 * GIB, total: 11.7 * GIB, used: 3.2 * GIB, cache: 4.3 * GIB },
  // Settings > Engine resources gives WSL Containers 8 GB.
  wslc: { held: 2.4 * GIB, total: 7.7 * GIB, used: 1.5 * GIB, cache: 0.7 * GIB },
};
const DISTRO_MEMORY: Record<string, number> = { Alpine: 41 * MIB, [K3S]: 1.3 * GIB, [DOCKER]: 2.2 * GIB };

// ───────────── .wslconfig ─────────────

const CONFIG_PATH = `${HOME}\\.wslconfig`;
let configText: string | null = is("no-config")
  ? null
  : ["# Settings for every WSL 2 distro: https://learn.microsoft.com/windows/wsl/wsl-config", "[wsl2]", "processors=8", "# Leave room for Visual Studio", "memory=12GB", "networkingMode=mirrored", ""].join("\n");

/** The lines of `section`, as [index, key, value]. */
function entries(lines: string[], section: string): [number, string, string][] {
  const out: [number, string, string][] = [];
  let current = "";
  lines.forEach((line, i) => {
    const t = line.trim();
    const header = /^\[([^\]]+)\]/.exec(t);
    if (header) current = header[1].trim().toLowerCase();
    else if (current === section && t && !t.startsWith("#") && !t.startsWith(";") && t.includes("=")) {
      const [key, ...rest] = t.split("=");
      out.push([i, key.trim(), rest.join("=").split("#")[0].trim()]);
    }
  });
  return out;
}

function get(text: string | null, section: string, key: string): string | null {
  if (!text) return null;
  const found = entries(text.split("\n"), section).filter(([, k]) => k.toLowerCase() === key.toLowerCase());
  return found.length ? found[found.length - 1][2] : null;
}

/** Sets or removes `key` in `section`, keeping every other line as it was (`wslconfig::set`). */
function set(text: string, section: string, key: string, value: string | null): string {
  const lines = text.split("\n");
  const found = entries(lines, section).filter(([, k]) => k.toLowerCase() === key.toLowerCase());
  if (found.length) {
    for (const [i] of [...found].reverse()) {
      if (value == null) lines.splice(i, 1);
      else lines[i] = `${key}=${value}`;
    }
    return lines.join("\n");
  }
  if (value == null) return text;
  const start = lines.findIndex((l) => l.trim().toLowerCase() === `[${section}]`);
  if (start >= 0) {
    let end = start + 1;
    while (end < lines.length && !/^\s*\[/.test(lines[end])) end++;
    while (end > start + 1 && !lines[end - 1].trim()) end--;
    lines.splice(end, 0, `${key}=${value}`);
    return lines.join("\n");
  }
  const body = lines.join("\n").replace(/\n*$/, "");
  return `${body ? `${body}\n\n` : ""}[${section}]\n${key}=${value}\n`;
}

const sizeText = (bytes: number) => (bytes % GIB === 0 ? `${bytes / GIB}GB` : `${Math.ceil(bytes / MIB)}MB`);

function apply(text: string, change: ConfigChange): string {
  let out = text;
  if (change.memoryBytes != null) out = set(out, "wsl2", "memory", change.memoryBytes > 0 ? sizeText(change.memoryBytes) : null);
  if (change.reclaim != null) out = set(out, "experimental", "autoMemoryReclaim", change.reclaim === "default" ? null : change.reclaim);
  return out;
}

function parseSize(text: string | null): number | null {
  const m = text ? /^(\d+(?:\.\d+)?)\s*([KMGT]?)B?$/i.exec(text.trim()) : null;
  if (!m) return null;
  const scale = { "": 1, K: 2 ** 10, M: MIB, G: GIB, T: 2 ** 40 }[m[2].toUpperCase() as "" | "K" | "M" | "G" | "T"];
  return Math.round(Number(m[1]) * scale);
}

function config(): WslConfig {
  const memoryText = get(configText, "wsl2", "memory");
  const reclaimText = get(configText, "experimental", "autoMemoryReclaim");
  const reclaim = (["disabled", "gradual", "dropCache"] as Reclaim[]).find((r) => r.toLowerCase() === reclaimText?.toLowerCase());
  const sparse = get(configText, "experimental", "sparseVhd");
  return {
    path: CONFIG_PATH,
    exists: configText != null,
    memoryBytes: parseSize(memoryText),
    memoryText,
    reclaim: reclaim ?? "dropCache",
    reclaimSet: reclaim != null,
    sparseVhd: sparse == null ? null : sparse.toLowerCase() === "true",
    hostMemoryBytes: HOST_MEMORY,
    problem: null,
  };
}

/** A line diff with three lines of context, as `ai::fix::diff` gives it: removed lines before added ones. */
function diff(before: string, after: string): DiffLine[] {
  const lines = (text: string) => (text ? text.replace(/\n$/, "").split("\n") : []);
  const a = lines(before);
  const b = lines(after);
  const lcs = a.map(() => new Array<number>(b.length + 1).fill(0));
  lcs.push(new Array<number>(b.length + 1).fill(0));
  for (let i = a.length - 1; i >= 0; i--) for (let j = b.length - 1; j >= 0; j--) lcs[i][j] = a[i] === b[j] ? lcs[i + 1][j + 1] + 1 : Math.max(lcs[i + 1][j], lcs[i][j + 1]);
  const all: DiffLine[] = [];
  let i = 0;
  let j = 0;
  while (i < a.length || j < b.length) {
    if (i < a.length && j < b.length && a[i] === b[j]) all.push({ kind: "context", old: ++i, new: ++j, text: a[i - 1] });
    else if (i < a.length && (j >= b.length || lcs[i + 1][j] >= lcs[i][j + 1])) all.push({ kind: "remove", old: ++i, new: null, text: a[i - 1] });
    else all.push({ kind: "add", old: null, new: ++j, text: b[j - 1] });
  }
  const near = (k: number) => all.slice(Math.max(0, k - 3), k + 4).some((l) => l.kind !== "context");
  const out: DiffLine[] = [];
  all.forEach((line, k) => {
    if (near(k)) out.push(line);
    else if (out.length && out[out.length - 1].kind !== "gap") out.push({ kind: "gap", old: null, new: null, text: "" });
  });
  while (out.length && out[out.length - 1].kind === "gap") out.pop();
  return out;
}

const fingerprint = (text: string | null) => `demo-${(text ?? "").length}-${[...(text ?? "")].reduce((h, c) => (h * 31 + c.charCodeAt(0)) >>> 0, 7)}`;

// ───────────── The breakdown ─────────────

function disk(k: Kept, inside: boolean, now: number): WslDisk {
  const up = k.role === "session" ? sessionUp : (inside ? [...running] : lastRunning).includes(k.distro);
  const looks = inside && up && k.owner !== "dockerDesktop";
  if (looks && k.used != null) seen.set(k.id, { used: k.used, limit: k.limit, at: now });
  const earlier = seen.get(k.id);
  const used = looks ? k.used : (earlier?.used ?? null);
  const compact = k.managed
    ? { available: true, reason: null }
    : {
        available: false,
        reason:
          k.owner === "dockerDesktop"
            ? "Docker Desktop keeps this disk, so Quayside doesn't change it. The steps below shrink it."
            : "It's not one of Quayside's engines, so Quayside doesn't change it. The steps below shrink it.",
      };
  const makeSparse = !k.managed
    ? { available: false, reason: "It's not one of Quayside's engines, so Quayside doesn't change it." }
    : k.role === "session"
      ? { available: false, reason: "WSL Containers looks after its own disk. Compact Now shrinks it." }
      : k.role === "data"
        ? { available: false, reason: "Only a distro's own disk can be made sparse. Compact Now shrinks a data disk." }
        : k.sparse
          ? { available: false, reason: "It's sparse already, so it gives space back on its own." }
          : { available: true, reason: null };
  return {
    id: k.id,
    owner: k.owner,
    role: k.role,
    label: k.label,
    distro: k.distro,
    path: k.path,
    onDiskBytes: Math.round(k.onDisk),
    lengthBytes: Math.round(k.sparse ? k.onDisk * 3 : k.onDisk),
    sparse: k.sparse,
    running: up,
    usedBytes: used == null ? null : Math.round(used),
    limitBytes: looks ? k.limit : (earlier?.limit ?? null),
    usedAtMs: looks ? null : (earlier?.at ?? null),
    reclaimableBytes: reclaimable(k.onDisk, used),
    managed: k.managed,
    compact,
    makeSparse,
    manual: k.managed ? [] : manual(k),
  };
}

/** What you'd run to shrink a disk Quayside leaves alone (`manual_steps`). */
function manual(k: Kept): ManualStep[] {
  const out: ManualStep[] = [];
  if (k.owner === "dockerDesktop") out.push({ title: "Quit Docker Desktop", detail: "From its icon in the notification area, so it lets go of its disk.", command: null });
  out.push({ title: "Shut WSL down", detail: "Every WSL distro stops, so WSL lets go of the disk.", command: "wsl --shutdown" });
  if (k.owner === "distro" && k.role === "system" && !k.sparse) {
    out.push({ title: "Make it sparse", detail: "It then gives space back on its own as files are deleted. WSL calls this experimental.", command: `wsl --manage ${k.distro} --set-sparse true` });
  }
  out.push({ title: "Compact it, as administrator", detail: "In PowerShell run as administrator. Optimize-VHD comes with Hyper-V's PowerShell module.", command: `Optimize-VHD -Path '${k.path}' -Mode Full` });
  out.push({
    title: "Or compact it with diskpart",
    detail: "Without Hyper-V's module: in a terminal run as administrator, start diskpart, then type these.",
    command: `select vdisk file="${k.path}"\nattach vdisk readonly\ncompact vdisk\ndetach vdisk\nexit`,
  });
  return out;
}

function vms(inside: boolean): WslVm[] {
  const names = inside ? [...running] : lastRunning;
  const out: WslVm[] = [];
  if (running.size > 0) {
    const ours = names.filter((n) => n === DOCKER || n === K3S || n.startsWith("podman-"));
    const limit = config().memoryBytes;
    out.push({
      id: "wsl",
      kind: "wsl",
      label: "WSL",
      process: "vmmemWSL",
      running: true,
      heldBytes: Math.round(memory.wsl.held),
      inside: inside ? { totalBytes: Math.round(memory.wsl.total), usedBytes: Math.round(memory.wsl.used), cacheBytes: Math.round(memory.wsl.cache), freeBytes: Math.round(memory.wsl.total - memory.wsl.used - memory.wsl.cache) } : null,
      distros: names.map((name) => ({
        name,
        owner: name === DOCKER ? "docker" : name === K3S ? "kubernetes" : name.startsWith("podman-") ? "podman" : name === "docker-desktop" ? "dockerDesktop" : "distro",
        usedBytes: inside && DISTRO_MEMORY[name] != null ? Math.round(DISTRO_MEMORY[name]) : null,
      })),
      limitBytes: limit ?? HOST_MEMORY / 2,
      limitSet: limit != null,
      reclaim: ours.length
        ? { available: true, reason: null }
        : { available: false, reason: "Quayside gives memory back from inside its own distros, and none is running. Give memory back below lets WSL do it on its own." },
    });
  }
  if (sessionUp) {
    out.push({
      id: `wslc:${SESSION}`,
      kind: "wslc",
      label: "WSL Containers",
      process: `vmmem${SESSION}`,
      running: true,
      heldBytes: Math.round(memory.wslc.held),
      inside: inside ? { totalBytes: Math.round(memory.wslc.total), usedBytes: Math.round(memory.wslc.used), cacheBytes: Math.round(memory.wslc.cache), freeBytes: Math.round(memory.wslc.total - memory.wslc.used - memory.wslc.cache) } : null,
      distros: [],
      limitBytes: 8 * GIB,
      limitSet: true,
      reclaim: { available: true, reason: null },
    });
  }
  return out;
}

function breakdown(inside: boolean): WslBreakdown {
  const now = Date.now();
  const result: WslBreakdown = {
    disks: kept.map((k) => disk(k, inside, now)),
    vms: vms(inside),
    config: config(),
    running: inside ? [...running] : lastRunning,
    inside,
    measuredMs: now,
    tookMs: inside ? 1240 : 31,
  };
  if (inside) lastRunning = [...running];
  return result;
}

// ───────────── Plans ─────────────

type Step =
  | { kind: "approve" }
  | { kind: "stopDocker" | "startDocker" | "stopMachine" | "startMachine" | "terminate" | "setSparse"; distro: string }
  | { kind: "stopCluster" | "startCluster" | "compact" | "stopSession" | "startSession" }
  | { kind: "trim"; where: "distro" | "session"; name: string; mount: string }
  | { kind: "detach"; distro: string }
  | { kind: "shutdown"; others: string[] };

function steps(k: Kept, action: DiskAction): Step[] | string {
  if (!k.managed) return "Quayside changes only its engines' disks. The steps on the page shrink this one.";
  const up = k.role === "session" ? sessionUp : running.has(k.distro);
  const others = [...running].filter((r) => r !== k.distro);
  const restarts: Step[] = others.flatMap((name): Step[] => (name === DOCKER ? [{ kind: "startDocker", distro: name }] : name === K3S ? [{ kind: "startCluster" }] : name.startsWith("podman-") ? [{ kind: "startMachine", distro: name }] : []));
  const stop = (): Step[] => (k.owner === "docker" ? [{ kind: "stopDocker", distro: k.distro }, { kind: "terminate", distro: k.distro }] : k.owner === "kubernetes" ? [{ kind: "stopCluster" }] : [{ kind: "stopMachine", distro: k.distro }]);
  const start = (): Step => (k.owner === "docker" ? { kind: "startDocker", distro: k.distro } : k.owner === "kubernetes" ? { kind: "startCluster" } : { kind: "startMachine", distro: k.distro });
  if (action === "sparse") {
    if (k.role !== "system") return "Only a distro's own disk can be made sparse. Compact Now shrinks this one.";
    if (k.sparse) return "It's sparse already, so it gives space back on its own.";
    return [...(up ? stop() : []), { kind: "shutdown", others }, { kind: "setSparse", distro: k.distro }, ...(up ? [start()] : []), ...restarts];
  }
  if (k.role === "session")
    return [{ kind: "approve" }, ...(up ? ([{ kind: "trim", where: "session", name: k.distro, mount: "/var/lib/docker" }, { kind: "stopSession" }] as Step[]) : []), { kind: "compact" }, ...(up ? ([{ kind: "startSession" }] as Step[]) : [])];
  if (k.role === "data")
    return [
      { kind: "approve" },
      ...(up ? ([{ kind: "stopDocker", distro: k.distro }, { kind: "trim", where: "distro", name: k.distro, mount: "/mnt/quayside-data" }] as Step[]) : []),
      { kind: "detach", distro: k.distro },
      { kind: "compact" },
      ...(up ? ([{ kind: "startDocker", distro: k.distro }] as Step[]) : []),
    ];
  return [{ kind: "approve" }, ...(up ? ([{ kind: "trim", where: "distro", name: k.distro, mount: "/" }, ...stop()] as Step[]) : []), { kind: "shutdown", others }, { kind: "compact" }, ...(up ? [start()] : []), ...restarts];
}

function item(s: Step, k: Kept): PlanItem {
  switch (s.kind) {
    case "approve":
      return { kind: "approve", title: "Ask Windows for administrator approval", command: null, detail: "Decline Windows' prompt and nothing changes." };
    case "stopDocker":
      return { kind: "stop", title: `Stop Docker Engine in ${s.distro}`, command: `wsl -d ${s.distro} -u root -- systemctl stop docker.socket docker.service containerd.service`, detail: "Its running containers stop; ones with a restart policy start again after." };
    case "stopCluster":
      return { kind: "stop", title: "Stop Kubernetes", command: `wsl --terminate ${K3S}`, detail: "Everything the cluster runs stops." };
    case "stopMachine":
      return { kind: "stop", title: `Stop the ${s.distro} machine`, command: `podman machine stop ${s.distro}`, detail: "Its running containers stop." };
    case "stopSession":
      return { kind: "stop", title: "Stop WSL Containers' session", command: `wslc --session ${SESSION} system session terminate`, detail: "Its running containers stop; ones with a restart policy start again after." };
    case "trim":
      return {
        kind: "trim",
        title: `Trim ${s.mount}`,
        command: s.where === "session" ? `wslc --session ${s.name} system session run fstrim -v ${s.mount}` : `wsl -d ${s.name} -u root --exec fstrim -v ${s.mount}`,
        detail: "Tells the disk which blocks deleted files left free, so compacting can give them back.",
      };
    case "detach":
      return { kind: "detach", title: "Let go of the data disk", command: null, detail: `Unmounts it inside the distro, then detaches it: wsl --unmount ${k.path}` };
    case "terminate":
      return { kind: "stop", title: `Stop ${s.distro}`, command: `wsl --terminate ${s.distro}`, detail: "Anything else running in it stops too." };
    case "shutdown":
      return {
        kind: "shutdown",
        title: "Shut WSL down",
        command: "wsl --shutdown",
        detail: s.others.length ? `WSL keeps a distro's disk open until it shuts down, so ${listOf(s.others)} stop too.` : "WSL keeps a distro's disk open until it shuts down. Nothing else is running in WSL.",
      };
    case "compact":
      return { kind: "compact", title: `Compact ${fileName(k.path)}`, command: null, detail: `With ${TOOL}, as administrator. It can take a few minutes.` };
    case "setSparse":
      return { kind: "sparse", title: "Make the disk sparse", command: `wsl --manage ${s.distro} --set-sparse true`, detail: "From now on it gives space back on its own as files are deleted." };
    case "startDocker":
      return { kind: "start", title: `Start Docker Engine in ${s.distro}`, command: `wsl -d ${s.distro} -u root -- systemctl start docker`, detail: "With its data disk, when it has one." };
    case "startCluster":
      return { kind: "start", title: "Start Kubernetes", command: null, detail: "The cluster's workloads start again." };
    case "startMachine":
      return { kind: "start", title: `Start the ${s.distro} machine`, command: `podman machine start ${s.distro}`, detail: "Its containers with a restart policy start again." };
    case "startSession":
      return { kind: "start", title: "Start WSL Containers", command: "wslc list", detail: "Its session starts again for the next command." };
  }
}

/** What Activity says while a step runs (`Step::doing`). */
function doing(s: Step): string {
  switch (s.kind) {
    case "approve":
      return "Asking Windows for administrator approval…";
    case "stopDocker":
      return `Stopping Docker Engine in ${s.distro}…`;
    case "stopCluster":
      return "Stopping Kubernetes…";
    case "stopMachine":
      return `Stopping the ${s.distro} machine…`;
    case "stopSession":
      return "Stopping WSL Containers' session…";
    case "trim":
      return `Trimming ${s.mount}…`;
    case "detach":
      return "Letting go of the data disk…";
    case "terminate":
      return `Stopping ${s.distro}…`;
    case "shutdown":
      return "Shutting WSL down…";
    case "compact":
      return "Compacting. This can take a few minutes, and can't be stopped once it starts…";
    case "setSparse":
      return `Making ${s.distro}'s disk sparse…`;
    case "startDocker":
      return `Starting Docker Engine in ${s.distro}…`;
    case "startCluster":
      return "Starting Kubernetes…";
    case "startMachine":
      return `Starting the ${s.distro} machine…`;
    case "startSession":
      return "Starting WSL Containers…";
  }
}

function find(diskId: unknown): Kept | undefined {
  return kept.find((k) => k.id === diskId);
}

function plan(k: Kept, action: DiskAction): DiskPlan | string {
  const list = steps(k, action);
  if (typeof list === "string") return list;
  const shutdown = list.find((s): s is Extract<Step, { kind: "shutdown" }> => s.kind === "shutdown");
  const restarted = (name: string) => list.some((s) => ((s.kind === "startDocker" || s.kind === "startMachine") && s.distro === name) || (s.kind === "startCluster" && name === K3S));
  const stopsSomething = list.some((s) => ["stopDocker", "stopCluster", "stopMachine", "stopSession", "terminate"].includes(s.kind));
  const trims = list.some((s) => s.kind === "trim");
  const engine: EngineKind | null = k.owner === "wslc" ? "wslc" : k.owner === "docker" ? "docker" : k.owner === "podman" ? "podman" : null;
  return {
    disk: disk(k, true, Date.now()),
    action,
    items: list.map((s) => item(s, k)),
    freesBytes: action === "compact" ? reclaimable(k.onDisk, k.used) : null,
    stops: stopsSomething ? (k.owner === "wslc" ? "WSL Containers" : k.owner === "kubernetes" ? "Kubernetes" : k.owner === "podman" ? `The ${k.distro} machine` : k.label) : null,
    shutdown: (shutdown?.others ?? []).map((name): Stopping => ({ name, restarts: restarted(name) })),
    shutsDown: !!shutdown,
    admin: list.some((s) => s.kind === "approve"),
    tool: action === "compact" ? TOOL : null,
    engine,
    note:
      action === "sparse"
        ? "WSL calls sparse disks experimental: it asks you to report anything unexpected to its project on GitHub."
        : trims
          ? null
          : `${k.label} isn't running, so Quayside can't trim it first, and compacting frees only what WSL already gave back. Start it first to free the most.`,
  };
}

/** Plays a plan's steps into Activity, then changes the world. */
function play(args: Args, list: Step[], finish: () => DiskDone, failAt?: { kind: Step["kind"]; error: EngineErrorPayload }): Promise<DiskDone> {
  const send = sender<string>(args.onOutput);
  return job<DiskDone>(args.jobId as string | undefined, (resolve, reject) => {
    const timers: number[] = [];
    let at = 120;
    for (const s of list) {
      timers.push(window.setTimeout(() => send(doing(s)), at));
      if (failAt && s.kind === failAt.kind) {
        timers.push(window.setTimeout(() => reject(failAt.error), at + 500));
        return () => timers.forEach((t) => window.clearTimeout(t));
      }
      if (s.kind === "compact") timers.push(window.setTimeout(() => send("Compacting: 45% done"), at + 450), window.setTimeout(() => send("Compacting: 100% done"), at + 900));
      at += s.kind === "compact" ? 1200 : 380;
    }
    timers.push(window.setTimeout(() => resolve(finish()), at + 100));
    return () => timers.forEach((t) => window.clearTimeout(t));
  });
}

function compact(args: Args): Promise<DiskDone> {
  const k = find(args.disk);
  if (!k) return fail("invalidInput", "That disk isn't there anymore. Refresh the page.");
  const list = steps(k, "compact");
  if (typeof list === "string") return fail("unsupported", list);
  if (is("declined"))
    return play(args, list, () => ({ beforeBytes: 0, afterBytes: 0, notes: [] }), {
      kind: "approve",
      error: { code: "command", message: "Windows didn't get administrator approval, so nothing changed.", detail: null },
    });
  const before = Math.round(k.onDisk);
  return play(args, list, () => {
    if (k.used != null) k.onDisk = Math.max(k.used + 0.4 * GB, Math.min(k.onDisk, k.used * 1.06 + 0.3 * GB));
    for (const s of list) if (s.kind === "shutdown") for (const name of s.others) if (!(name === DOCKER || name === K3S || name.startsWith("podman-"))) running.delete(name);
    seen.delete(k.id);
    return { beforeBytes: before, afterBytes: Math.round(k.onDisk), notes: [] };
  });
}

function sparse(args: Args): Promise<DiskDone> {
  const k = find(args.disk);
  if (!k) return fail("invalidInput", "That disk isn't there anymore. Refresh the page.");
  const list = steps(k, "sparse");
  if (typeof list === "string") return fail("unsupported", list);
  if (is("old-wsl"))
    return play(args, list, () => ({ beforeBytes: 0, afterBytes: 0, notes: [] }), {
      kind: "setSparse",
      error: {
        code: "unsupported",
        message: "This version of WSL keeps sparse disks off for now because of a data corruption risk. Update WSL with wsl --update to use them; Compact Now frees the space meanwhile.",
        detail: null,
      },
    });
  const before = Math.round(k.onDisk);
  return play(args, list, () => {
    k.sparse = true;
    for (const s of list) if (s.kind === "shutdown") for (const name of s.others) if (!(name === DOCKER || name === K3S || name.startsWith("podman-"))) running.delete(name);
    return { beforeBytes: before, afterBytes: before, notes: ["Sparse VHD support is currently experimental. To report an issue, visit https://aka.ms/wsl."] };
  });
}

function reclaim(vm: unknown): Promise<Reclaimed> {
  if (vm === "wsl") {
    if (![...running].some((n) => n === DOCKER || n === K3S || n.startsWith("podman-"))) return fail("unsupported", "Quayside gives memory back from inside its own distros, and none is running.");
    const before = Math.round(memory.wsl.held);
    return later(700, () => {
      memory.wsl.held -= memory.wsl.cache - 0.2 * GIB;
      memory.wsl.cache = 0.2 * GIB;
      return { beforeBytes: before, afterBytes: Math.round(memory.wsl.held) };
    });
  }
  if (vm === `wslc:${SESSION}` && sessionUp) {
    const before = Math.round(memory.wslc.held);
    return later(500, () => {
      memory.wslc.held -= memory.wslc.cache - 0.1 * GIB;
      memory.wslc.cache = 0.1 * GIB;
      return { beforeBytes: before, afterBytes: Math.round(memory.wslc.held) };
    });
  }
  return fail("invalidInput", "That isn't one of WSL's VMs.");
}

function restartPlan(): RestartPlan {
  const stops = [...running].map((name): Stopping => ({ name, restarts: name === DOCKER || name === K3S || name.startsWith("podman-") }));
  const items: PlanItem[] = [
    { kind: "shutdown", title: "Shutting WSL down", command: "wsl --shutdown", detail: "WSL reads .wslconfig again when it starts." },
    ...stops
      .filter((s) => s.restarts)
      .map((s): PlanItem =>
        s.name === DOCKER
          ? { kind: "start", title: `Starting Docker Engine in ${s.name}`, command: `wsl -d ${s.name} -u root -- systemctl start docker`, detail: "Quayside starts it again." }
          : s.name === K3S
            ? { kind: "start", title: "Starting Kubernetes", command: null, detail: "Quayside starts it again." }
            : { kind: "start", title: `Starting the ${s.name} machine`, command: `podman machine start ${s.name}`, detail: "Quayside starts it again." },
      ),
  ];
  return { stops, items };
}

function restart(args: Args): Promise<void> {
  const send = sender<string>(args.onOutput);
  const plan = restartPlan();
  return job<void>(args.jobId as string | undefined, (resolve) => {
    const timers = plan.items.map((it, i) => window.setTimeout(() => send(`${it.title}…`), 120 + i * 420));
    timers.push(
      window.setTimeout(
        () => {
          for (const s of plan.stops) if (!s.restarts) running.delete(s.name);
          const limit = config().memoryBytes;
          memory.wsl = { held: Math.min(2.6 * GIB, limit ?? HOST_MEMORY), total: (limit ?? HOST_MEMORY / 2) - 0.3 * GIB, used: 2.2 * GIB, cache: 0.4 * GIB };
          lastRunning = [];
          resolve();
        },
        120 + plan.items.length * 420,
      ),
    );
    return () => timers.forEach((t) => window.clearTimeout(t));
  });
}

// ───────────── Insights ─────────────

/** The WSL insights for `?scenario=w2-wsl-doctor-insights`, as `insights::detect` words them. */
export function wslInsights(engine: EngineKind): Insight[] {
  if (!is("insights") || onMac || onLinux) return [];
  const out: Insight[] = [
    {
      id: `wslDiskBloat:wslc:${SESSION}`,
      kind: "wslDiskBloat",
      severity: "info",
      subject: { kind: "engine", id: "", name: "WSL Containers' session disk" },
      title: "WSL Containers' session disk takes 18.6 GB for 4.6 GB of data",
      detail: "Its file takes 18.6 GB on the drive while 4.6 GB is used inside. Deleting files inside a WSL disk never shrinks its file, so it stays as large as it ever got.",
      recommendation: "Compact it on the Storage page to free about 13.5 GB. Windows asks for administrator approval first.",
      evidence: [`${HOME}\\AppData\\Local\\wslc\\sessions\\${SESSION}\\storage.vhdx: 18.6 GB on the drive, 4.6 GB used inside`, "About 13.5 GB reclaimable"],
      action: { kind: "open", href: `/storage?wsl=compact&disk=${encodeURIComponent(`wslc:${SESSION}`)}`, label: "Compact…" },
    },
  ];
  if (engine === "docker" || engine === "podman")
    out.push({
      id: "wslMemoryHeld:wsl",
      kind: "wslMemoryHeld",
      severity: "info",
      subject: { kind: "engine", id: "", name: "WSL" },
      title: "WSL holds 7.9 GB of this PC's memory",
      detail: "WSL holds 7.9 GB while 3 containers use 1.1 GB. 4.3 GB of it is file cache WSL hasn't given back yet.",
      recommendation: "Reclaim Now on the Storage page gives the cache back, and turning on Give memory back to Windows keeps doing it.",
      evidence: ["WSL: 7.9 GB held", "File cache inside: 4.3 GB", "Running containers: 1.1 GB"],
      action: { kind: "open", href: "/storage?wsl=memory", label: "Reclaim Memory" },
    });
  return out;
}

// ───────────── Commands ─────────────

const elsewhere = () => onMac || onLinux;

export const handlers: Record<string, Handler> = {
  wsl_breakdown: (args) => {
    if (elsewhere()) return fail("unsupported", ELSEWHERE);
    if (is("error")) return later(300, () => undefined).then(() => fail("command", "WSL didn't answer: wsl.exe --list --running timed out after 10 s.", "Wsl/Service/E_UNEXPECTED"));
    if (!args.inside) return later(40, () => breakdown(false));
    return later(is("slow") ? 4000 : 450, () => breakdown(true));
  },
  wsl_plan: (args) => {
    if (elsewhere()) return fail("unsupported", ELSEWHERE);
    const k = find(args.disk);
    if (!k) return fail("invalidInput", "That disk isn't there anymore. Refresh the page.");
    const p = plan(k, args.action as DiskAction);
    return typeof p === "string" ? fail("unsupported", p) : later(220, () => p);
  },
  wsl_compact: (args) => (elsewhere() ? fail("unsupported", ELSEWHERE) : compact(args)),
  wsl_sparse: (args) => (elsewhere() ? fail("unsupported", ELSEWHERE) : sparse(args)),
  wsl_reclaim: (args) => (elsewhere() ? fail("unsupported", ELSEWHERE) : reclaim(args.vm)),
  wsl_config: () => (elsewhere() ? fail("unsupported", ELSEWHERE) : later(60, config)),
  wsl_config_preview: (args) => {
    if (elsewhere()) return fail("unsupported", ELSEWHERE);
    const change = args.change as ConfigChange;
    if (change.memoryBytes && change.memoryBytes > HOST_MEMORY) return fail("invalidInput", `This PC has ${HOST_MEMORY / GIB} GB of memory, so WSL can't have more than that.`);
    const after = apply(configText ?? "", change);
    return later(120, (): ConfigPreview => ({ path: CONFIG_PATH, creates: configText == null, diff: diff(configText ?? "", after), fingerprint: fingerprint(configText), unchanged: after === (configText ?? "") }));
  },
  wsl_config_save: (args) => {
    if (elsewhere()) return fail("unsupported", ELSEWHERE);
    if (args.fingerprint !== fingerprint(configText)) return fail("invalidInput", `${CONFIG_PATH} changed since Quayside read it. Look at the change again, then save.`);
    configText = apply(configText ?? "", args.change as ConfigChange);
    return later(160, config);
  },
  wsl_restart_plan: () => (elsewhere() ? fail("unsupported", ELSEWHERE) : later(180, restartPlan)),
  wsl_restart: (args) => (elsewhere() ? fail("unsupported", ELSEWHERE) : restart(args)),
};
