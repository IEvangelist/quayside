/**
 * Rest idle engines (docs/specs/w2-resource-saver.md): Resource saver's view, its settings, and
 * resting and waking the engine in use, answered from memory with the events the backend sends.
 *
 * Its scenarios put Docker Engine in Ubuntu-24.04 in use with every container stopped, since an
 * engine only rests with nothing running. Without one, the flag on shows the usual world: WSL
 * Containers in use with the shop app running, so it stays awake.
 *
 * The view arrives a moment after the page asks, as the lists load first: while the engine rests,
 * the window holds its reads until it wakes, and lists show what they had.
 */
import { listen } from "@tauri-apps/api/event";
import { engineNames, type EngineErrorPayload, type EngineKind } from "../../../src/lib/api";
import type { FeaturesView } from "../../../src/lib/features";
import type { RestNote, SaverActive, SaverEngine, SaverPhase, SaverSettings, SaverView, WakeNote } from "../../../src/lib/resourceSaver";
import { flagOn } from "../params";
import { internals, type Handler } from "../plumbing";
import { MIN, NOW } from "../util";
import { allDefs, containerId, onLinux, onMac, runningDefs, scenario, setState } from "../world";
import type { DemoFlag } from "./w0-flags-policy";

export const flags: DemoFlag[] = [
  {
    id: "resource-saver",
    title: "Resource saver",
    summary: "Stops an engine after it sits idle and starts it again when a container, the Docker API or Quayside needs it.",
    effects: [
      { kind: "background", text: "Watches for idle engines in the background" },
      { kind: "changes", text: "Stops idle engines and starts them on demand" },
    ],
    docs: "engines#resource-saver",
  },
];

const id = "w2-resource-saver";
export const scenarios = {
  [`${id}-awake`]: "Docker Engine in Ubuntu-24.04 is in use with nothing running, so it rests in 10 minutes unless something uses it.",
  [`${id}-resting`]: "Resource saver rested Docker Engine 10 minutes ago after it sat idle, freeing 1.4 GB; lists show what it had then.",
  [`${id}-kept`]: "Docker Engine sat idle, but a terminal in Ubuntu-24.04 kept Quayside from stopping the distro.",
  [`${id}-wake-fails`]: "Docker Engine rests, and waking it fails because its distro doesn't start.",
};
const is = (name: string) => scenario === `${id}-${name}`;
const ours = scenario.startsWith(id);

const SECONDS = Math.floor(NOW / 1000);
const FREED = 1_400_000_000;
const DISTRO = "Ubuntu-24.04";
const WAKE_ERROR = `${DISTRO} didn't start: The virtual machine couldn't start because a required feature isn't turned on. (Wsl/Service/CreateInstance/HCS_E_HYPERV_NOT_INSTALLED)`;

// Every container stopped 20 minutes ago: an engine rests only with nothing running.
if (ours) {
  for (const def of allDefs()) setState(containerId(def.name), "exited", SECONDS - 20 * MIN);
}

/** The engine in use, as the demo's handlers pick it. */
const engine: EngineKind = ours ? (onMac ? "apple" : "docker") : onMac ? "apple" : onLinux ? "docker" : "wslc";

const engines: SaverEngine[] = onLinux
  ? [
      { engine: "docker", rests: false, how: "Docker Engine runs as a service on this computer", minutes: 10, ownIdleSeconds: null, budgetMs: null },
      { engine: "podman", rests: false, how: "Podman runs containers directly on this computer, with no machine to stop", minutes: 10, ownIdleSeconds: null, budgetMs: null },
    ]
  : onMac
    ? [
        { engine: "docker", rests: false, how: "Docker Engine runs in Colima, Docker Desktop or OrbStack, which stop it themselves", minutes: 10, ownIdleSeconds: null, budgetMs: null },
        { engine: "podman", rests: true, how: "Stops the Podman machine", minutes: 10, ownIdleSeconds: null, budgetMs: 15_000 },
        { engine: "apple", rests: true, how: "Stops Apple's container services", minutes: 10, ownIdleSeconds: null, budgetMs: 15_000 },
      ]
    : [
        { engine: "wslc", rests: true, how: "Lets go of its session, which WSL Containers stops after 30 seconds idle", minutes: 10, ownIdleSeconds: 30, budgetMs: null },
        { engine: "docker", rests: true, how: `Stops its WSL distro, ${DISTRO}, when nothing else runs in it`, minutes: 10, ownIdleSeconds: null, budgetMs: 5_000 },
        { engine: "podman", rests: true, how: "Stops the Podman machine", minutes: 10, ownIdleSeconds: null, budgetMs: 15_000 },
      ];

/** On from `?flags=`, or turned on in Labs since, as the backend hears from features-changed. */
let on = flagOn("resource-saver");
let following = false;
let settings: SaverSettings = { minutes: {}, awakeForCluster: true, awakeForWatch: true };
// It rested while the flag was on; with it off, nothing rests.
const resting = on && (is("resting") || is("wake-fails"));
let phase: SaverPhase = resting ? "resting" : "awake";
let phaseAt = resting ? NOW - 10 * MIN * 1000 : NOW - 20 * MIN * 1000;
/** When it was last in use: the containers stopping, or the page loading for the awake scenario. */
let usedAt = is("awake") ? NOW : NOW - 20 * MIN * 1000;
let waker: string | null = null;
let error: string | null = null;
let skipped: string | null = is("kept") ? `Quayside left ${DISTRO} running because another program runs in it, such as a terminal. Docker Engine rests once they close.` : null;
let lastRest: RestNote | null = resting ? { engine: "docker", atMs: NOW - 10 * MIN * 1000, freedBytes: FREED, idleMinutes: 10, by: null } : null;
let lastWake: WakeNote | null = is("awake") || is("kept") ? { engine: "docker", atMs: NOW - 45 * MIN * 1000, tookMs: 3_640, by: "docker", budgetMs: 5_000 } : null;
const wakes: WakeNote[] = lastWake ? [lastWake] : [];

