/**
 * Windows containers (docs/specs/w3-windows-containers.md): Labs' flag, the setup page in each of
 * its states, and, while they're in use, Windows containers, images, volumes and networks of their own.
 *
 * Off until `?flags=windows-containers` (or Labs) turns it on, on Windows only. With it on, the PC
 * starts with Windows' Containers feature already on and nothing installed, so Set Up runs through to
 * ready. The scenarios start elsewhere, and `?engine=windows` starts the demo on Windows containers,
 * set up and running.
 */
import type { Container, EngineErrorPayload, EngineInfo, Image, Network, Volume } from "../../../src/lib/api";
import type { FeaturesView } from "../../../src/lib/features";
import type { HostFacts, ImageOs, SetupChange, SetupProgress, SetupStep, WindowsStatus } from "../../../src/lib/windowsContainers";
// The fit rules only: src/lib/windowsContainers.ts reads the platform, which the demo sets after its fixtures load.
import { fit } from "../../../src/lib/windowsFit";
import { demoEngine } from "../params";
import { job, sender, timeline, type Handler } from "../plumbing";
import { ago, DAY, HOUR, hex, upFor } from "../util";
import { scenario } from "../world";
import { handlers as labs, type DemoFlag } from "./w0-flags-policy";

export const flags: DemoFlag[] = [
  {
    id: "windows-containers",
    title: "Windows containers",
    summary: "Runs Windows containers beside your Linux engine, with Docker's Windows engine as a service of Quayside's own.",
    effects: [
      { kind: "downloads", text: "Downloads Docker's Windows engine, about 52 MB" },
      { kind: "installs", text: "Installs it as a Windows service that starts only when Quayside needs it" },
      { kind: "admin", text: "Asks for administrator rights once, to turn on Windows' Containers feature and install the service" },
    ],
    docs: "engines#windows-containers",
    os: ["windows"],
  },
];

export const scenarios = {
  "w3-windows-containers-setup": "A PC without Windows' Containers feature or the engine: the setup page lists everything Set Up changes",
  "w3-windows-containers-restart": "Set up, with Windows waiting to restart to finish turning on its Containers feature",
  "w3-windows-containers-stopped": "Set up, with the engine's service stopped until Quayside needs it",
  "w3-windows-containers-ready": "Set up and running: Windows containers, images and the fit of each image on this PC",
  "w3-windows-containers-home": "Windows 11 Home, which has no Containers feature",
  "w3-windows-containers-declined": "Set Up stops because Windows' administrator prompt was declined",
  "w3-windows-containers-broken": "Another account on this PC set the engine up, so this one can't use its pipe",
};

type Stage = "fresh" | "featureOff" | "restart" | "stopped" | "ready" | "home" | "broken";

const is = (name: string) => scenario === `w3-windows-containers-${name}`;
let stage: Stage =
  demoEngine === "windows" || is("ready")
    ? "ready"
    : is("setup")
      ? "featureOff"
      : is("restart")
        ? "restart"
        : is("stopped")
          ? "stopped"
          : is("home")
            ? "home"
            : is("broken")
              ? "broken"
              : "fresh";
let hypervOn = false;
/** Hyper-V turned on by Set Up, waiting for Windows to restart. */
let hypervPending = false;

const PINNED = "29.10.2";
const SERVICE = "quayside-windows-engine";
const PIPE = "\\\\.\\pipe\\quayside_windows_engine";
const PROGRAMS = "C:\\Program Files\\Quayside Windows Engine";
const DATA = "C:\\ProgramData\\Quayside Windows Engine";
const ZIP = `https://download.docker.com/win/static/stable/x86_64/docker-${PINNED}.zip`;
const ZIP_SHA = "3438bfa948dbdc580c02d2f8679589a3ff18876192ee5ec999275b27a67b54bf";
const HOST: HostFacts = { product: "Windows 11 Pro", edition: "Professional", release: "24H2", build: 26100, revision: 4652, server: false, arch: "x64" };
const HOME: HostFacts = { ...HOST, product: "Windows 11 Home", edition: "Core" };

