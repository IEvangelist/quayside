/**
 * microVM sandboxes on Windows (docs/specs/w3-microvm-windows.md): the microVMs section of the
 * Sandboxes page (Windows Hypervisor Platform and the pinned NVX runtime) and sandboxes that run in
 * a microVM of their own instead of on an engine. The list, the presets and the review are
 * ../sandboxes.ts; this file answers the setup commands and wraps making, starting, snapshots,
 * limits and ports, where a microVM differs from a container.
 */
import type { FeaturesView } from "../../../src/lib/features";
import { MICROVM_DEFAULTS, type MicrovmSetup } from "../../../src/lib/microvm";
import type { NewSandbox, SandboxLimits } from "../../../src/lib/api";
import type { SandboxStep } from "../../../src/lib/sandboxes";
import { pace } from "../params";
import { internals, job, sender, timeline, type Handler } from "../plumbing";
import { allSandboxes, fail, findSandbox, hooks, installSteps, MICROVM, PRESETS, setSandboxes, updateSandbox, view, type Saved } from "../sandboxes";
import { hex, msAgo } from "../util";
import { onLinux, onMac, scenario, SHOP_DIR } from "../world";
import type { DemoFlag } from "./w0-flags-policy";

const ID = "w3-microvm-windows";
export const scenarios = {
  [ID]: "microVM sandboxes ready on Windows: pr-review, a microVM reading a pull request with only github.com, running; claude-vm, Claude Code in a microVM, stopped with a snapshot.",
  [`${ID}-setup`]: "microVM sandboxes turned on, Windows Hypervisor Platform ready and the runtime not downloaded yet; the download takes a few seconds.",
  [`${ID}-whp-off`]: "microVM sandboxes turned on with Windows Hypervisor Platform off: Turn On says what it takes, then Windows needs a restart.",
  [`${ID}-mismatch`]: "The runtime's download stops because a file doesn't match the SHA-256 Quayside pins, naming both hashes.",
  [`${ID}-off`]: "pr-review, a microVM sandbox, stopped, with microVM sandboxes turned off in Labs.",
};

/** The Labs flag, in the words of its entry in src-tauri/src/features.rs. */
export const flags: DemoFlag[] = [
  {
    id: "microvm-sandboxes",
    title: "microVM sandboxes",
    summary: "Runs each sandbox in its own small virtual machine on Windows.",
    effects: [
      { kind: "downloads", text: "Downloads a pinned VM runtime of about 69 MB from GitHub" },
      { kind: "admin", text: "Asks for administrator rights to turn on Windows Hypervisor Platform" },
    ],
    docs: "sandboxes#microvms-on-windows",
    os: ["windows"],
  },
];

const CLAUDE = PRESETS.find((p) => p.id === "claude-code")!;
const PR_DIR = "C:\\Users\\dev\\src\\pr-523";
const RUNTIME_DIR = `C:\\Users\\dev\\AppData\\Roaming\\dev.quayside.app\\microvm\\runtime\\${MICROVM.tag}`;

// ───────────── The microVM sandboxes these scenarios show ─────────────

const prReview: Saved = {
  id: "9b1f0c7e",
  name: "pr-review",
  engine: "docker",
  image: MICROVM.image,
  runtime: null,
  isolation: "microVm",
  network: { mode: "allow", hosts: ["github.com"] },
  shares: [{ host: PR_DIR, target: "/work", writable: false }],
  createdMs: msAgo(2 * 3600),
  status: scenario === `${ID}-off` ? "stopped" : "running",
  needsReview: false,
  agent: null,
  workdir: "/work",
  limits: { cpus: 2, memoryMb: 2048 },
  vm: { diskGb: 16, diskBytes: 214_000_000, bootMs: 870, startedMs: msAgo(25 * 60) },
};

const claudeVm: Saved = {
  id: "4e2d77aa",
  name: "claude-vm",
  engine: "docker",
  image: MICROVM.image,
  runtime: null,
  isolation: "microVm",
  network: { mode: "allow", hosts: [...CLAUDE.hosts, ...CLAUDE.microvmHosts] },
  shares: [{ host: SHOP_DIR, target: "/workspace", writable: true }],
  createdMs: msAgo(26 * 3600),
  status: "stopped",
  needsReview: false,
  agent: null,
  preset: "claude-code",
  keys: ["ANTHROPIC_API_KEY"],
  install: CLAUDE.microvmInstall,
  installed: true,
  workdir: "/workspace",
  ports: [{ port: 5173, hostPort: 5173 }],
  limits: { memoryMb: 4096 },
  snapshots: [{ id: "1", image: "snapshot-1.ext4", note: "Before the agent ran", createdMs: msAgo(25 * 3600), sizeBytes: 1_100_000_000 }],
  vm: { diskGb: 32, diskBytes: 1_900_000_000 },
};

