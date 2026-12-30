/**
 * Settings > WSL distros (docs/specs/w1-wsl-integration.md): Docker inside each WSL distro, turned on
 * and off with a step timeline, and tested, all answered from memory so the switches work in the demo.
 */
import type { PlanStep, WslDistro, WslOptions, WslOverview, WslPlan, WslReport, WslStep, WslStepStatus } from "../../../src/lib/wslIntegration";
import { job, sender, type Handler } from "../plumbing";
import { onLinux, onMac, scenario } from "../world";

const id = "w1-wsl-integration";
export const scenarios = {
  [`${id}-none`]: "WSL has no distros yet.",
  [`${id}-interop`]: "Interop is off in Alpine, so turning Docker on there is blocked with the reason.",
  [`${id}-fast-path`]: "Docker Engine in Ubuntu-24.04 is the engine, so distros reach it directly; Debian is on too.",
  [`${id}-update`]: "Quayside has a newer relay for Ubuntu-24.04, and a distro that's turned on is gone from WSL.",
  [`${id}-problem`]: "The relay in Ubuntu-24.04 doesn't answer.",
};
const is = (name: string) => scenario === `${id}-${name}`;

const MIN = 60_000;
const ENGINE_LINE = "Docker Engine 25.0.3 (API 1.44) answered in 24 ms through Quayside";

interface Demo {
  name: string;
  default: boolean;
  version: number;
  running: boolean;
  user: string;
  home: string;
  shell: "bash" | "sh";
  systemd: boolean;
  docker: boolean;
  interop: boolean;
  options: WslOptions | null;
  lastUsedMs: number | null;
  outdated: boolean;
  problem: string | null;
}

const ubuntuOn: WslOptions = { currentContext: true, dockerHost: false, rootSocket: false };

const distros: Demo[] = is("none")
  ? []
  : [
      {
        name: "Ubuntu-24.04",
        default: true,
        version: 2,
        running: true,
        user: "dev",
        home: "/home/dev",
        shell: "bash",
        systemd: true,
        docker: true,
        interop: true,
        options: ubuntuOn,
        lastUsedMs: Date.now() - 4 * MIN,
        outdated: is("update"),
        problem: is("problem") ? "The relay didn't answer: quayside-wsl-relay: process 412 isn't the relay" : null,
      },
      {
        name: "Debian",
        default: false,
        version: 2,
        running: is("fast-path"),
        user: "dev",
        home: "/home/dev",
        shell: "bash",
        systemd: false,
        docker: false,
        interop: true,
        options: is("fast-path") ? { currentContext: true, dockerHost: true, rootSocket: false } : null,
        lastUsedMs: is("fast-path") ? Date.now() - 2 * 60 * MIN : null,
        outdated: false,
        problem: null,
      },
      { name: "Alpine", default: false, version: 2, running: true, user: "root", home: "/root", shell: "sh", systemd: false, docker: false, interop: !is("interop"), options: null, lastUsedMs: null, outdated: false, problem: null },
    ];
// ?scenario=long: a turned-on distro whose name, user and paths are all long.
if (scenario === "long")
  distros.push({
    name: "platform-engineering-ubuntu-24.04-customer-orders-reconciliation",
    default: false,
    version: 2,
    running: true,
    user: "customer-orders-reconciliation-service",
    home: "/home/customer-orders-reconciliation-service",
    shell: "bash",
    systemd: true,
    docker: true,
    interop: true,
    options: { currentContext: true, dockerHost: true, rootSocket: true },
    lastUsedMs: Date.now() - 30 * MIN,
    outdated: false,
    problem: null,
  });
let missing: string[] = is("update") ? ["Ubuntu-22.04"] : [];

const find = (name: unknown) => distros.find((d) => d.name === name);
const fail = (message: string) => Promise.reject({ code: "invalidInput", message, detail: null });

function profile(d: Demo) {
  return d.shell === "bash" ? `${d.home}/.bashrc` : `${d.home}/.profile`;
}

