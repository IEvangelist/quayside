/**
 * Remote engines over SSH (docs/specs/w2-remote-engines.md): the engines added on other computers,
 * the host and key pickers, the streamed connection test with its host-key check, and switching to
 * one, all answered from memory.
 *
 * What a test finds depends on the host typed, so a flow can reach each outcome: a host this
 * computer hasn't trusted yet offers a host key first; one whose name has "offline" in it doesn't
 * answer; the user "nobody" is turned away; Podman on a host with "nosocket" in its name has its API
 * socket off. Every other host passes.
 */
import type { ActiveEngine, EngineErrorPayload, EngineInfo, EngineState } from "../../../src/lib/api";
import type { Draft, HostKey, KeyFile, Latency, RemoteEngine, RemoteKind, RemoteOverview, RemoteReport, RemoteStep, RemoteView, SshHost, StepStatus } from "../../../src/lib/remoteEngines";
import { internals, job, sender, type Args, type Handler } from "../plumbing";
import { engines, onLinux, onMac, scenario } from "../world";

const id = "w2-remote-engines";
export const scenarios = {
  [`${id}-added`]: "Two remote engines are added: build-box runs Docker Engine and answers in 2 ms; gpu-lab runs Podman 180 ms away.",
  [`${id}-unreachable`]: "build-box is added but doesn't answer, so switching to it fails with ssh's reason.",
  [`${id}-no-ssh`]: "This computer has no SSH client, so Add Remote Engine says how to get one.",
  [`${id}-agent-off`]: "Windows' OpenSSH Authentication Agent service is disabled, so a test warns about it.",
  [`${id}-no-docker`]: "This computer has no docker CLI, so Add Remote Engine warns when Docker Engine is chosen.",
};
const is = (name: string) => scenario === `${id}-${name}`;
// remote-ports.ts's scenarios forward build-box's ports, w3-engine-overview.ts counts them on
// build-box's tile, and portability-remote's check apps against these two engines, so they add
// the engines too.
const added = is("added") || is("unreachable") || scenario.startsWith("remote-ports-") || scenario === "w3-engine-overview-forwards" || scenario.startsWith("portability-remote-");

const HOME = onMac ? "/Users/you" : onLinux ? "/home/you" : "C:\\Users\\you";
const SEP = onMac || onLinux ? "/" : "\\";
const sshDir = `${HOME}${SEP}.ssh`;
const SSH_PATH = onMac || onLinux ? "/usr/bin/ssh" : "C:\\Windows\\System32\\OpenSSH\\ssh.exe";
const SSH_VERSION = onMac ? "OpenSSH_9.9p2, LibreSSL 3.3.6" : onLinux ? "OpenSSH_9.6p1 Ubuntu-3ubuntu13.5, OpenSSL 3.0.13" : "OpenSSH_for_Windows_9.5p2, LibreSSL 3.8.2";

const KEY_ED25519: HostKey = { keyType: "ED25519", fingerprint: "SHA256:q2W7xK0bR4mN8pZt5vYc1eLh9sDg3fJa6uQo0iTnXwE" };
const HOST_KEY: HostKey = { keyType: "ED25519", fingerprint: "SHA256:Zk3P9mWq7Lr2Vb8Nc4Xs1Ht6Jd0Fg5Ya9Ue2Oi7Ty3A" };

const sshHosts: SshHost[] = [
  { alias: "build-box", hostName: "build-box.lan", user: "dev", port: null, identityFile: "~/.ssh/id_ed25519", proxyJump: null },
  { alias: "gpu-lab", hostName: "10.0.0.42", user: "ops", port: 2222, identityFile: null, proxyJump: "bastion" },
  { alias: "staging", hostName: "staging.internal.example", user: "deploy", port: null, identityFile: null, proxyJump: null },
];

const keyFiles: KeyFile[] = [
  { path: `${sshDir}${SEP}id_ed25519`, key: KEY_ED25519, comment: "you@laptop", encrypted: false, problem: null },
  { path: `${sshDir}${SEP}work_rsa`, key: { keyType: "RSA", fingerprint: "SHA256:b8Yt2Qw9Ez4Rx7Uc1Vn5Mk3Lp6Oj0Ih2Gf8Ds4Az1Cv" }, comment: "you@work", encrypted: true, problem: null },
];

/** Hosts whose key this computer already trusts. */
const trusted = new Set(["build-box", "build-box.lan", "gpu-lab", "10.0.0.42"]);