if (scenario === ID) setSandboxes([...allSandboxes(), prReview, claudeVm]);
else if (scenario === `${ID}-off`) setSandboxes([...allSandboxes(), prReview]);

// ───────────── Windows Hypervisor Platform and the runtime ─────────────

const supported = !onMac && !onLinux;
let hypervisor: "ready" | "off" | "restart" = scenario === `${ID}-whp-off` ? "off" : "ready";
let installed = !(scenario === `${ID}-setup` || scenario === `${ID}-mismatch` || scenario === `${ID}-whp-off`);
const DOWNLOAD = 68_605_440;
const ON_DISK = 122_990_456;

const LICENSES = [
  { component: "OpenVMM", license: "MIT", source: null },
  { component: "NVX and its guest programs", license: "MIT", source: null },
  { component: `${MICROVM.kernel} with NVX's patches`, license: "GPL-2.0-only", source: "The kernel and initramfs source archive next to each Quayside release" },
  {
    component: "Alpine 3.24.1 initramfs (56 packages)",
    license: "GPL-1.0 to GPL-3.0, LGPL, MIT, BSD, Apache-2.0, MPL-2.0, ISC, Zlib and public domain",
    source: "The kernel and initramfs source archive next to each Quayside release",
  },
  { component: `${MICROVM.userland} userland`, license: "Each package's own; Ubuntu publishes their source", source: "https://launchpad.net/ubuntu" },
];

/** Whether the Labs flag is on now, as Labs last set it. */
async function flagActive(): Promise<boolean> {
  const view = (await internals().invoke("features_list")) as FeaturesView | null;
  return view?.features.find((f) => f.id === "microvm-sandboxes")?.active ?? false;
}

const REFUSED = "microVM sandboxes is off. The user can turn it on in Quayside under Settings > Labs.";

async function setup(): Promise<MicrovmSetup> {
  const enabled = await flagActive();
  const state = supported ? hypervisor : "unsupported";
  return {
    enabled,
    supported,
    reason: !supported ? "microVM sandboxes run on Windows only." : !enabled ? REFUSED : null,
    hypervisor: {
      state,
      detail: state === "restart" ? "WHvCreatePartition failed with 0xC0351000: the hypervisor isn't running." : state === "unsupported" ? "microVM sandboxes run on Windows only. On macOS and Linux, sandboxes use the engine's own isolation." : null,
    },
    runtime: {
      installed,
      image: MICROVM.image,
      tag: MICROVM.tag,
      commit: "e5d6ef54c000fa886be9e696bc1ded9e38bea1f7",
      openvmm: "0cbac6f7537a10516501fd2743a2a2c6aa46b85f",
      kernel: MICROVM.kernel,
      initramfs: "Alpine 3.24.1",
      userland: MICROVM.userland,
      url: `https://github.com/microsoft/nvx/releases/download/${MICROVM.tag}/nvx-0.1.0-windows-whp.zip`,
      downloadBytes: DOWNLOAD,
      diskBytes: ON_DISK,
      folder: installed ? RUNTIME_DIR : null,
      installedMs: installed ? msAgo(3 * 86_400) : null,
      licenses: LICENSES,
    },
    ready: enabled && supported && state === "ready" && installed,
    running: allSandboxes().filter((s) => s.isolation === "microVm" && s.status === "running").length,
  };
}

/** Why a microVM sandbox can't be made or started now, as `microvm::refusal` says it. */
async function refusal(): Promise<string | null> {
  const s = await setup();
  if (s.reason) return s.reason;
  if (s.hypervisor.state === "off") return "Windows Hypervisor Platform is off. Turn it on from the Sandboxes page, which needs administrator rights and a restart.";
  if (s.hypervisor.state === "restart") return "Windows Hypervisor Platform is on, but no hypervisor is running yet. Restart Windows, or turn on virtualization in the PC's firmware settings.";
  return s.runtime.installed ? null : "The microVM runtime isn't downloaded yet. Download it from the Sandboxes page.";
}

const PINNED_DISTRO = "2d1f0b70b594ed1132d010c4af19cecc0aaff31c5ad2c169ba2f65154b9b10e2";