/** Whether Labs has the flag on now, read from the flags fixture each time. */
function on(): boolean {
  const view = labs.features_list({}) as FeaturesView;
  return view.features.find((f) => f.id === "windows-containers")?.active ?? false;
}

const fail = (code: EngineErrorPayload["code"], message: string, detail: string | null = null): EngineErrorPayload => ({ code, message, detail });
const off = () => fail("unsupported", "Windows containers is off. The user can turn it on in Quayside under Settings > Labs.");

const installed = () => stage === "restart" || stage === "stopped" || stage === "ready" || stage === "broken";

function engineInfo(): EngineInfo {
  const state: EngineInfo["state"] =
    stage === "ready"
      ? { kind: "ready", version: PINNED }
      : stage === "stopped"
        ? { kind: "stopped", version: PINNED, machine: "Quayside's Windows engine service" }
        : stage === "restart"
          ? { kind: "setupRequired", version: PINNED, reason: "Restart Windows to finish turning on its Containers feature." }
          : stage === "broken"
            ? { kind: "unreachable", version: PINNED, reason: "The Windows engine belongs to another account on this PC. Set it up again from this account to use it here." }
            : stage === "home"
              ? { kind: "unreachable", version: null, reason: "Windows 11 Home doesn't have Windows' Containers feature. Windows containers need Windows 10 or 11 Pro, Enterprise or Education, or Windows Server." }
              : { kind: "setupRequired", version: PINNED, reason: "Set up turns on Windows' Containers feature and installs Docker's Windows engine as a service." };
  return {
    kind: "windows",
    displayName: "Windows Containers",
    state,
    executable: installed() ? "C:\\Users\\you\\AppData\\Roaming\\dev.quayside.app\\tools\\windows-engine\\docker.exe" : null,
    capabilities: [
      { feature: "containers.pause", support: "unsupported", reason: "Windows containers pause only with Hyper-V isolation, and Quayside pauses none of them yet. Stop the container instead." },
      { feature: "images.history", support: "available" },
      { feature: "containers.update", support: "available" },
      { feature: "containers.limits", support: "available" },
      { feature: "builds.secrets", support: "unsupported", reason: BUILDER },
      { feature: "builds.platforms", support: "unsupported", reason: BUILDER },
      { feature: "builds.cache", support: "unsupported", reason: "Docker's Windows engine keeps cached build steps as images. Removing unused images clears them." },
      { feature: "containers.debug.toolbox", support: "unsupported", reason: "The debug toolbox is a Linux image, so it can't join a Windows container's processes." },
      { feature: "containers.debug.copy", support: "unsupported", reason: "Copy In adds BusyBox, a Linux program, which can't run in a Windows container. Windows images have cmd or PowerShell already." },
    ],
  };
}

const BUILDER = "Docker's Windows engine builds with its classic builder, which has no BuildKit: no build secrets, other platforms, cache options, builders, Bake or build history.";

// ───────────── The timeline ─────────────

const fact = (label: string, value: string) => ({ label, value });
const change = (text: string, admin: boolean, restart: boolean): SetupChange => ({ text, admin, restart });

