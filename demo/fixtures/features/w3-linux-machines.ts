/**
 * Linux machines and snapshots (docs/specs/w3-linux-machines.md): the Machines page's machines, the
 * images New Machine offers, plans, and creating, copying, snapshotting and restoring with timelines
 * like the real ones, answered from memory.
 *
 * On Windows the machines are WSL distros (the ones Settings > WSL distros lists, Quayside's
 * Kubernetes distro and Podman's machine). With `?os=mac` they're Lima instances, an Apple container
 * machine and the Podman machine; with `?os=linux`, Lima instances.
 */
import { listen } from "@tauri-apps/api/event";
import type { EngineErrorPayload, TerminalEvent } from "../../../src/lib/api";
import type { FeaturesView } from "../../../src/lib/features";
import type {
  Abilities,
  Ability,
  CreatePlan,
  CreateRequest,
  Machine,
  MachineImage,
  MachineReport,
  MachinesOverview,
  MachinesSettings,
  MachineSnapshot,
  MachineState,
  Provider,
  ProviderView,
  RestoreMode,
  SnapshotList,
  SnapshotReason,
} from "../../../src/lib/machines";
import { flagOn } from "../params";
import { internals, job, sender, type Handler } from "../plumbing";
import { terminals } from "../terminal";
import { onLinux, onMac, scenario } from "../world";
import type { DemoFlag } from "./w0-flags-policy";

export const flags: DemoFlag[] = [
  {
    id: "linux-machines",
    title: "Linux machines",
    summary: "Lists the Linux machines on this computer, and makes, copies, snapshots and removes WSL distros, Lima instances and Apple's container machines.",
    effects: [
      { kind: "downloads", text: "Downloads a pinned root file system for each new machine" },
      { kind: "changes", text: "Creates, starts, stops and removes Linux machines" },
      { kind: "writes", text: "Keeps snapshots in Quayside's data folder" },
    ],
    docs: "machines",
  },
];

const id = "w3-linux-machines";
export const scenarios = {
  [`${id}-empty`]: "Linux machines is on, and WSL has no distros yet.",
  [`${id}-resting`]: "Resource saver rested Ubuntu-24.04, the distro Docker Engine runs in.",
  [`${id}-error`]: "Listing machines fails because wsl.exe doesn't answer.",
  [`${id}-mismatch`]: "The Ubuntu download's SHA-256 doesn't match the pinned one, so creating a distro stops before importing it.",
  [`${id}-unsupported`]: "Nothing on this computer runs Linux machines: no WSL, Lima or Apple's container machines.",
};
const is = (name: string) => scenario === `${id}-${name}`;

const MIN = 60_000;
const HOUR = 60 * MIN;
const DAY = 24 * HOUR;
const GB = 1_000_000_000;
const SNAPSHOTS_DIR = onMac ? "/Users/dev/Library/Application Support/dev.quayside.app/snapshots" : onLinux ? "/home/dev/.local/share/dev.quayside.app/snapshots" : "C:\\Users\\dev\\AppData\\Roaming\\dev.quayside.app\\snapshots";
const MACHINES_DIR = "C:\\Users\\dev\\AppData\\Roaming\\dev.quayside.app\\machines";

/** On from `?flags=`, or turned on in Labs since, as the backend hears from features-changed. */
let on = flagOn("linux-machines");
let following = false;

function follow() {
  if (following) return;
  following = true;
  void listen<FeaturesView>("features-changed", ({ payload }) => {
    const flag = payload.features.find((f) => f.id === "linux-machines");
    if (flag && flag.active !== on) {
      on = flag.active;
      changed();
    }
  });
}

const yes: Ability = { available: true, reason: null };
const no = (reason: string): Ability => ({ available: false, reason });

// ───────────── The world ─────────────

type DemoMachine = Omit<Machine, "id" | "can" | "snapshots">;

const W = (m: Partial<DemoMachine> & Pick<DemoMachine, "name" | "state">): DemoMachine => ({
  provider: "wsl",
  default: false,
  version: 2,
  os: null,
  arch: onMac ? "aarch64" : "x86_64",
  cpus: null,
  memoryBytes: null,
  diskBytes: null,
  diskLimitBytes: null,
  path: null,
  owner: "you",
  engine: null,
  docker: false,
  user: null,
  createdMs: null,
  image: null,
  note: null,
  ...m,
});

function windowsMachines(): DemoMachine[] {
  if (is("empty")) return [];
  const resting = is("resting");
  return [
    W({
      name: "Ubuntu-24.04",
      state: resting ? "resting" : "running",
      default: true,
      os: "Ubuntu 24.04.1 LTS",
      diskBytes: 8.4 * GB,
      path: "C:\\Users\\dev\\AppData\\Local\\Packages\\CanonicalGroupLimited.Ubuntu24.04LTS_79rhkp1fndgsc\\LocalState",
      docker: !resting,
      engine: resting ? "docker" : null,
      user: "dev",
      createdMs: Date.now() - 140 * DAY,
      note: resting ? "Resource saver stopped it while Docker Engine sat idle. Start wakes it." : null,
    }),
    W({ name: "Debian", state: "stopped", os: "Debian GNU/Linux 12 (bookworm)", diskBytes: 1.3 * GB, path: "C:\\Users\\dev\\AppData\\Local\\Packages\\TheDebianProject.DebianGNULinux_76v4gfsz19hv4\\LocalState", user: "dev", createdMs: Date.now() - 61 * DAY }),
    W({ name: "Alpine", state: "running", os: "Alpine 3.25", diskBytes: 0.21 * GB, path: `${MACHINES_DIR}\\wsl\\Alpine`, user: "root", image: "alpine-3.25", createdMs: Date.now() - 9 * DAY }),
    W({ name: "quayside-k3s", state: "running", os: "Alpine Linux v3.21", diskBytes: 2.6 * GB, path: `${MACHINES_DIR}\\..\\k3s`, owner: "kubernetes", user: "root", note: "Quayside's Kubernetes cluster runs here." }),
    W({ provider: "podman", name: "podman-machine-default", state: "running", default: true, version: null, os: "Fedora CoreOS", cpus: 4, memoryBytes: 2 * 1024 ** 3, diskBytes: 3.1 * GB, diskLimitBytes: 100 * 1024 ** 3, createdMs: Date.now() - 30 * DAY, note: "Runs on wsl." }),
  ];
}