interface Demo {
  engine: RemoteEngine;
  /** What reading it finds: its version, or why it doesn't answer. */
  answers: { version: string } | { reason: string };
  ms: number;
  state: EngineState | null;
  checkedMs: number | null;
}

const MIN = 60_000;
let remotes: Demo[] = added
  ? [
      {
        engine: { id: "3f9a0c1e", name: "build-box", kind: "docker", host: "build-box", user: "dev", port: null, identity: { kind: "agent" }, socket: null, terminal: "quayside-build-box", addedMs: Date.now() - 9 * 24 * 60 * MIN },
        answers: is("unreachable") ? { reason: "build-box didn't answer within 10 seconds." } : { version: "27.3.1" },
        ms: 2,
        state: null,
        checkedMs: null,
      },
      {
        engine: { id: "b71d24a0", name: "gpu-lab", kind: "podman", host: "gpu-lab", user: "ops", port: 2222, identity: { kind: "key", path: `${sshDir}${SEP}id_ed25519` }, socket: "/run/user/1000/podman/podman.sock", terminal: "quayside-gpu-lab", addedMs: Date.now() - 2 * 24 * 60 * MIN },
        answers: { version: "5.4.1" },
        ms: 180,
        state: null,
        checkedMs: null,
      },
    ]
  : [];
let activeRemote: string | null = null;
let activeGeneration: number | null = null;

const notReady = (message: string, detail: string | null = null): EngineErrorPayload => ({ code: "notReady", message, detail });
const invalid = (message: string): Promise<never> => Promise.reject({ code: "invalidInput", message, detail: null } satisfies EngineErrorPayload);

const label = (e: Pick<RemoteEngine, "host" | "user" | "port">) => `${e.user ? `${e.user}@` : ""}${e.host}${e.port ? `:${e.port}` : ""}`;
const program = (kind: RemoteKind) => (kind === "docker" ? "docker" : "podman");
const kindName = (kind: RemoteKind) => (kind === "docker" ? "Docker Engine" : "Podman");

/** What a remote engine can't do from here, in the backend's words (`remote::notes`). */
function notes(e: RemoteEngine): EngineInfo["capabilities"] {
  const no = (feature: string, reason: string) => ({ feature, support: "unsupported" as const, reason });
  const list = [
    no("mounts.local", `Folders on this computer don't reach ${e.name}. Use a named volume, or a folder on ${e.host} like /srv/app.`),
    no("engine.data", `${e.name} keeps its images and volumes on ${e.host}. Move them there with the engine's own settings.`),
    no("engine.resources", `${e.name} gets its CPU and memory from ${e.host}. Set them there.`),
    no("engine.restart", `Restart the engine on ${e.host}, for example with sudo systemctl restart ${program(e.kind)}.`),
    no("stats.energy", `${e.name} runs on another computer, so Quayside can't estimate the energy its containers use.`),
  ];
  if (e.kind === "podman") {
    const why = `Podman on ${e.name} runs its commands on ${e.host}, so files on this computer don't reach it.`;
    list.push(no("builds.context", `${why} Build there, or use Docker Engine on ${e.host}.`), no("files.local", `${why} Copy files with Docker Engine on ${e.host}, or with scp.`), no("containers.debug.copy", why));
  }
  return list;
}

function info(d: Demo): EngineInfo {
  const base = engines.find((e) => e.kind === d.engine.kind)?.capabilities ?? [];
  const own = notes(d.engine);
  const state: EngineState = activeRemote === d.engine.id && "version" in d.answers ? { kind: "ready", version: d.answers.version } : (d.state ?? { kind: "unreachable", version: null, reason: "Not checked yet." });
  return {
    kind: d.engine.kind,
    displayName: kindName(d.engine.kind),
    state,
    executable: `ssh://${label(d.engine)}`,
    capabilities: [...base.filter((c) => !own.some((o) => o.feature === c.feature)), ...own],
  };
}

function latency(d: Demo): Latency | null {
  if (activeRemote !== d.engine.id) return null;
  return { id: d.engine.id, ms: d.ms, reach: d.ms > 150 ? "slow" : "near", atMs: Date.now(), reason: null };
}

function view(d: Demo): RemoteView {
  return {
    ...d.engine,
    label: label(d.engine),
    info: info(d),
    latency: latency(d),
    checkedMs: activeRemote === d.engine.id ? Date.now() : d.checkedMs,
    checking: checking.has(d.engine.id),
  };
}

