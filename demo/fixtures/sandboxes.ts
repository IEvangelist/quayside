/**
 * Sandboxes for the demo: Docker Engine has gVisor (checked), Podman offers krun unchecked, and WSL
 * Containers has nothing that isolates, as `src-tauri/src/sandbox/isolation.rs` reports them. The
 * list lives here; ./features/w3-sandboxes-v2.ts answers what sandboxes for coding agents add over
 * it (presets, keys, ports, limits, snapshots, the flight recorder and the hosts a sandbox asks for).
 */
import type { EngineErrorPayload, EngineKind, NewSandbox, Sandbox, SandboxIsolation, SandboxLimits, SandboxSnapshot } from "../../src/lib/api";
import { isolationLabels } from "../../src/lib/isolation";
import { MICROVM_DEFAULTS } from "../../src/lib/microvm";
import type { SandboxStep } from "../../src/lib/sandboxes";
import { demoOs } from "./params";
import { sender, timeline, type Args } from "./plumbing";
import { hex } from "./util";

const now = Date.now();
const checks = new Map<string, NonNullable<SandboxIsolation["runtimes"][number]["check"]>>([
  [
    "docker:runsc",
    { ok: true, kernel: "4.19.0-gvisor", engineKernel: "6.18.64.2-microsoft-standard-WSL2", message: "A container started with runsc on kernel 4.19.0-gvisor; ordinary containers here run on 6.18.64.2-microsoft-standard-WSL2.", atMs: now - 3_600_000 },
  ],
  ["apple:", { ok: true, kernel: "6.12.28", engineKernel: null, message: "A container started in Apple's container VM on kernel 6.12.28.", atMs: now - 3_600_000 }],
]);

export function sandboxIsolation(engine: EngineKind): SandboxIsolation {
  const check = (name: string | null) => checks.get(`${engine}:${name ?? ""}`) ?? null;
  switch (engine) {
    case "docker":
      return { engine, runtimes: [{ name: "runsc", kind: "gvisor", check: check("runsc") }], reason: null };
    case "podman":
      return { engine, runtimes: ["krun", "runsc", "kata"].map((name) => ({ name, kind: name === "krun" ? "krun" : name === "runsc" ? "gvisor" : "kata", check: check(name) })), reason: null };
    case "apple":
      return { engine, runtimes: [{ name: null, kind: "appleVm", check: check(null) }], reason: null };
    case "wslc":
      return {
        engine,
        runtimes: [],
        reason:
          "WSL Containers runs every container on the WSL VM's one kernel and has no runtime that gives a container its own. Use Docker Engine or Podman with gVisor or Kata Containers installed, or Apple containers on a Mac.",
      };
    case "windows":
      return {
        engine,
        runtimes: [],
        reason: "Sandboxes run Linux images, and Windows containers run Windows images only. Use Docker Engine or Podman with gVisor or Kata Containers installed.",
      };
  }
}

export function sandboxCheck(engine: EngineKind, runtime: string | null): SandboxIsolation {
  const ok = engine === "apple" || runtime === "runsc";
  checks.set(`${engine}:${runtime ?? ""}`, {
    ok,
    kernel: ok ? (engine === "apple" ? "6.12.28" : "4.19.0-gvisor") : null,
    engineKernel: engine === "apple" ? null : "6.18.64-linuxkit",
    message: ok ? `A container started with ${runtime ?? "Apple's container VM"}.` : `A container didn't start with ${runtime}: ${runtime}: /dev/kvm not found.`,
    atMs: Date.now(),
  });
  return sandboxIsolation(engine);
}

// ───────────── Agent presets, as src-tauri/src/sandbox/presets.rs lists them ─────────────