function macMachines(): DemoMachine[] {
  return [
    W({ provider: "lima", name: "default", state: "running", default: true, version: null, os: "Ubuntu 24.04 LTS", cpus: 4, memoryBytes: 4 * 1024 ** 3, diskBytes: 4.8 * GB, diskLimitBytes: 100 * 1024 ** 3, path: "/Users/dev/.lima/default", user: "dev", image: "ubuntu-24.04", createdMs: Date.now() - 40 * DAY }),
    W({ provider: "lima", name: "fedora-dev", state: "stopped", version: null, os: "Fedora 45", cpus: 2, memoryBytes: 4 * 1024 ** 3, diskBytes: 3.2 * GB, diskLimitBytes: 100 * 1024 ** 3, path: "/Users/dev/.lima/fedora-dev", user: "dev", image: "fedora-45", createdMs: Date.now() - 12 * DAY }),
    W({ provider: "apple", name: "dev", state: "running", default: true, version: null, os: "Alpine 3.25", cpus: 4, memoryBytes: 8 * 1024 ** 3, diskBytes: 2.1 * GB, user: "dev", image: "alpine-3.25", createdMs: Date.now() - 3 * DAY }),
    W({ provider: "podman", name: "podman-machine-default", state: "running", default: true, version: null, os: "Fedora CoreOS", cpus: 4, memoryBytes: 2 * 1024 ** 3, diskBytes: 4.2 * GB, diskLimitBytes: 100 * 1024 ** 3, note: "Runs on applehv." }),
  ];
}

function linuxMachines(): DemoMachine[] {
  return [
    W({ provider: "lima", name: "default", state: "running", default: true, version: null, os: "Ubuntu 24.04 LTS", cpus: 4, memoryBytes: 4 * 1024 ** 3, diskBytes: 4.6 * GB, diskLimitBytes: 100 * 1024 ** 3, path: "/home/dev/.lima/default", user: "dev", image: "ubuntu-24.04", createdMs: Date.now() - 22 * DAY }),
    W({ provider: "lima", name: "debian-test", state: "stopped", version: null, os: "Debian 13", cpus: 2, memoryBytes: 2 * 1024 ** 3, diskBytes: 1.9 * GB, diskLimitBytes: 100 * 1024 ** 3, path: "/home/dev/.lima/debian-test", user: "dev", image: "debian-13", createdMs: Date.now() - 4 * DAY }),
  ];
}

let machines: DemoMachine[] = is("unsupported") ? [] : onMac ? macMachines() : onLinux ? linuxMachines() : windowsMachines();
// ?scenario=long: a machine whose name and paths are all long.
if (scenario === "long" && !onMac && !onLinux) {
  machines.push(W({ name: "platform-engineering-ubuntu-24.04-customer-orders-reconciliation", state: "running", os: "Ubuntu 24.04.1 LTS", diskBytes: 12.6 * GB, path: `${MACHINES_DIR}\\wsl\\platform-engineering-ubuntu-24.04-customer-orders-reconciliation`, user: "customer-orders-reconciliation-service", image: "ubuntu-24.04", createdMs: Date.now() - 2 * DAY }));
}

interface DemoSnapshot extends MachineSnapshot {
  /** The machine's disk when it was taken, which restoring brings back. */
  disk: number;
}

const snap = (machine: DemoMachine, agoMs: number, bytes: number, note: string | null, reason: SnapshotReason = "you", tookMs = 38_000): DemoSnapshot => {
  const taken = Date.now() - agoMs;
  const sid = idOf(taken, []);
  return {
    id: sid,
    machine: `${machine.provider}/${machine.name}`,
    provider: machine.provider,
    name: machine.name,
    takenMs: taken,
    file: machine.provider === "wsl" ? `wsl/${machine.name}/${sid}.tar.zst` : null,
    bytes,
    tarBytes: machine.provider === "wsl" ? Math.round(bytes * 2.6) : null,
    tookMs: machine.provider === "wsl" ? tookMs : null,
    note,
    version: machine.version,
    defaultUid: machine.user && machine.user !== "root" ? 1000 : 0,
    os: machine.os,
    docker: machine.docker,
    reason,
    disk: machine.diskBytes ?? GB,
  };
};

function idOf(takenMs: number, taken: string[]): string {
  const d = new Date(takenMs);
  const two = (n: number) => String(n).padStart(2, "0");
  const base = `${d.getUTCFullYear()}${two(d.getUTCMonth() + 1)}${two(d.getUTCDate())}-${two(d.getUTCHours())}${two(d.getUTCMinutes())}${two(d.getUTCSeconds())}`;
  let next = base;
  for (let n = 2; taken.includes(next); n += 1) next = `${base}-${n}`;
  return next;
}

const find = (provider: unknown, name: unknown) => machines.find((m) => m.provider === provider && m.name.toLowerCase() === String(name).toLowerCase());

let snapshots: DemoSnapshot[] = [];
{
  const ubuntu = find("wsl", "Ubuntu-24.04");
  if (ubuntu) {
    snapshots.push(
      snap(ubuntu, 2 * HOUR, 0.92 * GB, "Before upgrading Node to 24", "you", 41_000),
      snap(ubuntu, 3 * DAY, 0.88 * GB, null, "agent", 39_000),
      snap(ubuntu, 12 * DAY, 0.71 * GB, "Fresh, with dotfiles and the Azure CLI", "you", 33_000),
    );
  }
  const alpine = find("wsl", "Alpine");
  if (alpine) snapshots.push(snap(alpine, 6 * DAY, 0.07 * GB, "Clean install"));
  const fedora = find("lima", "fedora-dev");
  if (fedora) snapshots.push(snap(fedora, DAY, 1.1 * GB, null), snap(fedora, 5 * DAY, 0.9 * GB, "before-upgrade"));
}