/** What `engine::windows::setup::build` says for each stage. */
function status(): WindowsStatus {
  const host = stage === "home" ? HOME : HOST;
  const blocked = stage === "home";
  const containersOn = stage !== "featureOff" && stage !== "restart" && !blocked;
  const evidence = [fact("Windows", host.product), fact("Edition", host.edition), fact("Release", "24H2"), fact("Build", "10.0.26100.4652"), fact("Architecture", "x64")];
  const steps: SetupStep[] = [
    blocked
      ? { id: "edition", title: "Windows edition", lamp: "fail", result: "Windows 11 Home doesn't have Windows' Containers feature. Windows containers need Windows 10 or 11 Pro, Enterprise or Education, or Windows Server.", evidence }
      : { id: "edition", title: "Windows edition", lamp: "ok", result: "Windows 11 Pro runs Windows containers.", evidence },
    {
      id: "containers",
      title: "Containers feature",
      evidence: [fact("Windows feature", "Containers"), fact("State", blocked ? "Not read" : containersOn ? "On" : "Off")],
      ...(blocked
        ? { lamp: "off", result: "Not available here." }
        : stage === "restart"
          ? { lamp: "warn", result: "Turned on. Windows restarts to finish." }
          : containersOn
            ? { lamp: "ok", result: "On." }
            : { lamp: "todo", result: "Off. Set Up turns it on, and Windows restarts to finish." }),
    },
    {
      id: "hyperv",
      title: "Hyper-V (optional)",
      evidence: [fact("Windows feature", "Microsoft-Hyper-V"), fact("State", blocked ? "Not read" : hypervOn ? "On" : "Off"), fact("Hypervisor running", "Yes")],
      ...(blocked
        ? { lamp: "off", result: "Not available here." }
        : hypervOn
          ? { lamp: "ok", result: "On. Containers can use Hyper-V isolation, so images built for older Windows run too." }
          : hypervPending
            ? { lamp: "warn", result: "Turned on. Windows restarts to finish." }
            : { lamp: "off", result: "Off. Containers use process isolation, which runs images built for this PC's Windows. Turn it on to run older images too." }),
    },
    {
      id: "engine",
      title: "Docker's Windows engine",
      evidence: [fact("Version", PINNED), fact("From", ZIP), fact("SHA-256", ZIP_SHA), fact("Tools folder", installed() ? "Checked against its pins" : "Not downloaded yet")],
      ...(blocked
        ? { lamp: "off", result: "Not available here." }
        : installed()
          ? { lamp: "ok", result: `Docker ${PINNED} for Windows, checked against its pinned SHA-256.` }
          : { lamp: "todo", result: `Set Up downloads Docker ${PINNED} for Windows (52 MB) from download.docker.com and checks it against its pinned SHA-256.` }),
    },
    {
      id: "service",
      title: "Engine service",
      evidence: [fact("Service", SERVICE), fact("Pipe", PIPE), fact("Starts", "When Quayside needs it")],
      ...(blocked
        ? { lamp: "off", result: "Not available here." }
        : stage === "ready"
          ? { lamp: "ok", result: `Running Docker Engine ${PINNED}.` }
          : stage === "broken"
            ? { lamp: "fail", result: "Another account on this PC set it up, so this account can't use its pipe." }
            : stage === "restart"
              ? { lamp: "off", result: "Registered. It starts after Windows restarts." }
              : stage === "stopped"
                ? { lamp: "off", result: "Stopped. Quayside starts it when you use Windows containers." }
                : { lamp: "todo", result: `Set Up registers ${SERVICE}, which starts only when Quayside needs it.` }),
    },
  ];
  const changes: SetupChange[] = [];
  if (!blocked && !installed()) {
    changes.push(change(`Download Docker ${PINNED} for Windows (52 MB) from download.docker.com into Quayside's tools folder, and check its SHA-256.`, false, false));
    if (!containersOn) changes.push(change("Turn on Windows' Containers feature.", true, true));
    changes.push(change(`Copy the engine into ${PROGRAMS}, where only administrators can change it, and check its SHA-256 there.`, true, false));
    changes.push(change(`Register the service ${SERVICE}, listening on ${PIPE}. It starts only when Quayside needs it.`, true, false));
    changes.push(
      change(`Keep its images, containers and volumes in ${DATA}, which only administrators can change. A folder there that others can change, or a link, is moved aside first.`, true, false),
    );
    changes.push(change("Let your account start and stop the service and use its pipe, so Quayside never asks for administrator rights again.", true, false));
  }
  const verdict: WindowsStatus["verdict"] = blocked
    ? { kind: "blocked", reason: "Windows 11 Home doesn't have Windows' Containers feature. Windows containers need Windows 10 or 11 Pro, Enterprise or Education, or Windows Server." }
    : stage === "restart"
      ? { kind: "restart" }
      : stage === "stopped"
        ? { kind: "stopped" }
        : stage === "ready"
          ? { kind: "ready", version: PINNED }
          : stage === "broken"
            ? { kind: "broken", reason: "Another account on this PC set up the Windows engine. Set it up again from this account to use it here." }
            : { kind: "setup" };
  return {
    host,
    steps,
    verdict,
    changes,
    hypervChange: !blocked && !hypervOn && !hypervPending ? change("Turn on Hyper-V, so containers can use Hyper-V isolation.", true, true) : null,
    process: !blocked,
    hyperv: !blocked && hypervOn,
    engine: {
      service: SERVICE,
      pipe: PIPE,
      programDir: PROGRAMS,
      dataRoot: DATA,
      pinned: PINNED,
      installed: installed() ? PINNED : null,
      download: ZIP,
      sha256: ZIP_SHA,
      account: installed() ? "CONTOSO\\you" : null,
    },
  };
}