function overview(): RemoteOverview {
  return {
    engines: remotes.map(view),
    active: activeRemote,
    ssh: is("no-ssh") ? { path: null, version: null } : { path: SSH_PATH, version: SSH_VERSION },
    dockerCli: is("no-docker") ? null : onMac ? "/opt/homebrew/bin/docker" : onLinux ? "/usr/bin/docker" : "C:\\Program Files\\Docker\\Docker\\resources\\bin\\docker.exe",
  };
}

/** Whether the remote engine is still the one in use: switching to a local engine ends it. */
async function stillActive(): Promise<boolean> {
  if (!activeRemote) return false;
  const boot = (await internals().invoke("engines_bootstrap")) as { active: ActiveEngine | null };
  if (boot.active?.generation === activeGeneration) return true;
  activeRemote = null;
  activeGeneration = null;
  return false;
}

function readState(d: Demo): EngineState {
  return "version" in d.answers ? { kind: "ready", version: d.answers.version } : { kind: "unreachable", version: null, reason: d.answers.reason };
}

/** The engines being checked now; each one's state follows as `remote://state`. */
const checking = new Set<string>();

/**
 * Answers at once with the states known, then sends each engine's state as its own check ends, as
 * the backend does: an engine that answers after about half a second, one farther away a little
 * later, and one that doesn't answer only after a long wait, holding back no other.
 */
async function check(force: boolean): Promise<RemoteOverview> {
  await stillActive();
  const due = remotes.filter((d) => d.engine.id !== activeRemote && !checking.has(d.engine.id) && (force || d.checkedMs == null || Date.now() - d.checkedMs > MIN));
  for (const d of due) {
    checking.add(d.engine.id);
    window.setTimeout(
      async () => {
        d.state = readState(d);
        d.checkedMs = Date.now();
        checking.delete(d.engine.id);
        // Read back through the handlers, so a scenario that adds to each engine (portability's facts) adds to this one too.
        const fresh = (await internals().invoke("remote_engines")) as RemoteOverview;
        emit("remote://state", fresh.engines.find((e) => e.id === d.engine.id) ?? view(d));
      },
      "version" in d.answers ? 450 + d.ms : 2_500,
    );
  }
  return overview();
}

// ───────────── The connection test ─────────────

const STEPS: [RemoteStep["id"], string][] = [
  ["client", "SSH client"],
  ["connect", "SSH connects"],
  ["engine", "Engine found"],
  ["version", "Version"],
  ["api", "API reachable"],
  ["latency", "Round-trip time"],
];

interface Outcome {
  status: StepStatus;
  summary: string;
  explanation?: string;
  evidence?: { command: string; output: string }[];
  ms: number;
}

/** `ssh -p 2222 ops@gpu-lab podman version`, as a step shows it. */
function shown(draft: Draft, words: string): string {
  const key = draft.identity.kind === "key" ? ` -i ${draft.identity.path.includes(" ") ? `"${draft.identity.path}"` : draft.identity.path}` : "";
  return `ssh${draft.port ? ` -p ${draft.port}` : ""}${key} ${draft.user ? `${draft.user}@` : ""}${draft.host} ${words}`;
}