const minutesOf = (kind: EngineKind) => settings.minutes[kind] ?? 10;
const plan = () => engines.find((e) => e.engine === engine);

function follow() {
  if (following) return;
  following = true;
  void listen<FeaturesView>("features-changed", ({ payload }) => {
    const flag = payload.features.find((f) => f.id === "resource-saver");
    if (!flag || flag.active === on) return;
    on = flag.active;
    if (!on && phase !== "awake") phase = "awake";
    changed();
  });
}

function active(): SaverActive {
  const running = runningDefs().length;
  const rests = plan()?.rests ?? false;
  return {
    engine,
    generation: 1,
    phase,
    sinceMs: phaseAt,
    restsAtMs: phase === "awake" && rests && running === 0 ? usedAt + minutesOf(engine) * 60_000 : null,
    inUse: phase === "awake" && running > 0 ? (running === 1 ? "1 container is running" : `${running} containers are running`) : null,
    waker,
    skipped,
    error,
  };
}

function view(): SaverView {
  return {
    on,
    settings,
    engines: engines.map((e) => ({ ...e, minutes: minutesOf(e.engine) })),
    active: active(),
    lastRest: lastRest?.engine === engine ? lastRest : null,
    lastWake: lastWake?.engine === engine ? lastWake : null,
    wakes,
  };
}

const emit = (payload: SaverView) => void internals().invoke("plugin:event|emit", { event: "resource-saver://changed", payload });
const changed = () => emit(view());
const fail = (code: EngineErrorPayload["code"], message: string, detail: string | null = null): Promise<never> => Promise.reject({ code, message, detail } satisfies EngineErrorPayload);
const later = (ms: number) => new Promise((resolve) => window.setTimeout(resolve, ms));
const name = () => engineNames[engine];
const refusal = "Resource saver is off. The user can turn it on in Quayside under Settings > Labs.";

function setPhase(next: SaverPhase) {
  phase = next;
  phaseAt = Date.now();
  changed();
}

export const handlers: Record<string, Handler> = {
  // A moment after the page asks, so a resting engine's lists have loaded what they had.
  resource_saver_status: async () => {
    follow();
    await later(ours ? 400 : 0);
    return view();
  },
  resource_saver_set: (a) => {
    if (!on) return fail("unsupported", refusal);
    const next = a.settings as SaverSettings;
    for (const [kind, minutes] of Object.entries(next.minutes)) {
      if (!Number.isInteger(minutes) || (minutes as number) < 1 || (minutes as number) > 1440) return fail("invalidInput", "Choose between 1 and 1440 minutes.");
      if (!engines.some((e) => e.engine === kind)) return fail("invalidInput", `Quayside has no engine named ${kind}.`);
    }
    settings = { minutes: { ...next.minutes }, awakeForCluster: !!next.awakeForCluster, awakeForWatch: !!next.awakeForWatch };
    changed();
    return view();
  },
  resource_saver_touch: () => {
    if (phase === "awake") usedAt = Date.now();
    return null;
  },
  engine_rest: async (a) => {
    if (!on) return fail("unsupported", refusal);
    if (a.engine !== engine) return fail("invalidInput", `${a.engine} isn't the engine in use, so Quayside can't rest it.`);
    if (!plan()?.rests) return fail("unsupported", `${plan()?.how ?? name()}, so it doesn't rest.`);
    if (phase !== "awake") return fail("invalidInput", `${name()} is already resting.`);
    const running = runningDefs().length;
    if (running > 0) return fail("invalidInput", `${name()} didn't rest because ${running === 1 ? "1 container is running" : `${running} containers are running`}.`);
    setPhase("stopping");
    // A real rest takes a few seconds; long enough here that a busy runner's flow still sees "going to rest".
    await later(2_500);
    if (is("kept")) {
      setPhase("awake");
      return fail("invalidInput", skipped ?? "");
    }
    lastRest = { engine, atMs: Date.now(), freedBytes: FREED, idleMinutes: null, by: "you" };
    skipped = null;
    setPhase("resting");
    return view();
  },
  engine_wake: async (a) => {
    if (a.engine !== engine || (phase !== "resting" && phase !== "waking")) return view();
    waker = null;
    error = null;
    setPhase("waking");
    // Long enough that a busy runner's flow still sees "Waking"; the real wake below says 3.6 s.
    await later(2_500);
    if (is("wake-fails")) {
      error = WAKE_ERROR;
      setPhase("resting");
      return fail("notReady", `${name()} isn't ready.`, WAKE_ERROR);
    }
    lastWake = { engine, atMs: Date.now(), tookMs: 3_640, by: null, budgetMs: plan()?.budgetMs ?? null };
    wakes.unshift(lastWake);
    usedAt = Date.now();
    setPhase("awake");
    return view();
  },
};