let keepDefault = 5;
const keep = new Map<string, number>();
const keepOf = (machineId: string) => keep.get(machineId) ?? keepDefault;
const idOfMachine = (m: DemoMachine) => `${m.provider}/${m.name}`;
const of = (m: DemoMachine) => snapshots.filter((s) => s.machine === idOfMachine(m)).sort((a, b) => b.takenMs - a.takenMs);

function prune(m: DemoMachine) {
  const k = keepOf(idOfMachine(m));
  if (k === 0) return;
  const newest = new Set(of(m).slice(0, k).map((s) => s.id));
  snapshots = snapshots.filter((s) => s.machine !== idOfMachine(m) || newest.has(s.id));
}

/** What each machine can do, as each provider's abilities() in the backend decides. */
function abilities(m: DemoMachine): Abilities {
  const running = m.state === "running" || m.state === "starting";
  switch (m.provider) {
    case "wsl": {
      if (m.owner === "kubernetes") {
        const k = no("Quayside's Kubernetes cluster runs in this distro. Start, stop and remove it on the Kubernetes page.");
        return { start: k, stop: k, terminal: yes, files: yes, setDefault: k, duplicate: k, delete: k, snapshot: k, restore: k };
      }
      const engine = m.engine === "docker";
      return {
        start: running || m.state === "waking" ? no("It's running.") : yes,
        stop: m.state === "running" ? yes : no("It isn't running."),
        terminal: yes,
        files: yes,
        setDefault: m.default ? no("It's the default distro.") : yes,
        duplicate: yes,
        delete: engine ? no("Docker Engine runs in this distro. Choose another distro or engine in Settings > Engines first.") : yes,
        snapshot: yes,
        restore: engine ? no("Docker Engine runs in this distro, so Quayside restores its snapshots as new distros. Choose another engine first to restore it in place.") : yes,
      };
    }
    case "podman":
      return {
        start: running ? no("It's running.") : yes,
        stop: running ? yes : no("It isn't running."),
        terminal: running ? yes : no("Start it first."),
        files: no("Open a terminal to reach a Podman machine's files."),
        setDefault: no("Podman picks its default machine with podman system connection default."),
        duplicate: no("Podman can't copy a machine."),
        delete: no("Remove Podman machines with podman machine rm, which also removes their images and containers."),
        snapshot: no("Podman machines have no snapshots."),
        restore: no("Podman machines have no snapshots."),
      };
    case "lima": {
      // The default instance runs on vz, which has no snapshots; the others on QEMU.
      const snaps = m.name === "default" ? no("Lima takes snapshots of QEMU instances only; this one runs on vz.") : yes;
      return {
        start: running ? no("It's running.") : yes,
        stop: running ? yes : no("It isn't running."),
        terminal: running ? yes : no("Start it first."),
        files: no("Lima shares your home folder with the instance; open a terminal to reach the rest of its files."),
        setDefault: no("Lima's default instance is the one named default."),
        duplicate: running ? no("Stop it first: Lima copies a stopped instance.") : yes,
        delete: yes,
        snapshot: snaps,
        restore: snaps,
      };
    }
    case "apple":
      return {
        start: running ? no("It's running.") : yes,
        stop: running ? yes : no("It isn't running."),
        terminal: yes,
        files: no("Your home folder is the machine's home folder too; open a terminal to reach the rest of its files."),
        setDefault: m.default ? no("It's the default machine.") : yes,
        duplicate: no("Apple's container machines can't be copied."),
        delete: yes,
        snapshot: no("Apple's container machines have no snapshots."),
        restore: no("Apple's container machines have no snapshots."),
      };
  }
}

function machine(m: DemoMachine): Machine {
  const list = of(m);
  return {
    ...m,
    id: idOfMachine(m),
    snapshots: { count: list.length, bytes: list.reduce((n, s) => n + s.bytes, 0), lastMs: list[0]?.takenMs ?? null },
    can: abilities(m),
  };
}

function providers(): ProviderView[] {
  const view = (provider: Provider, label: string, reason: string | null, create: Ability, snaps: Ability): ProviderView => ({ provider, label, available: !reason, reason, version: null, create: reason ? no(reason) : create, snapshots: reason ? no(reason) : snaps });
  const missing = is("unsupported");
  const podmanNo = "Quayside starts and stops Podman machines. Make, change and remove them with podman machine.";
  return [
    view("wsl", "WSL distros", onMac || onLinux ? "WSL runs only on Windows." : missing ? "WSL isn't installed. Run wsl --install in PowerShell, then come back." : null, yes, yes),
    view("podman", "Podman machines", onLinux ? "Podman runs containers directly on Linux, with no machine." : missing ? "Podman isn't installed." : null, no(podmanNo), no("Podman machines have no snapshots.")),
    view("lima", "Lima instances", onMac || onLinux ? null : "Lima runs on macOS and Linux.", yes, yes),
    view("apple", "Apple's container machines", onMac ? null : "Apple's container machines run on a Mac with Apple silicon.", yes, no("Apple's container machines have no snapshots.")),
  ];
}

const listed = () => machines.filter((m) => providers().find((p) => p.provider === m.provider)?.available);

function overview(): MachinesOverview {
  return {
    providers: providers(),
    machines: listed()
      .map(machine)
      .sort((a, b) => a.provider.localeCompare(b.provider) || Number(b.default) - Number(a.default) || a.name.localeCompare(b.name)),
    snapshotsDir: SNAPSHOTS_DIR,
    snapshotsBytes: snapshots.filter((s) => s.provider === "wsl").reduce((n, s) => n + s.bytes, 0),
    suggestedUser: "dev",
    tookMs: 180,
  };
}