const NODE = "docker.io/library/node:22-bookworm";
const PYTHON = "docker.io/library/python:3.12-bookworm";
const AGENT_LIMITS: SandboxLimits = { memoryMb: 4096, swapMb: 0, pids: 2048 };
/** The Node.js a preset installs in a microVM first, as `presets::microvm_install` pins it. */
const MICROVM_NODE = ["22.24.0", "d97f6cf3dcda8aac8401ffc168b0e6b6debb387a10816752e40e4bc88de33fa2"] as const;
const microvmInstall = (install: string) => {
  const [version, sha256] = MICROVM_NODE;
  const file = `node-v${version}-linux-x64.tar.xz`;
  return `set -e; mkdir -p "$HOME/.local"; cd "$HOME"; busybox wget -q -O ${file} https://nodejs.org/dist/v${version}/${file}; echo '${sha256}  ${file}' | sha256sum -c -; busybox xz -dc ${file} | tar -x -C "$HOME/.local" --strip-components=1; rm ${file}; ${install}`;
};
/** A preset as `sandbox_presets` answers it, with how it installs in a microVM (none for Python's). */
const preset = (p: { id: string; name: string; vendor: string; image: string; hosts: string[]; keys: string[]; install: string; command: string; limits: SandboxLimits }) => ({
  ...p,
  microvmInstall: p.image === NODE ? microvmInstall(p.install) : null,
  microvmHosts: ["nodejs.org"],
});

export const PRESETS = [
  preset({ id: "claude-code", name: "Claude Code", vendor: "Anthropic", image: NODE, hosts: ["api.anthropic.com", "registry.npmjs.org", "github.com"], keys: ["ANTHROPIC_API_KEY"], install: "npm install -g @anthropic-ai/claude-code", command: "claude", limits: AGENT_LIMITS }),
  preset({ id: "codex", name: "Codex CLI", vendor: "OpenAI", image: NODE, hosts: ["api.openai.com", "registry.npmjs.org", "github.com"], keys: ["OPENAI_API_KEY"], install: "npm install -g @openai/codex", command: "codex", limits: AGENT_LIMITS }),
  preset({ id: "copilot", name: "GitHub Copilot CLI", vendor: "GitHub", image: NODE, hosts: ["*.githubcopilot.com", "api.github.com", "github.com", "registry.npmjs.org"], keys: ["GH_TOKEN"], install: "npm install -g @github/copilot", command: "copilot", limits: AGENT_LIMITS }),
  preset({ id: "opencode", name: "OpenCode", vendor: "SST", image: NODE, hosts: ["api.anthropic.com", "api.openai.com", "models.dev", "registry.npmjs.org", "github.com"], keys: ["ANTHROPIC_API_KEY", "OPENAI_API_KEY"], install: "npm install -g opencode-ai", command: "opencode", limits: AGENT_LIMITS }),
  preset({ id: "gemini", name: "Gemini CLI", vendor: "Google", image: NODE, hosts: ["generativelanguage.googleapis.com", "registry.npmjs.org", "github.com"], keys: ["GEMINI_API_KEY"], install: "npm install -g @google/gemini-cli", command: "gemini", limits: AGENT_LIMITS }),
  preset({ id: "aider", name: "Aider", vendor: "Aider", image: PYTHON, hosts: ["api.openai.com", "api.anthropic.com", "pypi.org", "files.pythonhosted.org", "github.com"], keys: ["OPENAI_API_KEY", "ANTHROPIC_API_KEY"], install: "pip install --no-cache-dir aider-chat", command: "aider", limits: AGENT_LIMITS }),
];

/** Names of the keys saved in the credential store. Their values never come back to the window. */
export const savedKeys = new Set<string>();

// ───────────── The list ─────────────

/** A sandbox as the demo keeps it, like `Sandbox` in src-tauri/src/sandbox/mod.rs; `view` works out the rest. */
export interface Saved {
  id: string;
  name: string;
  engine: EngineKind;
  image: string;
  runtime: string | null;
  isolation: Sandbox["isolation"];
  network: Sandbox["network"];
  shares: Sandbox["shares"];
  createdMs: number;
  status: Exclude<Sandbox["status"], "otherEngine">;
  needsReview: boolean;
  agent: Sandbox["agent"];
  preset?: string | null;
  keys?: string[];
  env?: Sandbox["env"];
  install?: string | null;
  installed?: boolean;
  workdir?: string | null;
  ports?: { port: number; hostPort: number }[];
  limits?: SandboxLimits;
  devcontainer?: Sandbox["devcontainer"];
  snapshots?: SandboxSnapshot[];
  restored?: string | null;
  /** Its running container couldn't take its limits, so it gets them before it next starts. */
  limitsPending?: boolean;
  /** A microVM sandbox's disk, with what it holds and how long its last boot took. */
  vm?: { diskGb: number; diskBytes?: number | null; bootMs?: number | null; startedMs?: number | null };
}