function play(args: Args, draft: Draft): Promise<RemoteReport> {
  const send = sender<RemoteReport>(args.onReport);
  const host = draft.name;
  const kind = draft.kind;
  const name = kindName(kind);
  const known = sshHosts.find((h) => h.alias === draft.host);
  const report: RemoteReport = {
    target: `${draft.user ? `${draft.user}@` : ""}${draft.host}${draft.port ? `:${draft.port}` : ""}`,
    kind,
    startedMs: Date.now(),
    steps: STEPS.map(([sid, title]) => ({ id: sid, title, status: "pending", summary: "", explanation: null, evidence: [], elapsedMs: null })),
    verdict: null,
    hostKey: null,
    version: null,
    latencyMs: null,
    socket: null,
    hostName: known?.hostName ?? null,
  };
  const outcomes: Outcome[] = [];
  let verdict: NonNullable<RemoteReport["verdict"]> | null = null;
  const agentOff = is("agent-off") && !onMac && !onLinux && draft.identity.kind === "agent";
  const START_AGENT = "Get-Service ssh-agent | Set-Service -StartupType Automatic -PassThru | Start-Service";
  outcomes.push(
    agentOff
      ? {
          status: "warn",
          summary: "Windows' OpenSSH Authentication Agent service is disabled.",
          explanation: "Keys without a passphrase still work. To use the agent, an administrator can start the service; Quayside doesn't change services.",
          evidence: [
            { command: "ssh -V", output: SSH_VERSION },
            { command: START_AGENT, output: "" },
          ],
          ms: 30,
        }
      : { status: "pass", summary: `${SSH_VERSION}${draft.identity.kind === "agent" ? ", the agent holds 1 key" : ""}`, evidence: [{ command: "ssh -V", output: SSH_VERSION }], ms: 30 },
  );
  if (/offline/i.test(draft.host)) {
    const fix = "Check that the host is on and that a firewall lets SSH through.";
    outcomes.push({ status: "fail", summary: `${host} didn't answer within 10 seconds.`, explanation: fix, evidence: [{ command: shown(draft, "true"), output: `ssh: connect to host ${draft.host} port ${draft.port ?? 22}: Connection timed out` }], ms: 10_000 });
    verdict = { status: "fail", summary: `${host} didn't answer within 10 seconds.`, fix, snippet: null, next: null };
  } else if (!trusted.has(draft.host)) {
    outcomes.push({
      status: "fail",
      summary: `${host} offered a host key nothing on this computer trusts yet.`,
      explanation: `Compare the fingerprint with ${host}'s own (on ${host}, run: ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub). Trust it only if they match.`,
      evidence: [{ command: shown(draft, "true"), output: `${draft.host} ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKq8b1o2v5m0Y3c6x9n4p7Z2L8w5R1t3Q6e9U0i2O4yA` }],
      ms: 180,
    });
    report.hostKey = { ...HOST_KEY, host: report.target };
    verdict = {
      status: "fail",
      summary: `Check ${host}'s host key, ${HOST_KEY.keyType} ${HOST_KEY.fingerprint}, before you trust it.`,
      fix: "Trusting it records it in Quayside's own known_hosts; your ~/.ssh is left as it is.",
      snippet: null,
      next: "trust",
    };
  } else if (draft.user === "nobody") {
    const fix =
      draft.identity.kind === "key"
        ? `Add ${draft.identity.path}.pub to ~/.ssh/authorized_keys on the host, for the user you connect as.`
        : "Add your key to the SSH agent with ssh-add, or choose a key file, and make sure the host has its public key in ~/.ssh/authorized_keys.";
    outcomes.push({
      status: "fail",
      summary: `${host} didn't accept the key. It takes: publickey.`,
      explanation: fix,
      evidence: [{ command: shown(draft, "true"), output: `nobody@${draft.host}: Permission denied (publickey).` }],
      ms: 240,
    });
    verdict = { status: "fail", summary: `${host} didn't accept the key. It takes: publickey.`, fix, snippet: null, next: null };
  } else {
    const version = kind === "docker" ? "27.3.1" : "5.4.1";
    const ms = /gpu-lab|10\.0\.0\.42/.test(draft.host) ? 180 : 2;
    const user = draft.user ?? known?.user;
    outcomes.push(
      { status: "pass", summary: `Signed in${user ? ` as ${user}` : ""} with publickey; host key ED25519 ${HOST_KEY.fingerprint}`, evidence: [{ command: shown(draft, "true"), output: "" }], ms: 420 },
      { status: "pass", summary: `/usr/bin/${program(kind)}`, evidence: [{ command: shown(draft, `command -v ${program(kind)}`), output: `/usr/bin/${program(kind)}` }], ms: 160 },
      { status: "pass", summary: `${name} ${version}`, evidence: [{ command: shown(draft, kind === "docker" ? "docker version --format '{{json .}}'" : "podman version --format json"), output: "" }], ms: 240 },
    );
    if (kind === "podman" && /nosocket/i.test(draft.host)) {
      const command = draft.user === "root" ? "systemctl enable --now podman.socket" : "systemctl --user enable --now podman.socket";
      const fix = `Quayside's own calls still work. To turn the socket on, run this on ${host}:`;
      outcomes.push({
        status: "warn",
        summary: "Podman's API socket isn't on, so Docker clients can't reach this engine through Quayside.",
        explanation: fix,
        evidence: [
          { command: `${shown(draft, "podman system dial-stdio")} (then GET /_ping)`, output: "Error: cannot connect to Podman socket: dial unix /run/user/1000/podman/podman.sock: connect: no such file or directory" },
          { command, output: "" },
        ],
        ms: 300,
      });
      verdict = {
        status: "warn",
        summary: `Podman ${version} on ${host} works, ${ms} ms away. Podman's API socket isn't on, so Docker clients can't reach this engine through Quayside.`,
        fix,
        snippet: command,
        next: "add",
      };
    } else {
      outcomes.push({ status: "pass", summary: `Answered in ${kind === "docker" ? 41 : 63} ms through ${program(kind)} system dial-stdio (API ${kind === "docker" ? "1.47" : "1.41"})`, ms: kind === "docker" ? 41 : 63 });
      report.socket = kind === "podman" ? "/run/user/1000/podman/podman.sock" : null;
    }
    const slow = ms >= 150;
    const slowWhy = "Each refresh makes a few round trips. A host closer to you, or a faster link, shortens them.";
    outcomes.push(
      slow
        ? { status: "warn", summary: `${ms} ms (median of 5), so lists refresh more slowly.`, explanation: slowWhy, evidence: [{ command: shown(draft, "cat"), output: "" }], ms: ms * 5 + 20 }
        : { status: "pass", summary: `${ms} ms (median of 5)`, evidence: [{ command: shown(draft, "cat"), output: "" }], ms: ms * 5 + 20 },
    );
    report.version = version;
    report.latencyMs = ms;
    // The first warning makes the verdict, as `check::Report::conclude` does.
    verdict ??= agentOff
      ? {
          status: "warn",
          summary: `${name} ${version} on ${host} works, ${ms} ms away. Windows' OpenSSH Authentication Agent service is disabled.`,
          fix: "Keys without a passphrase still work. To use the agent, an administrator can start the service; Quayside doesn't change services.",
          snippet: START_AGENT,
          next: "add",
        }
      : slow
        ? { status: "warn", summary: `${name} ${version} on ${host} works, ${ms} ms away. Lists refresh more slowly at that distance.`, fix: slowWhy, snippet: null, next: "add" }
        : { status: "pass", summary: `${name} ${version} on ${host} is ready, ${ms} ms away.`, fix: null, snippet: null, next: "add" };
  }

  const snapshot = () => JSON.parse(JSON.stringify(report)) as RemoteReport;
  send(snapshot());
  return job<RemoteReport>(args.jobId as string | undefined, (resolve) => {
    const timers: number[] = [];
    const at = (ms: number, change: () => void) => timers.push(window.setTimeout(() => (change(), send(snapshot())), ms));
    outcomes.forEach((o, i) => {
      at(60 + i * 240, () => (report.steps[i].status = "running"));
      at(60 + i * 240 + 180, () => Object.assign(report.steps[i], { status: o.status, summary: o.summary, explanation: o.explanation ?? null, evidence: o.evidence ?? [], elapsedMs: Math.min(o.ms, 9_999) }));
    });
    const finish = 60 + outcomes.length * 240 + 80;
    at(finish, () => {
      report.steps.forEach((s) => s.status === "pending" && (s.status = "skipped"));
      report.verdict = verdict;
    });
    timers.push(window.setTimeout(() => resolve(snapshot()), finish + 20));
    return () => timers.forEach((t) => window.clearTimeout(t));
  });
}