const changed = () => void internals().invoke("plugin:event|emit", { event: "machines://changed", payload: null });
const fail = (code: EngineErrorPayload["code"], message: string): Promise<never> => Promise.reject({ code, message, detail: null } satisfies EngineErrorPayload);
const refusal = "Linux machines is off. The user can turn it on in Quayside under Settings > Labs.";
const later = (ms: number) => new Promise((resolve) => window.setTimeout(resolve, ms));

function nameProblem(name: string): string | null {
  const n = name.trim();
  if (!n) return "Give the machine a name.";
  if (n.length > 63 || !/^[A-Za-z0-9][A-Za-z0-9._-]*$/.test(n) || n.endsWith(".")) return "Use letters, digits, dots, dashes and underscores, starting with a letter or digit, up to 63 characters.";
  return null;
}

// ───────────── The catalog ─────────────

interface Distro {
  id: string;
  family: string;
  title: string;
  summary: string;
  name: string;
  host: string;
  bytes: number;
  sha256: string;
  lima: string;
  apple: string | null;
}

const CATALOG: Distro[] = [
  { id: "ubuntu-24.04", family: "ubuntu", title: "Ubuntu 24.04 LTS", summary: "Canonical's long-term release, with apt and systemd.", name: "ubuntu", host: "releases.ubuntu.com", bytes: 388_975_696, sha256: "bb415d824822c4b878125729af451a5d18fb13d1cf5cbed9a7393ad64ac6039e", lima: "ubuntu-24.04", apple: null },
  { id: "debian-13", family: "debian", title: "Debian 13", summary: "Debian's stable release: small, with apt.", name: "debian", host: "salsa.debian.org", bytes: 89_228_801, sha256: "5ec7dc68216e75d1d4d4761474e99d8461a98d316537110314b137122a879e0f", lima: "debian-13", apple: null },
  { id: "fedora-45", family: "fedora", title: "Fedora 45", summary: "Fedora's current release, with dnf and systemd.", name: "fedora", host: "download.fedoraproject.org", bytes: 170_807_901, sha256: "d20e476140d4cb121b85b1ad2b8fd6bf9fc2750140a7212ad4051ae3c6bd1e23", lima: "fedora-45", apple: null },
  { id: "alpine-3.25", family: "alpine", title: "Alpine 3.25", summary: "A few megabytes, with apk and BusyBox. No systemd.", name: "alpine", host: "dl-cdn.alpinelinux.org", bytes: 3_722_961, sha256: "b1382140c8e6c1b83d2aa7a1e2f1ea96d049110e9e75f79ea64af63ec0fa5a53", lima: "alpine-3.25", apple: "docker.io/library/alpine:3.25.1" },
];
/** Downloaded already: Alpine made the Alpine distro. */
const cached = new Set<string>(machines.some((m) => m.image === "alpine-3.25" && m.provider === "wsl") ? ["alpine-3.25"] : []);

function images(provider: Provider): MachineImage[] {
  return CATALOG.map((d) => {
    const base = { id: d.id, family: d.family, title: d.title, summary: d.summary, name: d.name, source: "", downloadBytes: null, sha256: null, cached: false, available: true, reason: null };
    switch (provider) {
      case "wsl":
        return { ...base, source: d.host, downloadBytes: d.bytes, sha256: d.sha256, cached: cached.has(d.id) };
      case "lima":
        return { ...base, source: `template://${d.lima}` };
      case "apple":
        return d.apple
          ? { ...base, source: d.apple }
          : { ...base, available: false, reason: `Apple's machines boot the image's own init system, which the ${d.title} image doesn't have. Build one with an init system, as Apple's guide shows.` };
      default:
        return { ...base, available: false, reason: "Quayside starts and stops Podman machines. Make, change and remove them with podman machine." };
    }
  });
}

const sizeText = (bytes: number) => (bytes >= GB ? `${(bytes / GB).toFixed(1)} GB` : `${Math.max(1, Math.round(bytes / 1_000_000))} MB`);

function plan(request: CreateRequest): CreatePlan | Promise<never> {
  const d = CATALOG.find((c) => c.id === request.image);
  if (!d) return fail("invalidInput", "That image isn't in Quayside's catalog.");
  const problem = nameProblem(request.name);
  if (problem) return fail("invalidInput", problem);
  const name = request.name.trim();
  if (machines.some((m) => m.provider === request.provider && m.name.toLowerCase() === name.toLowerCase())) return fail("invalidInput", `There's already a machine called ${name}.`);
  const user = request.user?.trim() || null;
  if (user === "root") return fail("invalidInput", "Every distro has root already. Pick another name, or leave it empty to start as root.");
  if (request.provider === "wsl") {
    const location = request.location?.trim() || `${MACHINES_DIR}\\wsl\\${name}`;
    if (request.location && !/^[A-Za-z]:\\/.test(location)) return fail("invalidInput", "Choose a folder on a local drive, such as D:\\WSL\\dev.");
    const file = `${MACHINES_DIR}\\downloads\\${d.id}.wsl`;
    return {
      provider: "wsl",
      name,
      image: d.id,
      title: d.title,
      location,
      user,
      downloadBytes: cached.has(d.id) ? null : d.bytes,
      source: `https://${d.host}/`,
      sha256: d.sha256,
      steps: [
        { id: "download", title: `Download ${d.title}`, detail: cached.has(d.id) ? `Downloaded before, to ${file}` : `About ${sizeText(d.bytes)} from ${d.host}` },
        { id: "verify", title: "Check its SHA-256", detail: `It has to be ${d.sha256}` },
        { id: "import", title: `Import it as ${name}`, detail: `wsl --import ${name} "${location}" - --version 2, fed ${file} as Quayside checks its SHA-256 again` },
        ...(user
          ? [
              { id: "user", title: `Make the user ${user}`, detail: "With sudo that doesn't ask for a password. Give it one later with passwd." },
              { id: "default", title: `Start as ${user}`, detail: `wsl --manage ${name} --set-default-user ${user}` },
            ]
          : []),
      ],
    };
  }
  if (request.provider === "lima") {
    return {
      provider: "lima",
      name,
      image: d.id,
      title: d.title,
      location: null,
      user: null,
      downloadBytes: null,
      source: `template://${d.lima}`,
      sha256: null,
      steps: [
        { id: "create", title: `Create ${name} from Lima's ${d.lima} template`, detail: `limactl create --name=${name} --tty=false template://${d.lima}` },
        { id: "start", title: `Start ${name}`, detail: `limactl start ${name}. The first start downloads the image the template pins and checks its digest.` },
      ],
    };
  }
  if (!d.apple) return fail("unsupported", `Apple's machines boot the image's own init system, which the ${d.title} image doesn't have.`);
  return {
    provider: "apple",
    name,
    image: d.id,
    title: d.title,
    location: null,
    user: null,
    downloadBytes: null,
    source: d.apple,
    sha256: null,
    steps: [{ id: "create", title: `Create ${name}`, detail: `container machine create ${d.apple} --name ${name}` }],
  };
}