/** NVX's release that runs microVM sandboxes, as `sandbox/microvm/release.rs` pins it. */
export const MICROVM = { tag: "v0.1.0-dev.e5d6ef54c000", kernel: "Linux 7.3.7", userland: "Ubuntu 26.04.1", image: "nvx/ubuntu:26.04.1@v0.1.0-dev.e5d6ef54c000" } as const;

const ENGINE_NAMES: Record<EngineKind, string> = { wslc: "WSL Containers", docker: "Docker Engine", podman: "Podman", apple: "Apple Containers", windows: "Windows Containers" };
const KEY_STORE = demoOs === "mac" ? "your Keychain" : demoOs === "linux" ? "your keyring" : "Windows Credential Manager";
const megabytes = (mb: number) => (mb >= 1024 && mb % 1024 === 0 ? `${mb / 1024} GB` : `${mb} MB`);
const andList = (items: string[]) => (items.length <= 2 ? items.join(" and ") : `${items.slice(0, -1).join(", ")}, and ${items[items.length - 1]}`);

/** The limits in a sentence, as `Limits::sentence` says them. */
function limitsSentence(l: SandboxLimits): string | null {
  const uses: string[] = [];
  if (l.cpus != null) uses.push(`up to ${Math.round(l.cpus * 100) / 100} CPU${l.cpus === 1 ? "" : "s"}`);
  if (l.memoryMb != null) uses.push(`${megabytes(l.memoryMb)} of memory${l.swapMb === 0 ? " with no swap" : l.swapMb != null ? ` plus ${megabytes(l.swapMb)} of swap` : ""}`);
  const processes = l.pids != null ? `run at most ${l.pids} processes` : null;
  if (!uses.length) return processes ? `It can ${processes}.` : null;
  return processes ? `It can use ${andList(uses)}, and ${processes}.` : `It can use ${andList(uses)}.`;
}

/** Everything a sandbox can reach and change, as `reach` in src-tauri/src/sandbox/mod.rs says it. */
function reach(s: Saved): string[] {
  const engine = ENGINE_NAMES[s.engine];
  const vm = s.isolation === "microVm";
  const lines = [
    vm
      ? `Runs in a microVM of its own on Windows Hypervisor Platform, with NVX's ${MICROVM.kernel} kernel and ${MICROVM.userland}, apart from every container engine.`
      : s.isolation === "appleVm"
        ? "Runs in its own VM with its own kernel, like every Apple container."
        : `Runs on its own kernel through ${isolationLabels[s.isolation]} (${s.runtime}), not on ${engine}'s.`,
  ];
  lines.push(
    s.network.mode === "off"
      ? vm
        ? "No network: its VM has no network device, so it can't reach the internet, this computer or anything else."
        : s.engine === "apple"
          ? "No network: it's alone on a network of its own with no way out."
          : "No network: it can't reach the internet, this computer or other containers."
      : vm
        ? `Reaches only ${s.network.hosts.join(", ")} on ports 80 and 443, through Quayside's proxy on this computer. Programs have to use the HTTP_PROXY and HTTPS_PROXY settings Quayside gives them; the VM has no other way out.`
        : `Reaches only ${s.network.hosts.join(", ")} on ports 80 and 443, through Quayside's egress gateway. Programs have to use the HTTP_PROXY and HTTPS_PROXY settings Quayside gives them; everything else is blocked.`,
  );
  if (!s.shares.length) lines.push("No folders from this computer.");
  for (const share of s.shares) lines.push(share.writable ? `Reads and changes ${share.host} as ${share.target}.` : `Reads ${share.host} as ${share.target} (read-only).`);
  if (s.keys?.length) lines.push(`Gets ${andList(s.keys)} from ${KEY_STORE} in its environment, for programs in it to use.`);
  if (s.devcontainer?.dockerfile) lines.push(`Before it first starts, ${engine}'s builder builds ${s.devcontainer.dockerfile} outside the sandbox, with the network open.`);
  if (s.install && !s.installed) lines.push(`The first time it starts, runs ${s.install} inside it.`);
  for (const p of s.ports ?? []) lines.push(`Programs on this computer reach its port ${p.port} at 127.0.0.1:${p.hostPort}.`);
  if (vm) {
    const cpus = s.limits?.cpus ?? 2;
    lines.push(`It has ${cpus} CPU${cpus === 1 ? "" : "s"}, ${megabytes(s.limits?.memoryMb ?? MICROVM_DEFAULTS.memoryMb)} of memory and a ${s.vm?.diskGb ?? 16} GB disk of its own.`);
  } else {
    const limits = limitsSentence(s.limits ?? {});
    if (limits) lines.push(limits);
  }
  lines.push(
    s.agent
      ? "One agent holds a key to it: it can start and stop it, run commands in it, open its ports and read its flight record, and nothing else in Quayside."
      : "No agent has been given a key to it.",
  );
  return lines;
}