export const handlers: Record<string, Handler> = {
  microvm_setup: () => setup(),
  microvm_install: async (a) => {
    if (!(await flagActive())) return fail(REFUSED, "unsupported");
    const send = sender<string>(a.onOutput);
    const total = Math.ceil(DOWNLOAD / 1_000_000);
    const broken = scenario === `${ID}-mismatch`;
    return job(a.jobId, (resolve, reject) => {
      let done = 0;
      send(`Downloading NVX ${MICROVM.tag} from GitHub`);
      const timer = window.setInterval(() => {
        done = Math.min(total, done + 9);
        send(`Downloaded ${done} of ${total} MB`);
        if (broken && done >= 45) {
          reject({
            code: "command",
            message: `guest/ubuntu-distro.erofs from NVX ${MICROVM.tag} didn't match its pinned SHA-256, so Quayside stopped and kept none of it.`,
            detail: `expected ${PINNED_DISTRO}\ngot      ${hex("tampered-distro")}`,
          });
        } else if (done >= total) {
          send("Checked every file against its pinned SHA-256");
          installed = true;
          void setup().then(resolve);
        }
      }, 260 * pace);
      return () => window.clearInterval(timer);
    });
  },
  microvm_remove_runtime: () => {
    if (allSandboxes().some((s) => s.isolation === "microVm" && s.status === "running")) return fail("Stop every microVM sandbox before removing the runtime.");
    installed = false;
    return setup();
  },
  microvm_enable_hypervisor: async () => {
    if (!(await flagActive())) return fail(REFUSED, "unsupported");
    // Windows asks for administrator rights; the demo says yes. The feature takes effect after a restart.
    await new Promise((r) => setTimeout(r, 400 * pace));
    if (hypervisor === "off") hypervisor = "restart";
    return setup();
  },
};

// ───────────── Where a microVM differs from a container ─────────────

const vmOf = (id: unknown) => {
  const s = allSandboxes().find((x) => x.id === id);
  return s?.isolation === "microVm" ? s : null;
};

function machineProblem(limits: SandboxLimits): string | null {
  if (limits.cpus != null && ![1, 2, 4, 8].includes(limits.cpus)) return "A microVM takes 1, 2, 4 or 8 CPUs.";
  if (limits.memoryMb != null && !(limits.memoryMb >= 256 && limits.memoryMb <= 65_536)) return "A microVM's memory runs from 256 MB to 64 GB.";
  if (limits.swapMb != null || limits.pids != null) return "A microVM has no swap and no cap on processes: set its CPUs and memory.";
  return null;
}