// ───────────── Runs ─────────────

export interface Play {
  id: string;
  title: string;
  ms: number;
  summary: string;
  /** Bytes it moves, and the total the bar fills toward. */
  bytes?: number;
  total?: number | null;
  /** Fails here with this message. */
  fails?: string;
}

/**
 * Plays a run's steps in order, each for its time, sending the report as the backend does: on each
 * change and every 100 ms while bytes move. Cancel sends the Cancelled verdict before rejecting.
 */
export function play(jobId: string | undefined, channel: unknown, action: MachineReport["action"], provider: Provider, name: string, steps: Play[], done: () => string): Promise<MachineReport> {
  const send = sender<MachineReport>(channel);
  const report: MachineReport = { action, provider, machine: name, startedMs: Date.now(), steps: steps.map((s) => ({ id: s.id, title: s.title, status: "pending", summary: "", elapsedMs: null })), transfer: null, verdict: null };
  const emit = () => send(structuredClone(report));
  return job<MachineReport>(jobId, (resolve, reject) => {
    let over = false;
    let at = 0;
    let started = 0;
    let timer = 0;
    emit();
    const tick = () => {
      const s = steps[at];
      const r = report.steps[at];
      if (!s || !r) {
        over = true;
        report.verdict = { status: "pass", summary: done() };
        emit();
        resolve(structuredClone(report));
        return;
      }
      if (r.status === "pending") {
        r.status = "running";
        started = Date.now();
        emit();
      }
      const elapsed = Date.now() - started;
      if (s.bytes) {
        report.transfer = { bytes: Math.round(s.bytes * Math.min(1, elapsed / s.ms)), total: s.total === undefined ? s.bytes : s.total };
        emit();
      }
      if (elapsed >= s.ms) {
        report.transfer = null;
        r.elapsedMs = elapsed;
        if (s.fails) {
          over = true;
          r.status = "fail";
          r.summary = s.fails;
          for (const rest of report.steps.slice(at + 1)) rest.status = "skip";
          report.verdict = { status: "fail", summary: s.fails };
          emit();
          reject({ code: "command", message: s.fails, detail: null });
          return;
        }
        r.status = "pass";
        r.summary = s.summary;
        at += 1;
        emit();
      }
      timer = window.setTimeout(tick, 100);
    };
    timer = window.setTimeout(tick, 100);
    return () => {
      window.clearTimeout(timer);
      if (over) return;
      for (const r of report.steps) {
        if (r.status === "running") {
          r.status = "skip";
          r.summary = "Cancelled";
        } else if (r.status === "pending") r.status = "skip";
      }
      report.transfer = null;
      report.verdict = { status: "skip", summary: "Cancelled. Quayside undid what it had started." };
      emit();
    };
  });
}

function create(a: Record<string, unknown>): Promise<MachineReport> {
  const request = a.request as CreateRequest;
  const made = plan(request);
  if (made instanceof Promise) return made;
  const d = CATALOG.find((c) => c.id === made.image)!;
  const steps: Play[] =
    made.provider === "wsl"
      ? [
          cached.has(d.id) ? { id: "download", title: made.steps[0].title, ms: 300, summary: "Downloaded before" } : { id: "download", title: made.steps[0].title, ms: 3200, bytes: d.bytes, summary: `${sizeText(d.bytes)} in 3.2 s` },
          is("mismatch") && d.id === "ubuntu-24.04"
            ? { id: "verify", title: "Check its SHA-256", ms: 900, summary: "", fails: `The download's SHA-256 is 4f2a9c1d07e3b6a85d0e21c4b7f9a3e6d18c52b0a9e7f4d3c6b1a08e5f2d7c94, not the pinned ${d.sha256}, so Quayside deleted it and stopped.` }
            : { id: "verify", title: "Check its SHA-256", ms: 900, summary: `Matches the pinned ${d.sha256.slice(0, 16)}…` },
          { id: "import", title: made.steps[2].title, ms: 2600, summary: `Imported: ${sizeText(Math.round(d.bytes * 3.1))} on the drive` },
          ...(made.user
            ? [
                { id: "user", title: `Make the user ${made.user}`, ms: 1400, summary: `${made.user} has uid 1000` },
                { id: "default", title: `Start as ${made.user}`, ms: 400, summary: `${made.name} starts as ${made.user}` },
              ]
            : []),
        ]
      : made.provider === "lima"
        ? [
            { id: "create", title: made.steps[0].title, ms: 1500, summary: `Created ${made.name}` },
            { id: "start", title: made.steps[1].title, ms: 3500, summary: "SSH is ready" },
          ]
        : [{ id: "create", title: made.steps[0].title, ms: 2500, summary: `Created ${made.name}` }];
  return play(a.jobId as string | undefined, a.onReport, "create", made.provider, made.name, steps, () => {
    if (made.provider === "wsl") cached.add(d.id);
    machines.push(
      W({
        provider: made.provider,
        name: made.name,
        state: made.provider === "wsl" ? "stopped" : "running",
        version: made.provider === "wsl" ? 2 : null,
        os: d.title,
        diskBytes: Math.round(d.bytes * 3.1),
        path: made.provider === "wsl" ? made.location : made.provider === "lima" ? `/Users/dev/.lima/${made.name}` : null,
        user: made.user ?? "root",
        image: d.id,
        createdMs: Date.now(),
        cpus: made.provider === "wsl" ? null : 4,
        memoryBytes: made.provider === "wsl" ? null : 4 * 1024 ** 3,
      }),
    );
    changed();
    return made.user ? `${made.name} is ready: ${d.title}, starting as ${made.user}.` : `${made.name} is ready: ${d.title}, starting as root.`;
  });
}