// ───────────── Windows' own world ─────────────

interface WinImage {
  repository: string;
  tag: string;
  osVersion: string;
  arch: string;
  sizeBytes: number;
  createdAgo: number;
}

const IMAGES: WinImage[] = [
  { repository: "mcr.microsoft.com/windows/nanoserver", tag: "ltsc2025", osVersion: "10.0.26100.4652", arch: "amd64", sizeBytes: 309_000_000, createdAgo: 12 * DAY },
  { repository: "mcr.microsoft.com/windows/servercore/iis", tag: "windowsservercore-ltsc2022", osVersion: "10.0.20348.3932", arch: "amd64", sizeBytes: 5_310_000_000, createdAgo: 19 * DAY },
  { repository: "mcr.microsoft.com/dotnet/framework/aspnet", tag: "4.8.1-windowsservercore-ltsc2019", osVersion: "10.0.17763.7558", arch: "amd64", sizeBytes: 9_140_000_000, createdAgo: 26 * DAY },
  { repository: "contoso/orders-api", tag: "1.4", osVersion: "10.0.26100.4652", arch: "amd64", sizeBytes: 412_000_000, createdAgo: 2 * DAY },
];
const imageId = (i: WinImage) => `sha256:${hex(`win-image:${i.repository}:${i.tag}`)}`;
const reference = (i: WinImage) => `${i.repository}:${i.tag}`;

interface WinContainer {
  name: string;
  image: WinImage;
  command: string;
  state: Container["state"];
  upFor: number;
  ports: Container["ports"];
  project: string | null;
  service: string | null;
}

const CONTAINERS: WinContainer[] = [
  { name: "orders-iis-1", image: IMAGES[1], command: "C:\\ServiceMonitor.exe w3svc", state: "running", upFor: 3 * HOUR, ports: [{ hostIp: "127.0.0.1", hostPort: 8080, containerPort: 80, protocol: "tcp" }], project: "orders", service: "iis" },
  { name: "orders-api-1", image: IMAGES[3], command: "C:\\app\\Orders.Api.exe", state: "running", upFor: 3 * HOUR, ports: [{ hostIp: "127.0.0.1", hostPort: 5080, containerPort: 5080, protocol: "tcp" }], project: "orders", service: "api" },
  { name: "legacy-aspnet", image: IMAGES[2], command: "C:\\ServiceMonitor.exe w3svc", state: "exited", upFor: 0, ports: [], project: null, service: null },
];

function containers(): Container[] {
  return CONTAINERS.map((c) => ({
    id: hex(`win-container:${c.name}`),
    name: c.name,
    image: reference(c.image),
    command: c.command,
    state: c.state,
    health: null,
    status: c.state === "running" ? upFor(c.upFor) : "Exited (0) 2 days ago",
    createdAt: ago(c.upFor + DAY),
    ports: c.ports,
    composeProject: c.project,
    composeService: c.service,
    networks: c.project ? [`${c.project}_default`] : ["nat"],
  }));
}

function images(): Image[] {
  return IMAGES.map((i) => ({
    id: imageId(i),
    repository: i.repository,
    tag: i.tag,
    sizeBytes: i.sizeBytes,
    createdAt: ago(i.createdAgo),
    containers: CONTAINERS.filter((c) => c.image === i).length,
  }));
}

const volumes: Volume[] = [
  { name: "orders_iis-logs", driver: "local", mountpoint: `${DATA}\\volumes\\orders_iis-logs\\_data`, createdAt: ago(5 * DAY) },
  { name: "orders_data", driver: "local", mountpoint: `${DATA}\\volumes\\orders_data\\_data`, createdAt: ago(5 * DAY) },
];