export const wraps: Record<string, (base: Handler) => Handler> = {
  sandbox_create: (base) => async (a) => {
    const n = a.sandbox as NewSandbox;
    if (!n.microvm) return base(a);
    const why = await refusal();
    if (why) return fail(why, "unsupported");
    if (n.devcontainer) return fail("A microVM sandbox starts from NVX's Ubuntu image, so it can't use a devcontainer.json's image or Dockerfile. Make it on an engine instead.", "unsupported");
    const problem = machineProblem(n.limits ?? {});
    if (problem) return fail(problem);
    const disk = n.microvm.diskGb ?? 16;
    if (!(disk >= 1 && disk <= 256)) return fail("A microVM's disk runs from 1 to 256 GB.");
    if (allSandboxes().some((s) => s.name.toLowerCase() === n.name.toLowerCase())) return fail(`There's already a sandbox named ${n.name}.`);
    const made: Saved = {
      id: hex(`sandbox:${n.name}:${Date.now()}`).slice(0, 8),
      name: n.name,
      engine: a.engine,
      image: MICROVM.image,
      runtime: null,
      isolation: "microVm",
      network: n.network,
      shares: n.shares,
      createdMs: Date.now(),
      status: "notCreated",
      needsReview: true,
      agent: null,
      preset: n.preset ?? null,
      keys: n.keys ?? [],
      env: n.env ?? [],
      install: n.install ?? null,
      installed: false,
      workdir: n.workdir ?? null,
      ports: (n.ports ?? []).map((p) => ({ port: p.port, hostPort: p.hostPort ?? p.port })),
      limits: n.limits ?? {},
      snapshots: [],
      restored: null,
      vm: { diskGb: disk },
    };
    setSandboxes([...allSandboxes(), made]);
    hooks.noted?.(made, "You", "Made it");
    return view(made);
  },
  sandbox_start: (base) => async (a) => {
    const s = vmOf(a.id);
    if (!s) return base(a);
    if (s.needsReview && !a.approve) return fail(`Review ${s.name} before it starts.`);
    const why = await refusal();
    if (why) return fail(why, "unsupported");
    const send = sender<SandboxStep>(a.onProgress);
    const stage = (step: SandboxStep["step"], text?: string) => [() => send({ step, state: "running" }), ...(text ? [() => send({ step, state: "running", text })] : []), () => send({ step, state: "done" })];
    const steps: (() => void)[] = [];
    if (s.status === "notCreated") steps.push(...stage("disk", `Made a ${s.vm?.diskGb ?? 16} GB ext4 disk that takes only what's written`));
    if (s.network.mode === "allow") steps.push(...stage("gateway"));
    steps.push(...stage("container", "Its guest agent answered after 0.9 s"));
    if (s.ports?.length) steps.push(...stage("ports"));
    let installError: () => string | null = () => null;
    if (s.install && !s.installed) {
      const install = installSteps(s, send, "Quayside's install step");
      steps.push(...install.steps);
      installError = install.result;
    }
    return timeline(a.jobId, 220 * pace, steps, () => {
      const error = installError();
      const vm = { diskGb: s.vm?.diskGb ?? 16, diskBytes: s.vm?.diskBytes ?? 96_000_000, bootMs: 870, startedMs: Date.now() };
      const next = updateSandbox(s.id, { status: "running", needsReview: false, installed: s.installed || (!!s.install && !error), vm, limitsPending: false });
      hooks.noted?.(findSandbox(s.id), "You", "Started it");
      return { sandbox: next, installError: error };
    });
  },
  sandbox_limits_set: (base) => (a) => {
    const s = vmOf(a.id);
    if (!s) return base(a);
    const limits = a.limits as SandboxLimits;
    const problem = machineProblem(limits);
    if (problem) return fail(problem, problem.includes("no swap") ? "unsupported" : "invalidInput");
    const pending = s.status === "running";
    const cpus = limits.cpus ?? 2;
    const memory = limits.memoryMb ?? MICROVM_DEFAULTS.memoryMb;
    const next = updateSandbox(s.id, { limits, limitsPending: pending });
    const sentence = `Gave it ${cpus} CPU${cpus === 1 ? "" : "s"} and ${memory >= 1024 && memory % 1024 === 0 ? `${memory / 1024} GB` : `${memory} MB`} of memory.`;
    hooks.noted?.(s, "You", pending ? `${sentence} It takes them when it next starts.` : sentence);
    return next;
  },
  sandbox_expose: (base) => (a) => {
    const s = vmOf(a.id);
    if (!s) return base(a);
    // A microVM's ports reach it through its guest agent, with or without a network.
    const port = Number(a.port);
    const hostPort = a.hostPort == null ? port : Number(a.hostPort);
    const others = allSandboxes().flatMap((x) => (x.id === s.id ? [] : (x.ports ?? []).map((p) => p.hostPort)));
    if (others.includes(hostPort)) return fail(`127.0.0.1:${hostPort} is taken on this computer. Choose another port for it.`);
    const ports = [...(s.ports ?? []).filter((p) => p.port !== port), { port, hostPort }].sort((x, y) => x.port - y.port);
    const next = updateSandbox(s.id, { ports });
    hooks.noted?.(s, "You", `Opened port ${port} at 127.0.0.1:${hostPort}`);
    return next;
  },
  sandbox_snapshot_take: (base) => (a) => {
    const s = vmOf(a.id);
    if (!s) return base(a);
    if (s.status === "running") return fail(`Stop ${s.name} first: a microVM's snapshot is a copy of its disk, taken while it's off.`);
    if (s.status === "notCreated") return fail(`${s.name} has no disk yet. Start it once first.`);
    const send = sender<number>(a.onProgress);
    const total = s.vm?.diskBytes ?? 400_000_000;
    return job(a.jobId, (resolve) => {
      const timer = window.setTimeout(() => {
        send(total);
        const n = Math.max(0, ...(s.snapshots ?? []).map((x) => Number(x.id))) + 1;
        const snapshots = [...(s.snapshots ?? []), { id: String(n), image: `snapshot-${n}.ext4`, note: String(a.note ?? "").trim(), createdMs: Date.now(), sizeBytes: total }];
        const next = updateSandbox(s.id, { snapshots });
        hooks.noted?.(s, "You", `Took snapshot ${n}`);
        resolve(next);
      }, 700 * pace);
      return () => window.clearTimeout(timer);
    });
  },
  sandbox_snapshot_restore: (base) => (a) => {
    const s = vmOf(a.id);
    if (!s) return base(a);
    if (s.status === "running") return fail(`Stop ${s.name} first: a microVM's snapshot is a copy of its disk, taken while it's off.`);
    const snap = (s.snapshots ?? []).find((x) => x.id === a.snapshot) ?? fail("That snapshot was deleted.");
    const send = sender<SandboxStep>(a.onProgress);
    const steps = [() => send({ step: "container", state: "running" }), () => send({ step: "container", state: "running", text: `Put its disk back as snapshot ${snap.id} has it` }), () => send({ step: "container", state: "done" })];
    if (s.network.mode === "allow") steps.unshift(() => send({ step: "gateway", state: "running" }), () => send({ step: "gateway", state: "done" }));
    return timeline(a.jobId, 220 * pace, steps, () => {
      const next = updateSandbox(s.id, { restored: snap.id, status: "running", vm: { ...(s.vm ?? { diskGb: 16 }), diskBytes: snap.sizeBytes, bootMs: 910, startedMs: Date.now() } });
      hooks.noted?.(s, "You", `Restored snapshot ${snap.id}`);
      return next;
    });
  },
};