/** The plan the backend works out for a distro and the choices made (src-tauri/src/distros/plan.rs). */
function plan(d: Demo, options: WslOptions): WslPlan {
  const blocked = d.interop
    ? null
    : "Interop is off in this distro: /etc/wsl.conf has enabled=false in its [interop] section, so it can't start Quayside's bridge. Remove that line, then run wsl --shutdown in Windows.";
  const socket = `${d.home}/.quayside/docker.sock`;
  const step = (id: string, title: string, detail: string, root = false): PlanStep => ({ id, title, detail, root });
  const steps = [
    step("relay", "Copy the relay", `quayside-wsl-relay, 619 KB, to ${d.home}/.quayside/bin`),
    step("conf", "Point the relay at Quayside", `${d.home}/.quayside/relay.conf names C:\\Program Files\\Quayside\\quayside.exe`),
    d.systemd
      ? step("start", "Start the relay with the distro", `A systemd user unit, ${d.home}/.config/systemd/user/quayside-wsl-relay.service`)
      : step("start", "Start the relay when a shell opens", `Adds Quayside's lines to ${profile(d)}, which run ${d.home}/.quayside/env.sh`),
  ];
  if (options.dockerHost) steps.push(step("dockerHost", "Set DOCKER_HOST", `DOCKER_HOST=unix://${socket} in new shells`));
  steps.push(step("run", "Start the relay", `It listens on ${socket}`), step("context", "Create the quayside Docker context", `In ${d.home}/.docker/contexts, for unix://${socket}`));
  if (options.currentContext) steps.push(step("currentContext", "Make quayside the current context", `In ${d.home}/.docker/config.json${d.docker ? ", in place of default" : ""}`));
  if (options.rootSocket)
    steps.push(
      step(
        "rootSocket",
        "Answer at /var/run/docker.sock",
        `As root: links it to ${socket}, and ${d.systemd ? "/etc/tmpfiles.d/quayside-docker.conf" : "a boot command in /etc/wsl.conf"} links it again at each start`,
        true,
      ),
    );
  steps.push(step("check", "Check that Docker answers", "Asks the engine selected in Quayside for its version, through the relay"));
  const install = d.name === "Alpine" ? "apk add docker-cli" : "sudo apt install docker-cli";
  const folders = `Folders that containers mount from ${d.name} are shared with the engine as they're used: through Windows on WSL Containers, and as root under /mnt/wsl/quayside/mounts on engines in WSL's VM. Turning Docker off here stops sharing them.`;
  return {
    distro: d.name,
    user: d.user,
    home: d.home,
    start: d.systemd ? "systemd" : "profile",
    options,
    rootSocket: { available: true, reason: null },
    replacesContext: d.docker ? "default" : null,
    steps,
    blocked,
    notes: [...(d.docker ? [] : [`The docker CLI isn't installed in ${d.name}. Testcontainers and other clients work without it; for docker itself, run ${install}.`]), folders],
  };
}

/** What turning a distro on recorded, in the sentences the backend writes. */
function changes(d: Demo): string[] {
  if (!d.options) return [];
  const list = [`Made the folder ${d.home}/.quayside`, `Wrote ${d.home}/.quayside/bin/quayside-wsl-relay`, `Wrote ${d.home}/.quayside/relay.conf`];
  if (d.systemd) list.push(`Wrote ${d.home}/.config/systemd/user/quayside-wsl-relay.service`);
  if (!d.systemd || d.options.dockerHost) list.push(`Wrote ${d.home}/.quayside/env.sh`, `Added Quayside's lines to ${profile(d)}`);
  list.push("Started the relay", `Wrote ${d.home}/.docker/contexts/meta/7a00…/meta.json`);
  if (d.options.currentContext) list.push(`Made quayside the current Docker context in ${d.home}/.docker/config.json${d.docker ? ", in place of default" : ""}`);
  if (d.options.rootSocket) list.push(`Linked /var/run/docker.sock to ${d.home}/.quayside/docker.sock`);
  return list;
}

