/**
 * Sandboxes for the demo: Docker Engine has gVisor (checked), Podman offers krun unchecked, and WSL
 * Containers has nothing that isolates, as `src-tauri/src/sandbox/isolation.rs` reports them.
 */
import type { EngineErrorPayload, EngineKind, NewSandbox, Sandbox, SandboxIsolation } from "../../src/lib/api";
import { hex } from "./util";

const now = Date.now();
const checks = new Map<string, NonNullable<SandboxIsolation["runtimes"][number]["check"]>>([
  [
    "docker:runsc",
    { ok: true, kernel: "4.19.0-gvisor", engineKernel: "6.18.64.2-microsoft-standard-WSL2", message: "A container started with runsc on kernel 4.19.0-gvisor; ordinary containers here run on 6.18.64.2-microsoft-standard-WSL2.", atMs: now - 3_600_000 },
  ],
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

function reach(s: Omit<Sandbox, "reach">): string[] {
  const lines = [s.isolation === "appleVm" ? "Runs in its own VM with its own kernel, like every Apple container." : `Runs on its own kernel through gVisor (${s.runtime}), not on Docker Engine's.`];
  lines.push(
    s.network.mode === "off"
      ? "No network: it can't reach the internet, this computer or other containers."
      : `Reaches only ${s.network.hosts.join(", ")} on ports 80 and 443, through Quayside's egress gateway. Programs have to use the HTTP_PROXY and HTTPS_PROXY settings Quayside gives them; everything else is blocked.`,
  );
  if (!s.shares.length) lines.push("No folders from this computer.");
  for (const share of s.shares) lines.push(share.writable ? `Reads and changes ${share.host} as ${share.target}.` : `Reads ${share.host} as ${share.target} (read-only).`);
  lines.push(s.agent ? "One agent holds a key to it: it can start and stop it and run commands in it, and nothing else in Quayside." : "No agent has been given a key to it.");
  return lines;
}

function make(s: Omit<Sandbox, "reach" | "container" | "fingerprint">): Sandbox {
  const base = { ...s, container: `quayside-sbx-${s.id}`, fingerprint: hex(`policy:${s.id}`).slice(0, 32) };
  return { ...base, reach: reach(base) };
}

let sandboxes: Sandbox[] = [
  make({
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
  }),
  make({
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
  }),
];

const fail = (message: string): never => {
  throw { code: "invalidInput", message, detail: null } satisfies EngineErrorPayload;
};

function on(engine: EngineKind): Sandbox[] {
  return sandboxes.map((s) => (s.engine === engine ? s : { ...s, status: "otherEngine" }));
}

function update(id: string, patch: Partial<Sandbox>): Sandbox {
  const found = sandboxes.find((s) => s.id === id) ?? fail("That sandbox was deleted.");
  const next = make({ ...found, ...patch });
  sandboxes = sandboxes.map((s) => (s.id === id ? next : s));
  return next;
}

type Args = Record<string, any>; // eslint-disable-line @typescript-eslint/no-explicit-any

export const sandboxHandlers: Record<string, (a: Args) => unknown> = {
  sandbox_isolation: (a) => sandboxIsolation(a.engine),
  sandbox_check: (a) => new Promise((r) => setTimeout(() => r(sandboxCheck(a.engine, a.runtime)), 900)),
  sandboxes_list: (a) => on(a.engine),
  sandbox_create: (a) => {
    const n = a.sandbox as NewSandbox;
    if (sandboxes.some((s) => s.name.toLowerCase() === n.name.toLowerCase())) fail(`There's already a sandbox named ${n.name}.`);
    const made = make({
      id: hex(`sandbox:${n.name}:${Date.now()}`).slice(0, 8),
      name: n.name,
      engine: a.engine,
      image: n.image.includes("/") ? n.image : `docker.io/library/${n.image}`,
      runtime: n.runtime,
      isolation: a.engine === "apple" ? "appleVm" : "gvisor",
      network: n.network,
      shares: n.shares,
      createdMs: Date.now(),
      status: "notCreated",
      needsReview: true,
      agent: null,
    });
    sandboxes = [...sandboxes, made];
    return made;
  },
  sandbox_start: (a) =>
    new Promise((r) => setTimeout(() => r(update(a.id, { status: "running", ...(a.approve ? { needsReview: false } : {}) })), 700)),
  sandbox_stop: (a) => update(a.id, { status: "stopped" }),
  sandbox_remove: (a) => {
    sandboxes = sandboxes.filter((s) => s.id !== a.id);
    return null;
  },
  sandbox_hand_off: (a) => ({
    key: hex(`key:${a.id}:${Date.now()}`).padEnd(64, "0").slice(0, 64),
    sandbox: update(a.id, { agent: { agent: a.agent, sinceMs: Date.now() } }),
  }),
  sandbox_revoke: (a) => update(a.id, { agent: null }),
};