function takeSnapshot(m: DemoMachine, note: string | null, stop: boolean, jobId: string | undefined, channel: unknown): Promise<MachineReport> {
  const disk = m.diskBytes ?? GB;
  const stops = stop && m.state === "running";
  const lima = m.provider === "lima";
  const steps: Play[] = lima
    ? [{ id: "snapshot", title: `Take a snapshot of ${m.name}`, ms: 2200, summary: "Saved inside the instance" }]
    : [
        ...(stops ? [{ id: "stop", title: `Stop ${m.name}`, ms: 700, summary: "Stopped, so its files hold still while they're copied" }] : []),
        { id: "export", title: `Copy ${m.name} into a snapshot`, ms: 4200, bytes: Math.round(disk * 0.62), total: disk, summary: `${sizeText(disk * 0.11)} from ${sizeText(disk * 0.62)} of files in 4.2 s` },
        ...(stops ? [{ id: "start", title: `Start ${m.name} again`, ms: 900, summary: "Running" }] : []),
      ];
  return play(jobId, channel, "snapshot", m.provider, m.name, steps, () => {
    const s = snap(m, 0, lima ? 0.9 * GB : Math.round(disk * 0.11), note, "you", 4_200);
    s.id = idOf(s.takenMs, of(m).map((x) => x.id));
    if (s.file) s.file = `wsl/${m.name}/${s.id}.tar.zst`;
    snapshots.push(s);
    const before = of(m).length;
    prune(m);
    const dropped = before - of(m).length;
    changed();
    const kept = `Took a snapshot of ${m.name}: ${sizeText(s.bytes)}.`;
    return dropped > 0 ? `${kept} Quayside removed the oldest, keeping the newest ${keepOf(idOfMachine(m))}.` : kept;
  });
}

function restore(m: DemoMachine, s: DemoSnapshot, mode: RestoreMode, jobId: string | undefined, channel: unknown): Promise<MachineReport> {
  if (m.provider === "lima") {
    return play(jobId, channel, "restore", "lima", m.name, [{ id: "apply", title: `Put back the snapshot ${s.id}`, ms: 2000, summary: "Applied" }], () => {
      changed();
      return `${m.name} is back as it was in the snapshot.`;
    });
  }
  if (mode.mode === "new") {
    const problem = nameProblem(mode.name);
    if (problem) return fail("invalidInput", problem);
    if (find("wsl", mode.name)) return fail("invalidInput", `There's already a distro called ${mode.name.trim()}.`);
    const name = mode.name.trim();
    const steps: Play[] = [
      { id: "import", title: `Make ${name} from the snapshot`, ms: 3600, bytes: s.tarBytes ?? s.bytes, total: s.tarBytes, summary: `${sizeText(s.tarBytes ?? s.bytes)} in 3.6 s` },
      ...(s.defaultUid ? [{ id: "user", title: "Start it as the snapshot's user", ms: 300, summary: `uid ${s.defaultUid}` }] : []),
    ];
    return play(jobId, channel, "restore", "wsl", name, steps, () => {
      machines.push(W({ name, state: "stopped", os: s.os, diskBytes: s.disk, path: `${MACHINES_DIR}\\wsl\\${name}`, user: m.user, image: m.image, createdMs: Date.now() }));
      changed();
      return `${name} is ${m.name} as it was in the snapshot.`;
    });
  }
  const steps: Play[] = [
    { id: "check", title: "Check the snapshot", ms: 500, summary: "Unchanged since it was taken" },
    ...(mode.keepCurrent ? [{ id: "keep", title: `Keep a snapshot of ${m.name} as it is`, ms: 3800, bytes: Math.round((m.diskBytes ?? GB) * 0.62), total: m.diskBytes, summary: `Kept: ${sizeText((m.diskBytes ?? GB) * 0.11)}` }] : []),
    { id: "stop", title: `Stop ${m.name}`, ms: 600, summary: "Stopped" },
    { id: "remove", title: `Remove ${m.name}'s disk`, ms: 900, summary: "Removed" },
    { id: "import", title: "Put back the snapshot", ms: 3200, bytes: s.tarBytes ?? s.bytes, total: s.tarBytes, summary: `${sizeText(s.tarBytes ?? s.bytes)} in 3.2 s` },
    ...(s.defaultUid ? [{ id: "user", title: "Start it as the snapshot's user", ms: 300, summary: `uid ${s.defaultUid}` }] : []),
    ...(m.default ? [{ id: "default", title: "Make it the default again", ms: 300, summary: "Default again" }] : []),
  ];
  return play(jobId, channel, "restore", "wsl", m.name, steps, () => {
    if (mode.keepCurrent) {
      const kept = snap(m, 0, Math.round((m.diskBytes ?? GB) * 0.11), `Before restoring ${s.id}`, "beforeRestore", 38_000);
      kept.id = idOf(kept.takenMs, of(m).map((x) => x.id));
      kept.file = `wsl/${m.name}/${kept.id}.tar.zst`;
      snapshots.push(kept);
      prune(m);
    }
    m.state = "stopped";
    m.diskBytes = s.disk;
    const turnedOn = m.docker && !s.docker;
    if (turnedOn) m.docker = false;
    changed();
    return `${m.name} is back as it was in the snapshot.${turnedOn ? " Docker inside it was turned on after this snapshot; turn it on again in Settings > WSL distros." : ""}`;
  });
}