/** What an engine can't do for sandboxes, as the `refusal` functions in src-tauri/src/sandbox say it. */
export function refusals(engine: EngineKind): Sandbox["unsupported"] {
  if (engine === "apple")
    return {
      ports: "Apple's containers each run in a VM with an address of its own, so Quayside doesn't open ports to them. Reach the sandbox at its address instead.",
      snapshots: "Apple's containers can't import an image from a sandbox's files yet, so they have no snapshots.",
      keys: "Apple's containers take environment values only as arguments, where other programs can read them, so Quayside doesn't pass keys to them. Sign the agent in inside the sandbox instead.",
    };
  if (engine === "wslc") return { ports: "WSL Containers can't run sandboxes.", snapshots: "WSL Containers can't run sandboxes.", keys: null };
  return { ports: null, snapshots: null, keys: null };
}

/** A sandbox as the window reads it, on the engine in use. A microVM runs whichever engine is. */
export function view(s: Saved, engine: EngineKind = s.engine): Sandbox {
  const vm = s.isolation === "microVm";
  const status = s.engine === engine || vm ? s.status : "otherEngine";
  const policy = [s.image, s.network.mode === "allow" ? s.network.hosts.join(",") : "off", s.shares.map((x) => `${x.host}=${x.target}:${x.writable}`).join(","), (s.keys ?? []).join(","), (s.ports ?? []).map((p) => `${p.port}:${p.hostPort}`).join(",")].join("|");
  return {
    id: s.id,
    name: s.name,
    engine: s.engine,
    image: s.image,
    runtime: s.runtime,
    isolation: s.isolation,
    network: s.network,
    shares: s.shares,
    createdMs: s.createdMs,
    container: `quayside-sbx-${s.id}`,
    status,
    needsReview: s.needsReview,
    fingerprint: hex(`policy:${s.id}:${policy}`).padEnd(32, "0").slice(0, 32),
    reach: reach(s),
    agent: s.agent,
    preset: s.preset ?? null,
    command: PRESETS.find((p) => p.id === s.preset)?.command ?? null,
    keys: (s.keys ?? []).map((name) => ({ name, saved: savedKeys.has(name) })),
    env: s.env ?? [],
    install: s.install ?? null,
    installed: s.installed ?? false,
    workdir: s.workdir ?? null,
    ports: (s.ports ?? []).map((p) => ({ ...p, open: status === "running" })),
    limits: s.limits ?? {},
    limitsPending: s.limitsPending ?? false,
    devcontainer: s.devcontainer ?? null,
    snapshots: s.snapshots ?? [],
    restored: s.restored ?? null,
    recording: status === "running",
    unsupported: vm ? { ports: null, snapshots: null, keys: null } : refusals(s.engine),
    vm:
      vm && s.vm
        ? {
            processors: s.limits?.cpus ?? 2,
            memoryMb: s.limits?.memoryMb ?? MICROVM_DEFAULTS.memoryMb,
            diskGb: s.vm.diskGb,
            diskBytes: status === "notCreated" ? null : (s.vm.diskBytes ?? null),
            bootMs: status === "running" ? (s.vm.bootMs ?? null) : null,
            startedMs: status === "running" ? (s.vm.startedMs ?? null) : null,
            kernel: MICROVM.kernel,
            userland: MICROVM.userland,
            runtime: MICROVM.tag,
          }
        : null,
  };
}

