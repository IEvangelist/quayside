/**
 * Security review 5 (docs/specs/sec-review-5.md): the ways past Quayside's checks a fifth review
 * found, each named where it shows or refused.
 *
 * `?scenario=sec-review-5-agent-device` has an agent waiting to run a container with the USB serial
 * adapter attached to WSL now: the request names the device under Reaches this computer and offers
 * no Allow for This Session. With Windows containers on (`&flags=windows-containers`),
 * `?scenario=sec-review-5-windows-pipe` has them set up while another account serves a pipe by the
 * engine's name, and `?scenario=sec-review-5-windows-moved` sets them up over a data root another
 * account made first, which setup moves aside and says so. Play Kube names Podman's own ways past a
 * container in any YAML, in the backend's words (src-tauri/src/podman/kube.rs).
 */
import type { EngineInfo, McpPrompt } from "../../../src/lib/api";
import type { KubePlan } from "../../../src/lib/podman";
import type { SetupProgress, SetupStep, WindowsStatus } from "../../../src/lib/windowsContainers";
import { sender, type Args, type Handler } from "../plumbing";
import { scenario } from "../world";

const ID = "sec-review-5";
const is = (name: string) => scenario === `${ID}-${name}`;

export const scenarios = {
  [`${ID}-agent-device`]:
    "An agent asks to run a container with the USB serial adapter attached to WSL now: the request names the device under Reaches this computer and offers no Allow for This Session.",
  [`${ID}-windows-pipe`]:
    "Windows containers are set up while another account serves a pipe by the engine's name: the engine reads Not responding with who holds it, and Quayside sends it nothing.",
  [`${ID}-windows-moved`]:
    "Set Up finds a data root another account made first, moves it aside with a timestamp, makes a new one, and the page says what it moved and why.",
};

/** A handler's answer, sync or not, passed through `change`. */
const after =
  <T>(base: Handler, change: (value: T, args: Args) => T): Handler =>
  (a) => {
    const result = base(a);
    return result instanceof Promise ? result.then((v) => change(v as T, a)) : change(result as T, a);
  };

// ───────────── Devices an agent gives a container ─────────────

const ESPHOME = "ghcr.io/esphome/esphome:2025.10.3";

/** run_container with a device attached now, as mcp/tools.rs and mcp/tools/devices.rs word it. */
const DEVICE: McpPrompt = {
  id: 51,
  client: "Claude Code",
  tool: "run_container",
  title: `Run a container from ${ESPHOME}?`,
  detail: `Creates and starts a container named esphome-flash on Docker Engine from ${ESPHOME}, pulling the image first if Docker Engine doesn't have it.\nDevices: /dev/ttyUSB0`,
  destructive: false,
  engine: "docker",
  expiresMs: Date.now() + 10 * 60_000,
  host: ["The container gets USB-SERIAL CH340 (COM3) at /dev/ttyUSB0 and can talk to the device directly."],
};

// ───────────── Play Kube ─────────────

const NAMESPACES: [string, string][] = [
  ["hostNetwork", "which puts it on the host's network instead of its own"],
  ["hostPID", "which lets it see and signal the host's processes"],
  ["hostIPC", "which shares the host's shared memory with it"],
];

/** A YAML document's lines, without the carriage returns Windows leaves. */
const linesOf = (doc: string) => doc.split("\n").map((line) => line.replace(/\r$/, ""));
const indentOf = (line: string) => line.length - line.replace(/^[ \t]+/, "").length;

/** The first indented `name:` under a top-level `metadata:` block. Read a line at a time, so no YAML can make it slow. */
function nameOf(doc: string): string | undefined {
  const lines = linesOf(doc);
  const start = lines.findIndex((line) => /^metadata:[ \t]*$/.test(line));
  if (start < 0) return undefined;
  for (const line of lines.slice(start + 1)) {
    if (!indentOf(line)) return undefined;
    const name = /^[ \t]+name:[ \t]*(\S+)/.exec(line)?.[1];
    if (name) return name;
  }
  return undefined;
}

/** The keys and values under the first `annotations:` line: the lines after it indented further. */
function annotations(doc: string): [string, string][] {
  const lines = linesOf(doc);
  const start = lines.findIndex((line) => /^[ \t]*annotations:[ \t]*$/.test(line));
  if (start < 0) return [];
  const indent = lines[start].slice(0, indentOf(lines[start]));
  const out: [string, string][] = [];
  for (const line of lines.slice(start + 1)) {
    if (!line.startsWith(indent) || indentOf(line) <= indent.length) break;
    const pair = /^"?([^":\s]+)"?:(.*)$/.exec(line.trim());
    if (!pair) continue;
    let value = pair[2].trim();
    if (value.startsWith('"')) value = value.slice(1);
    if (value.endsWith('"')) value = value.slice(0, -1);
    if (!value.includes('"')) out.push([pair[1], value]);
  }
  return out;
}

/**
 * Podman's own ways past a container that the w2-podman-extras plan doesn't read: fields in another
 * case (Podman matches them as Go's JSON does), a claim backed by the host, a device resource and
 * Podman's annotations, each worded as kube.rs words it.
 */