function view(d: Demo): WslDistro {
  const on = !!d.options;
  return {
    name: d.name,
    default: d.default,
    version: d.version,
    running: d.running,
    enabled: on,
    enabledAtMs: on ? Date.now() - 3 * 24 * 60 * MIN : null,
    start: on ? (d.systemd ? "systemd" : "profile") : null,
    options: d.options,
    relay:
      on && d.running && !d.problem
        ? {
            version: "0.1.0",
            running: true,
            answers: true,
            startedMs: Date.now() - 50 * MIN,
            lastConnectionMs: d.lastUsedMs,
            fastPath: is("fast-path"),
            interop: d.interop,
            bridgeFound: true,
            lastLog: null,
          }
        : null,
    outdated: on && d.outdated,
    problem: on ? d.problem : null,
    changes: changes(d),
  };
}

function overview(): WslOverview {
  if (onMac || onLinux) return { unavailable: "WSL is on Windows only, so Docker inside WSL distros is too.", engine: null, fastPath: null, distros: [], missing: [] };
  return {
    unavailable: null,
    engine: is("fast-path") ? "Docker Engine" : "WSL Containers",
    fastPath: is("fast-path") ? "Ubuntu-24.04" : null,
    distros: distros.map(view),
    missing: [...missing],
  };
}

const pending = (id: string, title: string, detail: string | null = null, root = false): WslStep => ({ id, title, detail, root, status: "pending", summary: "", elapsedMs: null });

/** Runs a report's steps one after another, each with its outcome, then the verdict. */
function play(args: Record<string, unknown>, report: WslReport, outcomes: [WslStepStatus, string][], verdict: NonNullable<WslReport["verdict"]>, done: () => void) {
  const send = sender<WslReport>(args.onReport);
  const snapshot = () => JSON.parse(JSON.stringify(report)) as WslReport;
  send(snapshot());
  return job<WslReport>(args.jobId as string | undefined, (resolve) => {
    const timers: number[] = [];
    const at = (ms: number, change: () => void) => timers.push(window.setTimeout(() => (change(), send(snapshot())), ms));
    outcomes.forEach(([status, summary], i) => {
      at(80 + i * 260, () => (report.steps[i].status = "running"));
      at(80 + i * 260 + 200, () => {
        Object.assign(report.steps[i], { status, summary, elapsedMs: 140 + ((i * 97) % 600) });
      });
    });
    const finish = 80 + outcomes.length * 260 + 120;
    at(finish, () => {
      report.steps.forEach((s) => s.status === "pending" && (s.status = "skip"));
      report.verdict = verdict;
      done();
    });
    timers.push(window.setTimeout(() => resolve(snapshot()), finish + 20));
    return () => timers.forEach((t) => window.clearTimeout(t));
  });
}

function enable(args: Record<string, unknown>) {
  const d = find(args.name);
  if (!d) return fail(`WSL has no distro called ${String(args.name)}.`);
  const options = args.options as WslOptions;
  const p = plan(d, options);
  if (p.blocked) return Promise.reject({ code: "unsupported", message: p.blocked, detail: null });
  const report: WslReport = { action: "turnOn", distro: d.name, startedMs: Date.now(), steps: p.steps.map((s) => pending(s.id, s.title, s.detail, s.root)), verdict: null };
  const said: Record<string, string> = {
    relay: `Copied to ${d.home}/.quayside/bin`,
    conf: "It starts /mnt/c/Program Files/Quayside/quayside.exe",
    start: d.systemd ? "Added a systemd user unit" : `Added Quayside's lines to ${profile(d)}`,
    dockerHost: `New shells get DOCKER_HOST=unix://${d.home}/.quayside/docker.sock`,
    run: `Listening on ${d.home}/.quayside/docker.sock${d.systemd ? " under systemd" : ""}`,
    context: `docker --context quayside reaches unix://${d.home}/.quayside/docker.sock`,
    currentContext: d.docker ? "docker uses quayside now, in place of default" : "docker uses quayside now",
    rootSocket: `/var/run/docker.sock links to ${d.home}/.quayside/docker.sock`,
    check: ENGINE_LINE,
  };
  return play(args, report, p.steps.map((s) => ["pass", said[s.id] ?? "Done"]), { status: "pass", summary: `Docker in ${d.name} reaches the engine selected in Quayside.`, fix: null, action: null }, () => {
    d.options = options;
    d.running = true;
    d.outdated = false;
    d.problem = null;
    d.lastUsedMs = Date.now();
  });
}