let sandboxes: Saved[] = [
  {
    id: "1a2b3c4d",
    name: "web-dev",
    engine: "docker",
    image: "docker.io/library/node:22-bookworm",
    runtime: "runsc",
    isolation: "gvisor",
    network: { mode: "allow", hosts: ["github.com", "*.npmjs.org", "registry.yarnpkg.com"] },
    shares: [{ host: "C:\\src\\shop", target: "/work", writable: false }],
    createdMs: now - 2 * 86_400_000,
    status: "running",
    needsReview: false,
    agent: { agent: "cli", sinceMs: now - 40 * 60_000 },
  },
  {
    id: "5e6f7a8b",
    name: "untrusted-pr",
    engine: "docker",
    image: "docker.io/library/python:3.13-slim",
    runtime: "runsc",
    isolation: "gvisor",
    network: { mode: "off" },
    shares: [{ host: "C:\\src\\pr-482", target: "/review", writable: false }],
    createdMs: now - 600_000,
    status: "notCreated",
    needsReview: true,
    agent: null,
  },
];

export const fail = (message: string, code: EngineErrorPayload["code"] = "invalidInput"): never => {
  throw { code, message, detail: null } satisfies EngineErrorPayload;
};

/** Every sandbox, as kept. */
export const allSandboxes = () => sandboxes;

export function setSandboxes(list: Saved[]) {
  sandboxes = list;
}

export function findSandbox(id: string): Saved {
  return sandboxes.find((s) => s.id === id) ?? fail("That sandbox was deleted.");
}

/** Changes a sandbox and returns it as the window reads it. */
export function updateSandbox(id: string, patch: Partial<Saved>): Sandbox {
  const next = { ...findSandbox(id), ...patch };
  sandboxes = sandboxes.map((s) => (s.id === id ? next : s));
  return view(next);
}

/**
 * What the feature fixture adds to a start and a create: the devcontainer a file describes, a host
 * the gateway refused, and what a running sandbox records.
 */
export const hooks: {
  devSource?: (file: string) => NonNullable<Sandbox["devcontainer"]> | null;
  refused?: (s: Saved, host: string, method: string) => void;
  noted?: (s: Saved, by: string, text: string) => void;
  installed?: (s: Saved, by: string, ok: boolean, output: string, durationMs: number) => void;
} = {};

/** Whether a sandbox's hosts let it reach `host`, as `egress::allows_host` matches them. */
export function allows(network: Sandbox["network"], host: string): boolean {
  if (network.mode === "off") return false;
  return network.hosts.some((h) => h === host || (h.startsWith("*.") && (host === h.slice(2) || host.endsWith(h.slice(1)))));
}

/** The registry an install command downloads from first, and what its tool prints. */
function installer(install: string) {
  if (/\b(pip3?|uv|poetry)\b/.test(install)) {
    const pkg = install.split(/\s+/).pop() ?? "package";
    return {
      host: "pypi.org",
      ok: [`Collecting ${pkg}`, `  Downloading ${pkg.replace(/-/g, "_")}-0.86.1-py3-none-any.whl (2.4 MB)`, "Installing collected packages: ...", `Successfully installed ${pkg}-0.86.1`],
      refused: [`ERROR: Could not find a version that satisfies the requirement ${pkg} (from versions: none)`, "ProxyError('Cannot connect to proxy.', OSError('Tunnel connection failed: 403 Forbidden'))"],
    };
  }
  if (/\bdotnet\b/.test(install))
    return {
      host: "api.nuget.org",
      ok: ["Determining projects to restore...", "Restored /workspaces/orders-api/src/Orders.Api/Orders.Api.csproj (in 6.2 sec)."],
      refused: ["error NU1301: Unable to load the service index for source https://api.nuget.org/v3/index.json.", "Response status code does not indicate success: 403 (Forbidden)."],
    };
  const pkg = install.split(/\s+/).pop() ?? "package";
  return {
    host: "registry.npmjs.org",
    ok: [`npm install -g ${pkg}`, "added 3 packages in 7s", "1 package is looking for funding", "  run `npm fund` for details"],
    refused: ["npm error code E403", `npm error 403 403 Forbidden - GET https://registry.npmjs.org/${pkg.replaceAll("/", "%2f")}`],
  };
}