function duplicate(m: DemoMachine, to: string, stop: boolean, jobId: string | undefined, channel: unknown): Promise<MachineReport> {
  const problem = nameProblem(to);
  if (problem) return fail("invalidInput", problem);
  const name = to.trim();
  if (find(m.provider, name)) return fail("invalidInput", `There's already a machine called ${name}.`);
  const disk = m.diskBytes ?? GB;
  const stops = stop && m.state === "running" && m.provider === "wsl";
  const steps: Play[] =
    m.provider === "lima"
      ? [{ id: "copy", title: `Clone ${m.name} into ${name}`, ms: 2600, summary: "Cloned" }]
      : [
          ...(stops ? [{ id: "stop", title: `Stop ${m.name}`, ms: 700, summary: "Stopped" }] : []),
          { id: "copy", title: `Copy ${m.name} into ${name}`, ms: 4400, bytes: Math.round(disk * 0.62), total: disk, summary: `Copied ${sizeText(disk * 0.62)} in 4.4 s` },
          ...(m.user && m.user !== "root" ? [{ id: "user", title: `Start ${name} as ${m.name}'s user`, ms: 300, summary: "uid 1000" }] : []),
          ...(stops ? [{ id: "start", title: `Start ${m.name} again`, ms: 900, summary: "Running" }] : []),
        ];
  return play(jobId, channel, "duplicate", m.provider, name, steps, () => {
    machines.push({ ...m, name, default: false, state: "stopped", docker: false, engine: null, createdMs: Date.now(), path: m.provider === "wsl" ? `${MACHINES_DIR}\\wsl\\${name}` : m.path?.replace(m.name, name) ?? null, note: null });
    changed();
    return `${name} is a copy of ${m.name}.`;
  });
}

function snapshotList(m: DemoMachine): SnapshotList {
  const can = machine(m).can;
  const list: MachineSnapshot[] = of(m);
  return {
    machine: idOfMachine(m),
    provider: m.provider,
    name: m.name,
    snapshots: list,
    keep: keepOf(idOfMachine(m)),
    keepDefault: !keep.has(idOfMachine(m)),
    bytes: list.reduce((n, s) => n + s.bytes, 0),
    folder: m.provider === "wsl" ? `${SNAPSHOTS_DIR}\\wsl\\${m.name}` : null,
    running: m.state === "running",
    canTake: can.snapshot,
    canRestore: can.restore,
    canRestoreNew: m.provider === "wsl" ? can.restore.available || m.engine === "docker" ? yes : can.restore : no(`${m.provider === "lima" ? "Lima instances" : "These machines"} restore in place only.`),
  };
}

function settings(): MachinesSettings {
  const wsl = snapshots.filter((s) => s.provider === "wsl");
  return { keep: keepDefault, snapshotsDir: SNAPSHOTS_DIR, snapshotsBytes: wsl.reduce((n, s) => n + s.bytes, 0), snapshots: wsl.length };
}

// ───────────── A shell ─────────────

function openShell(m: DemoMachine, send: (event: TerminalEvent) => void) {
  const user = m.user ?? "root";
  const host = m.provider === "wsl" ? m.name : `lima-${m.name}`;
  let line = "";
  const out = (data: string) => send({ kind: "data", data });
  const prompt = () => out(`\x1b[1;32m${user}@${host}\x1b[0m:\x1b[1;34m~\x1b[0m${user === "root" ? "#" : "$"} `);
  const answers: Record<string, string> = {
    whoami: user,
    hostname: host,
    pwd: user === "root" ? "/root" : `/home/${user}`,
    "uname -a": `Linux ${host} 6.6.87.2-microsoft-standard-WSL2 #1 SMP PREEMPT_DYNAMIC x86_64 GNU/Linux`,
    "cat /etc/os-release": `PRETTY_NAME="${m.os ?? "Linux"}"\r\nNAME="${(m.os ?? "Linux").split(" ")[0]}"`,
    ls: "projects  dotfiles  notes.md",
    "df -h /": `Filesystem      Size  Used Avail Use% Mounted on\r\n/dev/sdc       1007G  ${sizeText(m.diskBytes ?? GB).replace(" ", "")}  950G   1% /`,
  };
  const timer = window.setTimeout(() => {
    out(`Welcome to ${m.os ?? "Linux"}\r\n\r\n`);
    prompt();
  }, 120);
  return {
    write(data: string) {
      for (const ch of data) {
        if (ch === "\r") {
          const command = line.trim();
          line = "";
          out("\r\n");
          if (command === "exit") {
            send({ kind: "exit", code: 0 });
            return;
          }
          if (command) out(`${answers[command] ?? (command.startsWith("echo ") ? command.slice(5) : `${command.split(" ")[0]}: command not found`)}\r\n`);
          prompt();
        } else if (ch === "\x7f") {
          if (line) {
            line = line.slice(0, -1);
            out("\b \b");
          }
        } else if (ch >= " ") {
          line += ch;
          out(ch);
        }
      }
    },
    close: () => window.clearTimeout(timer),
  };
}

// ───────────── Handlers ─────────────

const guard = async <T>(work: () => T | Promise<T>): Promise<T> => {
  follow();
  // Turned on in Labs before this file heard of it: ask Labs, as the backend reads the flag.
  if (!on) on = ((await internals().invoke("features_list")) as FeaturesView | undefined)?.features.find((f) => f.id === "linux-machines")?.active ?? false;
  if (!on) return fail("unsupported", refusal);
  return work();
};