function disable(args: Record<string, unknown>) {
  const d = find(args.name);
  if (!d?.options) return fail(`Docker in ${String(args.name)} isn't turned on.`);
  const groups: [string, string][] = [
    ["relay", "Stop the relay"],
    ...(d.options.currentContext ? ([["currentContext", "Put back the current Docker context"]] as [string, string][]) : []),
    ["context", "Remove the quayside Docker context"],
    ...(!d.systemd || d.options.dockerHost ? ([["profile", "Remove Quayside's lines from the shell profile"]] as [string, string][]) : []),
    ...(d.options.rootSocket ? ([["rootSocket", "Remove /var/run/docker.sock"]] as [string, string][]) : []),
    ...(d.systemd ? ([["unit", "Remove the systemd user unit"]] as [string, string][]) : []),
    ["files", "Remove the relay and its files"],
  ];
  const report: WslReport = { action: "turnOff", distro: d.name, startedMs: Date.now(), steps: groups.map(([gid, title]) => pending(gid, title, null, gid === "rootSocket")), verdict: null };
  return play(
    args,
    report,
    groups.map(() => ["pass", "Done"]),
    { status: "pass", summary: `Docker in ${d.name} no longer reaches Quayside, and what Quayside changed there is undone.`, fix: null, action: null },
    () => {
      d.options = null;
      d.lastUsedMs = null;
      d.outdated = false;
      d.problem = null;
    },
  );
}

function test(args: Record<string, unknown>) {
  const d = find(args.name);
  if (!d) return fail(`WSL has no distro called ${String(args.name)}.`);
  const report: WslReport = {
    action: "test",
    distro: d.name,
    startedMs: Date.now(),
    steps: [pending("distro", "Distro running"), pending("interop", "WSL interop"), pending("relay", "Relay"), pending("quayside", "Docker through Quayside"), pending("docker", "docker CLI")],
    verdict: null,
  };
  const started: [WslStepStatus, string] = d.running ? ["pass", "Running"] : ["pass", "Started it in 1.4 s"];
  const docker: [WslStepStatus, string] = d.docker
    ? ["pass", "docker version reports 25.0.3"]
    : ["warn", `Not installed. Clients like Testcontainers work without it; for docker itself, run ${d.name === "Alpine" ? "apk add docker-cli" : "sudo apt install docker-cli"}.`];
  const ok = () => (d.running = true);
  if (d.problem)
    return play(
      args,
      report,
      [started, ["pass", "Windows programs can run"], ["fail", d.problem]],
      { status: "fail", summary: `The relay in ${d.name} didn't answer.`, fix: "Setting it up again copies the relay afresh and keeps your choices.", action: "update" },
      ok,
    );
  if (d.outdated)
    return play(
      args,
      report,
      [started, ["pass", "Windows programs can run"], ["warn", "Running, but Quayside has a newer relay or moved since this distro was turned on"], ["pass", ENGINE_LINE], docker],
      { status: "warn", summary: `Docker in ${d.name} works, and Quayside has a newer relay for it.`, fix: "Update it to keep it in step with Quayside.", action: "update" },
      ok,
    );
  return play(
    args,
    report,
    [started, ["pass", "Windows programs can run"], ["pass", "Running"], ["pass", ENGINE_LINE], docker],
    { status: "pass", summary: `Docker in ${d.name} reaches the engine selected in Quayside.`, fix: null, action: null },
    ok,
  );
}

export const handlers: Record<string, Handler> = {
  wsl_distros: () => overview(),
  wsl_distro_plan: (args) => {
    const d = find(args.name);
    return d ? plan(d, args.options as WslOptions) : fail(`WSL has no distro called ${String(args.name)}.`);
  },
  wsl_distro_enable: (args) => enable(args),
  wsl_distro_disable: (args) => disable(args),
  wsl_distro_test: (args) => test(args),
  wsl_distro_forget: (args) => {
    if (find(args.name)) return fail(`WSL still has ${String(args.name)}. Turn it off instead, which undoes what Quayside changed.`);
    missing = missing.filter((m) => m !== args.name);
    return overview();
  },
};