const networks: Network[] = [
  { id: hex("win-net:nat"), name: "nat", driver: "nat", internal: false, ipv6: false, builtin: true, createdAt: ago(9 * DAY) },
  { id: hex("win-net:none"), name: "none", driver: "null", internal: false, ipv6: false, builtin: true, createdAt: ago(9 * DAY) },
  { id: hex("win-net:orders"), name: "orders_default", driver: "nat", internal: false, ipv6: false, builtin: false, createdAt: ago(5 * DAY) },
];

function imageOs(i: WinImage): ImageOs {
  const build = Number(i.osVersion.split(".")[2]);
  const read = fit(HOST, "windows", i.arch, build);
  const release = { 26100: "Windows Server 2025", 20348: "Windows Server 2022", 17763: "Windows Server 2019" }[build] ?? null;
  return { os: "windows", osVersion: i.osVersion, arch: i.arch, build, release, fit: read.fit, reason: read.reason };
}

/** Docker's inspect of a Windows image: its OS, build and architecture are what Run and Images read. */
function imageInspect(i: WinImage) {
  return {
    Id: imageId(i),
    RepoTags: [reference(i)],
    Created: ago(i.createdAgo),
    Size: i.sizeBytes,
    Os: "windows",
    OsVersion: i.osVersion,
    Architecture: i.arch,
    Config: { Cmd: ["c:\\windows\\system32\\cmd.exe"], Env: [], WorkingDir: "", ExposedPorts: i.repository.includes("iis") ? { "80/tcp": {} } : null },
  };
}

function containerInspect(c: WinContainer) {
  const network = c.project ? `${c.project}_default` : "nat";
  return {
    Id: hex(`win-container:${c.name}`),
    Name: `/${c.name}`,
    Created: ago(c.upFor + DAY),
    Image: imageId(c.image),
    Platform: "windows",
    State: { Status: c.state, Running: c.state === "running", ExitCode: 0, StartedAt: ago(c.upFor), FinishedAt: c.state === "running" ? "0001-01-01T00:00:00Z" : ago(2 * DAY) },
    Config: {
      Image: reference(c.image),
      Cmd: c.command.split(" "),
      Env: [],
      WorkingDir: "",
      Labels: c.project ? { "com.docker.compose.project": c.project, "com.docker.compose.service": c.service ?? "" } : {},
    },
    HostConfig: {
      Isolation: imageOs(c.image).fit === "hyperv" ? "hyperv" : "process",
      NetworkMode: network,
      RestartPolicy: { Name: "no", MaximumRetryCount: 0 },
      PortBindings: Object.fromEntries(c.ports.map((p) => [`${p.containerPort}/${p.protocol}`, [{ HostIp: p.hostIp, HostPort: String(p.hostPort) }]])),
    },
    NetworkSettings: { Networks: { [network]: { IPAddress: c.state === "running" ? `172.29.${c.name.length}.${CONTAINERS.indexOf(c) + 10}` : "" } } },
    Mounts: [],
  };
}

// ───────────── Commands ─────────────

/** While the flag is on, on Windows: Windows containers beside the Linux engines. */
export const engines = (): EngineInfo[] => (on() ? [engineInfo()] : []);