const machineOr = (a: Record<string, unknown>) => {
  const m = find(a.provider, a.name);
  return m && listed().includes(m) ? m : null;
};

const gone = (a: Record<string, unknown>) => fail("invalidInput", `There's no machine called ${String(a.name)}.`);

export const handlers: Record<string, Handler> = {
  machines_list: () =>
    guard(async () => {
      await later(120);
      if (is("error")) return fail("timeout", "wsl.exe didn't answer within 10 seconds. Restart WSL with wsl --shutdown, then try again.");
      return overview();
    }),
  machine_images: (a) => guard(() => images(a.provider as Provider)),
  machine_create_plan: (a) => guard(() => plan(a.request as CreateRequest)),
  machine_create: (a) => guard(() => create(a)),
  machine_action: (a) =>
    guard(async () => {
      const m = machineOr(a);
      if (!m) return gone(a);
      const can = machine(m).can;
      const action = a.action as "start" | "stop" | "setDefault";
      const allowed = action === "start" ? can.start : action === "stop" ? can.stop : can.setDefault;
      if (!allowed.available) return fail("invalidInput", allowed.reason ?? "Not now.");
      if (action === "setDefault") {
        for (const x of machines) if (x.provider === m.provider) x.default = x === m;
      } else {
        const next: MachineState = action === "start" ? "running" : "stopped";
        m.state = action === "start" ? (m.state === "resting" ? "waking" : "starting") : "stopping";
        changed();
        await later(action === "start" ? 1100 : 700);
        m.state = next;
        if (next === "running" && m.note?.startsWith("Resource saver")) m.note = null;
      }
      changed();
      return machine(m);
    }),
  machine_terminal_open: (a) =>
    guard(() => {
      const m = machineOr(a);
      if (!m) return gone(a);
      if (!machine(m).can.terminal.available) return fail("invalidInput", machine(m).can.terminal.reason ?? "");
      if (m.provider === "wsl" && m.state === "stopped") {
        m.state = "running";
        changed();
      }
      terminals.get(a.sessionId)?.close();
      terminals.set(a.sessionId, openShell(m, sender<TerminalEvent>(a.onEvent)));
      return null;
    }),
  machine_files: (a) =>
    guard(() => {
      const m = machineOr(a);
      if (!m) return gone(a);
      if (!machine(m).can.files.available) return fail("unsupported", machine(m).can.files.reason ?? "");
      return `\\\\wsl.localhost\\${m.name}\\`;
    }),
  machine_duplicate: (a) =>
    guard(() => {
      const m = machineOr(a);
      if (!m) return gone(a);
      if (!machine(m).can.duplicate.available) return fail("invalidInput", machine(m).can.duplicate.reason ?? "");
      return duplicate(m, String(a.to), !!a.stop, a.jobId as string | undefined, a.onReport);
    }),
  machine_delete: (a) =>
    guard(async () => {
      const m = machineOr(a);
      if (!m) return gone(a);
      if (!machine(m).can.delete.available) return fail("invalidInput", machine(m).can.delete.reason ?? "");
      await later(600);
      machines = machines.filter((x) => x !== m);
      if (a.snapshots) snapshots = snapshots.filter((s) => s.machine !== idOfMachine(m));
      changed();
      return overview();
    }),
  machine_snapshots: (a) =>
    guard(() => {
      const m = machineOr(a);
      return m ? snapshotList(m) : gone(a);
    }),
  machine_snapshot_take: (a) =>
    guard(() => {
      const m = machineOr(a);
      if (!m) return gone(a);
      if (!machine(m).can.snapshot.available) return fail("invalidInput", machine(m).can.snapshot.reason ?? "");
      const note = typeof a.note === "string" && a.note.trim() ? a.note.trim() : null;
      if (note && note.length > 200) return fail("invalidInput", "Keep the note under 200 characters.");
      return takeSnapshot(m, note, !!a.stop, a.jobId as string | undefined, a.onReport);
    }),
  machine_snapshot_restore: (a) =>
    guard(() => {
      const m = machineOr(a);
      if (!m) return gone(a);
      const s = of(m).find((x) => x.id === a.snapshot);
      if (!s) return fail("invalidInput", `${m.name} has no snapshot ${String(a.snapshot)}.`);
      const mode = a.mode as RestoreMode;
      if (mode.mode === "inPlace" && !machine(m).can.restore.available) return fail("invalidInput", machine(m).can.restore.reason ?? "");
      return restore(m, s, mode, a.jobId as string | undefined, a.onReport);
    }),
  machine_snapshot_remove: (a) =>
    guard(() => {
      const m = machineOr(a);
      if (!m) return gone(a);
      if (!of(m).some((s) => s.id === a.snapshot)) return fail("invalidInput", `${m.name} has no snapshot ${String(a.snapshot)}.`);
      snapshots = snapshots.filter((s) => !(s.machine === idOfMachine(m) && s.id === a.snapshot));
      changed();
      return snapshotList(m);
    }),
  machine_snapshot_keep: (a) =>
    guard(() => {
      const m = machineOr(a);
      if (!m) return gone(a);
      const k = Number(a.keep);
      if (![1, 3, 5, 10, 0].includes(k)) return fail("invalidInput", "Keep 1, 3, 5 or 10 snapshots, or all of them.");
      keep.set(idOfMachine(m), k);
      prune(m);
      changed();
      return snapshotList(m);
    }),
  machines_settings: () => settings(),
  machines_settings_set: (a) =>
    guard(() => {
      const k = Number(a.keep);
      if (![1, 3, 5, 10, 0].includes(k)) return fail("invalidInput", "Keep 1, 3, 5 or 10 snapshots of each machine, or all of them.");
      keepDefault = k;
      for (const m of machines) if (!keep.has(idOfMachine(m))) prune(m);
      changed();
      return settings();
    }),
};