// ───────────── Checking what Add Remote Engine sends ─────────────

/** The backend's checks on a draft (`check::Draft::check`), in its words. A test doesn't save, so it leaves names to `remote_engine_add`. */
function problem(draft: Draft, editing: string | null, names = true): string | null {
  const nameText = draft.name.trim();
  if (!nameText) return "Give the engine a name, like build-box.";
  if (!/^[A-Za-z0-9][A-Za-z0-9_.-]{0,39}$/.test(nameText)) return "Names use letters, digits, -, _ and ., and start with a letter or digit.";
  if (names && remotes.some((d) => d.engine.id !== editing && d.engine.name.toLowerCase() === nameText.toLowerCase())) return `There's already a remote engine called ${nameText}. Choose another name.`;
  if (!draft.host.trim()) return "Enter the host's name or address.";
  if (draft.identity.kind === "key" && !draft.identity.path.trim()) return "Choose the key file, or use the SSH agent.";
  return null;
}

function newId(): string {
  for (;;) {
    const next = Math.floor(Math.random() * 0xffffffff).toString(16).padStart(8, "0");
    if (!remotes.some((d) => d.engine.id === next)) return next;
  }
}

const emit = (event: string, payload: unknown) => void internals().invoke("plugin:event|emit", { event, payload });