export const handlers: Record<string, Handler> = {
  windows_engine_status: () => (on() ? status() : Promise.reject(off())),
  windows_engine_setup: (a) => {
    if (!on()) return Promise.reject(off());
    const send = sender<SetupProgress>(a.onProgress);
    const say = (step: string | null, line: string) => () => send({ step, line });
    const declined = is("declined");
    const restart = stage === "featureOff";
    const steps = [
      say("edition", "Windows 11 Pro runs Windows containers."),
      say("engine", "Checking Docker's Windows engine…"),
      say("engine", `Downloading Docker's Windows engine ${PINNED}…`),
      say("engine", "Docker's Windows engine: 60%"),
      say("engine", `Docker's Windows engine ${PINNED} matches its pinned SHA-256. Unpacking…`),
      say(null, "Windows asks for administrator approval…"),
      ...(declined
        ? []
        : [
            say(null, "Approved. Windows is making the changes."),
            ...(restart ? [say("containers", "Turning on Windows' Containers feature. This takes a minute or two.")] : []),
            ...(a.hyperv ? [say("hyperv", "Turning on Hyper-V…")] : []),
            say("engine", "Copying the engine into Program Files, checking it and registering its service…"),
            restart || a.hyperv ? say("service", "Registered. Windows has to restart to finish; after that, using Windows containers starts the engine.") : say("service", "Starting the engine…"),
            ...(restart || a.hyperv ? [] : [say("service", "The engine is running.")]),
          ]),
    ];
    return job<WindowsStatus>(a.jobId, (resolve, reject) => {
      let i = 0;
      const timer = window.setInterval(() => {
        if (i < steps.length) return steps[i++]();
        window.clearInterval(timer);
        if (declined) return reject(fail("command", "Windows didn't get administrator approval, so nothing changed."));
        stage = restart || a.hyperv ? "restart" : "ready";
        hypervPending = !!a.hyperv;
        resolve(status());
      }, 420);
      return () => window.clearInterval(timer);
    });
  },
  windows_engine_remove: (a) => {
    if (!on()) return Promise.reject(off());
    const send = sender<SetupProgress>(a.onProgress);
    const steps = [
      () => send({ step: null, line: "Windows asks for administrator approval…" }),
      () => send({ step: null, line: "Approved. Windows is making the changes." }),
      () => send({ step: "service", line: "Stopping and removing the service…" }),
      () => send({ step: "files", line: "Removing the engine's programs…" }),
      ...(a.data ? [() => send({ step: "data", line: "Removing its images, containers and volumes…" })] : []),
    ];
    return timeline(a.jobId, 380, steps, () => {
      stage = "fresh";
      return status();
    });
  },
  windows_engine_service: (a) => {
    if (!on()) return Promise.reject(off());
    return new Promise((resolve) =>
      setTimeout(() => {
        stage = a.run ? "ready" : "stopped";
        resolve(status());
      }, 600),
    );
  },
  windows_images_os: (a) => {
    if (a.engine !== "windows") return Promise.reject(fail("unsupported", "Only Windows containers have Windows builds to compare."));
    const ids = a.ids as string[];
    return Object.fromEntries(IMAGES.filter((i) => ids.includes(imageId(i))).map((i) => [imageId(i), imageOs(i)]));
  },
  windows_host: () => (on() ? { host: stage === "home" ? HOME : HOST, hyperv: hypervOn } : Promise.reject(off())),
};

/** Windows containers' own containers, images, volumes and networks, while they're the engine in use. */
export const worlds: Record<string, Record<string, Handler>> = {
  windows: {
    containers_list: () => containers(),
    images_list: () => images(),
    volumes_list: () => volumes,
    networks_list: () => networks,
    containers_stats: () => [],
    apps_list: () => [],
    object_inspect: (a) => {
      const found =
        a.object === "image"
          ? IMAGES.find((i) => imageId(i) === a.id || reference(i) === a.id)
          : a.object === "container"
            ? CONTAINERS.find((c) => hex(`win-container:${c.name}`) === a.id || c.name === a.id)
            : undefined;
      if (!found) return Promise.reject(fail("command", `Error: No such ${String(a.object)}: ${String(a.id)}`));
      return "repository" in found ? imageInspect(found) : containerInspect(found);
    },
    container_run: (a) => hex(`win-run:${String(a.spec?.image)}:${Date.now()}`),
    engine_prepare: (a) => {
      const send = sender<string>(a.onOutput);
      if (stage !== "stopped") return Promise.reject(fail("unsupported", "Set up turns on Windows' Containers feature and installs Docker's Windows engine as a service. Open Windows containers in Quayside to set them up: Windows asks for administrator approval."));
      return timeline(a.jobId, 450, [() => send("Starting Quayside's Windows engine service…")], () => {
        stage = "ready";
        return engineInfo();
      });
    },
  },
};