/** Runs a sandbox's install command: its output to `send`, and why it failed, when it did. */
export function installSteps(s: Saved, send: (step: SandboxStep) => void, by: string): { steps: (() => void)[]; result: () => string | null } {
  const install = s.install ?? "";
  const tool = installer(install);
  const reachable = allows(s.network, tool.host);
  const lines = reachable ? tool.ok : tool.refused;
  const began = Date.now();
  const steps = [() => send({ step: "install", state: "running" }), ...lines.map((text) => () => send({ step: "install", state: "running", text }))];
  steps.push(() => {
    if (reachable) send({ step: "install", state: "done" });
    else {
      send({ step: "install", state: "failed", text: lines.join("\n") });
      hooks.refused?.(s, tool.host, "CONNECT");
    }
    hooks.installed?.(s, by, reachable, lines.join("\n"), Date.now() - began);
  });
  return { steps, result: () => (reachable ? null : `${install} exited with 1: ${lines.join("\n")}`) };
}

export const sandboxHandlers: Record<string, (a: Args) => unknown> = {
  sandbox_isolation: (a) => sandboxIsolation(a.engine),
  sandbox_check: (a) => new Promise((r) => setTimeout(() => r(sandboxCheck(a.engine, a.runtime)), 900)),
  sandboxes_list: (a) => sandboxes.map((s) => view(s, a.engine)),
  sandbox_create: (a) => {
    const n = a.sandbox as NewSandbox;
    if (sandboxes.some((s) => s.name.toLowerCase() === n.name.toLowerCase())) fail(`There's already a sandbox named ${n.name}.`);
    const refused = refusals(a.engine);
    if (n.keys?.length && refused.keys) fail(refused.keys, "unsupported");
    if (n.ports?.length && refused.ports) fail(refused.ports, "unsupported");
    const id = hex(`sandbox:${n.name}:${Date.now()}`).slice(0, 8);
    const dev = n.devcontainer ? (hooks.devSource?.(n.devcontainer.file) ?? fail(`${n.devcontainer.file} has no .devcontainer/devcontainer.json.`)) : null;
    const image = dev?.dockerfile ? `quayside-sbx-${id}:devcontainer` : n.image.includes("/") ? n.image : `docker.io/library/${n.image}`;
    const made: Saved = {
      id,
      name: n.name,
      engine: a.engine,
      image,
      runtime: n.runtime,
      isolation: a.engine === "apple" ? "appleVm" : "gvisor",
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
      devcontainer: dev,
      snapshots: [],
      restored: null,
    };
    sandboxes = [...sandboxes, made];
    hooks.noted?.(made, "You", "Made it");
    return view(made);
  },
  sandbox_start: (a) => {
    const s = findSandbox(a.id);
    if (s.needsReview && !a.approve) fail(`Review ${s.name} before it starts.`);
    const send = sender<SandboxStep>(a.onProgress);
    const stage = (step: SandboxStep["step"], text?: string) => [() => send({ step, state: "running" }), ...(text ? [() => send({ step, state: "running", text })] : []), () => send({ step, state: "done" })];
    const steps: (() => void)[] = [];
    if (s.devcontainer?.dockerfile && s.status === "notCreated") steps.push(...stage("build", `#8 [3/4] RUN dotnet tool install -g dotnet-ef`));
    else if (s.status === "notCreated") steps.push(...stage("pull", `${s.image}: Pull complete`));
    if (s.network.mode === "allow") steps.push(...stage("gateway"));
    steps.push(...stage("container"));
    if (s.ports?.length) steps.push(...stage("ports"));
    let installError: () => string | null = () => null;
    if (s.install && !s.installed) {
      const install = installSteps(s, send, "Quayside's install step");
      steps.push(...install.steps);
      installError = install.result;
    }
    return timeline(a.jobId, 220, steps, () => {
      const error = installError();
      const next = updateSandbox(a.id, { status: "running", needsReview: false, installed: s.installed || (!!s.install && !error) });
      hooks.noted?.(findSandbox(a.id), "You", "Started it");
      return { sandbox: next, installError: error };
    });
  },
  sandbox_stop: (a) => {
    const next = updateSandbox(a.id, { status: "stopped" });
    hooks.noted?.(findSandbox(a.id), "You", "Stopped it");
    return next;
  },
  sandbox_remove: (a) => {
    sandboxes = sandboxes.filter((s) => s.id !== a.id);
    return null;
  },
  sandbox_hand_off: (a) => ({
    key: hex(`key:${a.id}:${Date.now()}`).padEnd(64, "0").slice(0, 64),
    sandbox: updateSandbox(a.id, { agent: { agent: a.agent, sinceMs: Date.now() } }),
  }),
  sandbox_revoke: (a) => updateSandbox(a.id, { agent: null }),
};