async function select(d: Demo): Promise<ActiveEngine> {
  if (!("version" in d.answers)) {
    d.state = readState(d);
    d.checkedMs = Date.now();
    return Promise.reject(notReady(`${d.engine.name} isn't ready.`, d.answers.reason));
  }
  await new Promise((resolve) => window.setTimeout(resolve, 350));
  const active = (await internals().invoke("engine_select", { kind: d.engine.kind })) as ActiveEngine;
  activeRemote = d.engine.id;
  activeGeneration = active.generation;
  d.state = readState(d);
  d.checkedMs = Date.now();
  window.setTimeout(() => emit("remote://latency", latency(d)), 400);
  const sshHost = sshHosts.find((h) => h.alias === d.engine.host)?.hostName ?? d.engine.host;
  return { ...active, remote: { id: d.engine.id, name: d.engine.name, host: sshHost } };
}

export const handlers: Record<string, Handler> = {
  remote_engines: async () => (await stillActive(), overview()),
  remote_engines_check: (args) => check(!!args.force),
  remote_ssh_hosts: () => sshHosts,
  remote_ssh_keys: (args) => {
    if (typeof args.path !== "string") return keyFiles;
    const path = args.path;
    return [keyFiles.find((k) => k.path === path) ?? { path, key: { keyType: "ED25519", fingerprint: "SHA256:Hn4Tq8Wd2Lx6Yb0Rz3Ve9Kc1Mf5Gs7Ja2Pu4Oi8Nt6E" }, comment: "build-box deploy key", encrypted: false, problem: null }];
  },
  remote_engine_test: (args) => {
    const draft = args.draft as Draft;
    const wrong = problem(draft, null, false);
    return wrong ? invalid(wrong) : play(args, draft);
  },
  remote_engine_trust: (args) => {
    const draft = args.draft as Draft;
    if (args.fingerprint !== HOST_KEY.fingerprint) return invalid(`${draft.host} offered a different key from the one you checked. Test again and compare the new fingerprint.`);
    trusted.add(draft.host);
    return HOST_KEY;
  },
  remote_engine_add: async (args) => {
    const draft = args.draft as Draft;
    const editing = (args.id as string | null) ?? null;
    const wrong = problem(draft, editing);
    if (wrong) return invalid(wrong);
    if (editing && editing === activeRemote && (await stillActive())) return invalid(`${draft.name} is the engine in use. Switch to another engine, then change it.`);
    const previous = remotes.find((d) => d.engine.id === editing);
    const engine: RemoteEngine = {
      id: previous?.engine.id ?? newId(),
      name: draft.name.trim(),
      kind: draft.kind,
      host: draft.host.trim(),
      user: draft.user,
      port: draft.port,
      identity: draft.identity,
      socket: (args.socket as string | null) ?? previous?.engine.socket ?? null,
      terminal: `quayside-${draft.name.trim()}`,
      addedMs: previous?.engine.addedMs ?? Date.now(),
    };
    const answers = /offline/i.test(engine.host) ? { reason: `${engine.name} didn't answer within 10 seconds.` } : { version: engine.kind === "docker" ? "27.3.1" : "5.4.1" };
    const next: Demo = { engine, answers, ms: /gpu-lab|10\.0\.0\.42/.test(engine.host) ? 180 : 2, state: { kind: "ready", version: "" }, checkedMs: Date.now() };
    next.state = readState(next);
    remotes = previous ? remotes.map((d) => (d === previous ? next : d)) : [...remotes, next];
    if (args.useNow) await select(next);
    return overview();
  },
  remote_engine_remove: async (args) => {
    const d = remotes.find((r) => r.engine.id === args.id);
    if (!d) return invalid("That remote engine is gone.");
    if (d.engine.id === activeRemote && (await stillActive())) return invalid(`${d.engine.name} is the engine in use. Switch to another engine, then remove it.`);
    remotes = remotes.filter((r) => r !== d);
    return overview();
  },
  remote_engine_select: (args) => {
    const d = remotes.find((r) => r.engine.id === args.id);
    return d ? select(d) : invalid("That remote engine is gone.");
  },
};

/** The key file chooser in Add Remote Engine. */
export const dialogs: Record<string, () => unknown> = {
  "Choose your private key": () => `${HOME}${SEP}${onMac || onLinux ? "keys" : "Documents\\keys"}${SEP}build-box_ed25519`,
};