function podmanAccess(yaml: string): string[] {
  const out: string[] = [];
  for (const doc of yaml.split(/^---[ \t]*$/m)) {
    const kind = /^kind:[ \t]*(\S+)/m.exec(doc)?.[1];
    const name = nameOf(doc);
    if (!kind || !name) continue;
    const object = `${kind} ${name}`;
    if (kind === "PersistentVolumeClaim") {
      const notes = new Map(annotations(doc));
      const tmpfs = notes.get("volume.podman.io/type")?.toLowerCase() === "tmpfs";
      const device = notes.get("volume.podman.io/device");
      if (device && !tmpfs) out.push(`${object} sets volume.podman.io/device: ${device}, which mounts that from the computer Podman runs on as the volume.`);
      const type = notes.get("volume.podman.io/type");
      if (type && !tmpfs) out.push(`${object} sets volume.podman.io/type: ${type}, which has the computer Podman runs on mount a folder or disk of its own as the volume.`);
      continue;
    }
    for (const [key, what] of NAMESPACES) {
      const set = new RegExp(`^[ \\t]*(${key}):[ \\t]*true\\b`, "gim");
      for (const m of doc.matchAll(set)) if (m[1] !== key) out.push(`${object} sets ${key}: true, ${what}.`);
    }
    const starts = [...doc.matchAll(/-[ \t]+name:[ \t]*(\S+)\s*\n[ \t]+image:/g)].map((m) => ({ name: m[1], at: m.index }));
    const container = (at: number) => `Container ${[...starts].reverse().find((s) => s.at < at)?.name ?? "without a name"} in ${object}`;
    for (const m of doc.matchAll(/\bPrivileged:[ \t]*true\b/g)) out.push(`${container(m.index)} sets privileged: true, which gives it the host's devices and every capability.`);
    for (const m of doc.matchAll(/"?podman\.io\/device=([^":\s]+)"?:/g)) out.push(`${container(m.index)} gets the host's device ${m[1]} (resources: podman.io/device=${m[1]}).`);
    for (const [key, value] of annotations(doc)) {
      const volumesFrom = key.match(/^io\.podman\.annotations\.volumes-from\/(.+)$/);
      if (volumesFrom) out.push(`${object} gives container ${volumesFrom[1]} the volumes of ${value}, with any host folders they mount (${key}).`);
      else if (key.startsWith("run.oci.")) out.push(`${object} sets ${key}, which the container runtime acts on outside the containers.`);
    }
  }
  return out;
}

// ───────────── Windows containers ─────────────

const PIPE = "\\\\.\\pipe\\quayside_windows_engine";
const DATA = "C:\\ProgramData\\Quayside Windows Engine";
const WHO = "Another account on this computer (CONTOSO\\eve)";
/** `engine::windows::taken_reason`. */
const TAKEN = `${WHO} holds ${PIPE}, the pipe Quayside's Windows engine listens on, so Quayside sends it nothing. Close that program or sign that account out, then start the engine.`;
/** `setup::Ended::notes` for a data root someone else made first. */
const MOVED = [
  `${DATA} wasn't safe to reuse: its permissions let CONTOSO\\eve in, and only SYSTEM and Administrators should be. Setup moved it to ${DATA}.moved-20261228-101500 and made a new one. Quayside doesn't use what's in it; look through it, then delete it.`,
];

/** The timeline once set up, with the pipe's name held by someone else: `setup::build` with `Pipe::Taken`. */
function taken(status: WindowsStatus): WindowsStatus {
  const pinned = status.engine.pinned;
  const steps = status.steps.map((step): SetupStep => {
    switch (step.id) {
      case "containers":
        return { ...step, lamp: "ok", result: "On." };
      case "engine":
        return {
          ...step,
          lamp: "ok",
          result: `Docker ${pinned} for Windows, checked against its pinned SHA-256.`,
          evidence: step.evidence.map((f) => (f.label === "Tools folder" ? { ...f, value: "Checked against its pins" } : f)),
        };
      case "service":
        return { ...step, lamp: "fail", result: `${WHO} holds its pipe instead of the engine, so Quayside sends it nothing.` };
      default:
        return step;
    }
  });
  return { ...status, steps, verdict: { kind: "held", reason: TAKEN }, changes: [], engine: { ...status.engine, installed: pinned, account: "CONTOSO\\you" } };
}

/** The engine list with the Windows engine's pipe held by someone else, as detection reads it. */
const heldPipe = (engines: EngineInfo[]): EngineInfo[] =>
  is("windows-pipe")
    ? engines.map((e): EngineInfo => (e.kind === "windows" ? { ...e, state: { kind: "unreachable", version: "version" in e.state ? e.state.version : null, reason: TAKEN } } : e))
    : engines;

export const wraps: Record<string, (base: Handler) => Handler> = {
  mcp_prompts: (base) => (a) => (is("agent-device") ? [DEVICE] : base(a)),
  podman_kube_plan: (base) => (a) => after<KubePlan>(base, (plan) => ({ ...plan, host: [...plan.host, ...podmanAccess(String(a.yaml ?? ""))] }))(a),
  windows_engine_status: (base) => (a) => (is("windows-pipe") ? after<WindowsStatus>(base, taken)(a) : base(a)),
  engines_detect: (base) => after<EngineInfo[]>(base, heldPipe),
  engines_bootstrap: (base) => after<{ engines: EngineInfo[] }>(base, (boot) => ({ ...boot, engines: heldPipe(boot.engines) })),
  windows_engine_setup: (base) => (a) => {
    if (!is("windows-moved")) return base(a);
    const send = sender<SetupProgress>(a.onProgress);
    return after<WindowsStatus>(base, (status) => {
      for (const line of MOVED) send({ step: "engine", line });
      return { ...status, notes: MOVED };
    })(a);
  },
};
