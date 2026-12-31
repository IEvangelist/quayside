// @vitest-environment jsdom
/**
 * The polling budget in docs/performance.md, held for every page: left open with nothing happening, a
 * page may cost at most 16 engine calls a minute while the window shows and 2 while it's hidden, and
 * none at all with live updates paused (Pause Live Updates). The
 * whole app renders over the demo's fixtures with fake timers, sits on each route for a simulated
 * minute, and counts the IPC calls that reach an engine or a cluster. A page or feature that polls
 * more fails here, naming the route and the commands. It runs in the w1-gpu-nvidia world, so GPU
 * use is held to its own budget: read only on a GPU container's Stats tab, once every 2 seconds.
 * Local models' scans of 127.0.0.1 have one too: only the Models page and AI setup ask. So does the
 * Linux machines list, which runs wsl.exe rather than reaching an engine.
 * USB devices are held to theirs: read only on the Devices page, once every 30 seconds.
 * No page reads Quayside's cluster's status while it sits idle, and opening the palette reads none;
 * the kubectl a Kubernetes app's reads start is held to each page's own budget.
 * Switching back to the window (Alt+Tab) may read at most one list, the page's own. And the commands
 * built from the engine's container list are counted as the backend runs them, sharing one list when
 * they ask close together, so a page that asks for it twice a poll shows up here.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render } from "@testing-library/react";
import { MemoryRouter, useNavigate } from "react-router";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import type { IpcCall } from "../../../demo/fixtures/mock";

/**
 * Engine calls a minute a page may make, from docs/performance.md. Live stats are held apart: a page
 * showing CPU or memory takes one sample per STATS_INTERVAL, and how many of those land in a minute
 * depends on how fast the engine answers (about 11 on WSL Containers, 20 on one that answers at once,
 * as the demo does). Every other call counts against `visible`; while hidden, everything counts.
 */
const BUDGET = { visible: 16, hidden: 2 };
/** Live readings, counted against one sample per STATS_INTERVAL. */
const SAMPLING = new Set(["containers_stats"]);
/** GPU use, read for a container's Stats tab only (src/lib/gpus.ts): at most one a GPU_SAMPLE_INTERVAL there, none anywhere else. */
const GPU_SAMPLING = "gpu_sample";
const GPU_ROUTE = "/containers/ollama?tab=stats";
/**
 * Energy estimates, sampled for a container's Stats tab only (src/lib/energy.ts): at most one an
 * ENERGY_SAMPLE_INTERVAL there, none anywhere else. Their status is read once, then kept by events.
 * Neither takes an engine: they read this computer's own counters.
 */
const ENERGY_SAMPLING = "energy_sample";
const ENERGY_STATUS = "energy_status";
const ENERGY_ROUTES = new Set(["/containers/shop-api-1?tab=stats", GPU_ROUTE]);
/** Model servers on 127.0.0.1 (src/lib/models.ts): asked only while the Models page or AI setup shows, once a SCAN_INTERVAL, and never hidden. */
const MODEL_SCAN = "models_scan";
const MODEL_ROUTES = new Set(["/models", "/ai"]);
/**
 * Linux machines (src/lib/machines.ts): the list is read on the Machines pages only, once every
 * MACHINES_INTERVAL while they show and never while hidden. It takes no engine, but it runs wsl.exe
 * or limactl, so it's held to its own budget.
 */
const MACHINES_LIST = "machines_list";
const MACHINE_ROUTES = new Set(["/machines", "/machines/wsl/Ubuntu-24.04"]);
/** How long a page settles before the minute starts: first loads and lazy chunks don't count, as in e2e/perf.mjs. */
const SETTLE_MS = 5_000;
/**
 * USB devices (src/lib/usbDevices.ts): usbipd-win or /sys is read only on the Devices page, once a
 * USB_REFRESH while it shows, and never while hidden. It isn't an engine call: it starts no engine.
 */
const USB_READ = "usb_devices";
const USB_ROUTE = "/devices";
/**
 * The Engines page (src/lib/engineOverview.ts): one glance at each running engine every
 * GLANCE_INTERVAL while it shows, none while it's hidden, and none from any other page. In this
 * world two engines run, WSL Containers and Docker Engine. Glances are counted apart from the 16,
 * as stats samples are, since the page reads every engine rather than the one in use.
 */
const GLANCE = "overview_glance";
const GLANCE_ROUTE = "/engines";
const RUNNING_ENGINES = 2;
/**
 * The call log (src/lib/diagnostics.ts) reads Quayside's own records, not an engine, so it has a
 * budget of its own. One reader serves the whole window: the status bar's recent log asks for it
 * once a RECENT_LOG_INTERVAL, Diagnostics once a CALL_LOG_INTERVAL, and the AI page's agent list
 * every 5 seconds while an agent is connected. Nothing reads it while the window is hidden or live
 * updates are paused.
 */
const CALL_LOG = "diagnostics_calls";
const CALL_LOG_ROUTES = new Set(["/diagnostics", "/diagnostics?tab=network"]);
const AGENT_ROUTES = new Set(["/ai"]);
const AGENT_POLL_MS = 5_000;

/** Engine calls one window focus may start: the page's main list, when it's old enough to read again. */
const FOCUS_BUDGET = 1;
/**
 * Commands the backend answers from the engine's container list. `Backend::containers` shares one
 * list per engine (src-tauri/src/engine/shared.rs): a caller who asks while a list runs, or within
 * REUSE_MS of one arriving, gets that list. The demo answers at once, so a list arrives as it's asked.
 */
const LIST_USERS = new Set(["containers_list", "apps_list", "devcontainers_list", "sandboxes_list", GLANCE]);
const REUSE_MS = 2_000;
/** Container lists a minute on pages that build from the list besides the window's own poll, as docs/specs/retro-0.12.md sets them. */
const LIST_BUDGET: Record<string, number> = { "/apps": 4, "/sandboxes": 4 };

/** Commands that take an engine but only read Quayside's own records. `endpoints_list` builds the Ports page from the container list the window already has; `timeline_list` reads the change timeline's files. */
const LOCAL = new Set(["builds_list", "security_reports", "watch_list", "app_notes", "registries_list", "insights_detect", "endpoints_list", "templates_catalog", "templates_launches", "timeline_list", "image_updates"]);

/**
 * Quayside's cluster's status (src/lib/kube.ts): read when something first shows it, then set by
 * what Quayside does to the cluster, so no page reads it while it sits idle. Settings reads it every
 * 2 s only while the cluster starts, and an image's menu as it opens. Opening the palette reads none.
 */
const CLUSTER_STATUS = "kube_cluster_status";
/**
 * kubectl processes a Kubernetes app's commands start: a `kube_apps` read is two (its objects and
 * Warning events), and a `kube_apps_watch` one, kept while the page shows. Each page that reads apps
 * has a budget of its own (docs/performance.md#kubernetes-apps); CPU and memory reads are apart.
 */
const KUBECTL: Record<string, number> = { kube_apps: 2, kube_apps_watch: 1 };
const KUBECTL_BUDGETS: [RegExp, number][] = [
  [/^\/apps\/k8s\//, 8],
  [/^\/apps$/, 6],
];

/**
 * Measurements only the Storage page makes, once as it opens and never on a timer: WSL's breakdown
 * looks inside every running distro (docs/specs/w2-wsl-doctor.md), so it's held to Storage, at its
 * two looks (from outside, then inside).
 */
const STORAGE_ONLY = new Set(["wsl_breakdown"]);
const STORAGE_LOOKS = 2;

/** Whether a call reaches an engine (a CLI process or an API request) or a Kubernetes cluster. */
function engineCall({ cmd, args }: Pick<IpcCall, "cmd" | "args">) {
  if (LOCAL.has(cmd)) return false;
  return typeof args.engine === "string" || cmd.startsWith("kube_") || cmd === "engines_detect";
}

/** Every page, and the tabs that poll something of their own. The terminal needs a canvas, which jsdom lacks. */
const ROUTES = [
  "/containers",
  "/containers/shop-api-1?tab=logs",
  "/containers/shop-api-1?tab=timeline",
  "/containers/shop-api-1?tab=stats",
  GPU_ROUTE,
  "/containers/shop-api-1?tab=inspect",
  "/containers/shop-api-1?tab=portability",
  "/containers/shop-db-1?tab=storage",
  "/apps",
  "/apps/shop?tab=graph",
  "/apps/shop?tab=logs",
  "/apps/shop?tab=timeline",
  "/apps/shop?tab=watch",
  "/apps/shop/kubernetes",
  "/apps/k8s/shop/shop",
  "/apps/k8s/shop/shop?tab=workloads",
  "/apps/devcontainer/98d2827c1e55",
  "/apps/devcontainer/98d2827c1e55?tab=logs",
  "/kubernetes",
  "/kubernetes?kind=nodes",
  "/kubernetes?kind=pods",
  "/kubernetes?kind=helm-releases",
  "/kubernetes?kind=helm-releases&ns=shop&name=redis",
  "/images",
  "/images/shop-api%3Alatest",
  "/images/postgres%3A17-alpine?tab=updates",
  "/builds",
  "/builds/bake?folder=C%3A%5CUsers%5Cdev%5Csrc%5Cshop",
  "/builds/containerize?path=C%3A%5Csrc%5Ccatalog",
  "/builds/dockerfile?path=C%3A%5Csrc%5Cstorefront%5Capi%5CDockerfile",
  "/builds/dockerfile?path=C%3A%5Csrc%5Cstorefront%5Capi%5CDockerfile&tab=optimize",
  "/builds/dockerfile?path=C%3A%5Csrc%5Cstorefront%5Capi%5CDockerfile&tab=security",
  "/builds/dockerfile?path=C%3A%5Csrc%5Cstorefront%5Capi%5CDockerfile&tab=validate",
  "/volumes",
  "/volumes/shop_pgdata",
  "/volumes/shop_pgdata?tab=savepoints",
  "/volumes/shop_pgdata?tab=backups",
  "/networks",
  "/networks/shop_backend",
  "/ports",
  USB_ROUTE,
  "/storage",
  "/engines",
  "/machines",
  "/machines/wsl/Ubuntu-24.04",
  "/sandboxes",
  "/sandboxes/1a2b3c4d",
  "/sandboxes/1a2b3c4d?tab=settings",
  "/sandboxes/1a2b3c4d?tab=snapshots",
  "/templates",
  "/models",
  "/tests",
  "/tests/93eeda7e-d9e6-4e4e-b870-110ba1f97e0c",
  "/tests/93eeda7e-d9e6-4e4e-b870-110ba1f97e0c?tab=logs",
  "/security",
  "/explore",
  "/deploy",
  "/extensions",
  "/extensions/marketplace/docker/disk-usage-extension",
  "/containers/shop-api-1?tab=ext-hello-greeting",
  "/ai",
  "/ai/mcp/5c1d9e02",
  "/ai/mcp/5c1d9e02?tab=activity",
  "/ai/mcp/5c1d9e02?tab=settings",
  "/ai/mcp/7a0c3f58?tab=activity",
  "/diagnostics",
  "/diagnostics?tab=network",
  "/containers/shop-api-1?tab=network&trace=host",
  "/windows-containers",
  "/settings",
  // Settings shows one group at a time; each gets its own budget.
  ...["general", "appearance", "engines", "images", "networking", "developer", "organization", "labs"].map((g) => `/settings?group=${g}`),
];

let visibility: DocumentVisibilityState = "visible";
let navigate: (to: string) => void = () => {};
let setPalette: (open: boolean) => void = () => {};

function Navigator() {
  navigate = useNavigate();
  return null;
}

/** Runs the app for `ms` of simulated time, a second at a time, so each second's renders and effects land before the next. */
async function run(ms: number) {
  for (let left = ms; left > 0; left -= 1000) {
    await act(async () => {
      await vi.advanceTimersByTimeAsync(Math.min(1000, left));
    });
  }
}

function show(state: DocumentVisibilityState) {
  visibility = state;
  document.dispatchEvent(new Event("visibilitychange", { bubbles: true }));
}

/** The window comes back to the front while it stays on screen, as TanStack Query's focus manager hears it. */
function focusWindow() {
  document.dispatchEvent(new Event("visibilitychange", { bubbles: true }));
}

/** Each call with the simulated time it was made at; the mock's own `t` is real time, which the fake clock doesn't move. */
type Stamped = IpcCall & { at?: number };
const calls = (): Stamped[] => window.__quaysideIpc ?? [];
const last = () => calls().at(-1)?.seq ?? 0;

/** Container lists the backend starts for the calls since `seq`: one per engine at a time, reused for REUSE_MS. */
function listsSince(seq: number) {
  const started = new Map<string, number>();
  let lists = 0;
  for (const c of calls()) {
    if (c.seq <= seq || !LIST_USERS.has(c.cmd)) continue;
    const engine = String(c.args.engine ?? c.args.remote ?? "");
    const at = c.at ?? 0;
    const previous = started.get(engine);
    if (previous === undefined || at - previous > REUSE_MS) {
      lists++;
      started.set(engine, at);
    }
  }
  return lists;
}

/** The engine calls made since `seq`, counted by command, with live stats samples and the Engines page's glances apart, and GPU and energy samples, model scans and USB reads (which take no engine) on their own. */
function engineCallsSince(seq: number) {
  const counts = new Map<string, number>();
  for (const c of calls()) if (c.seq > seq && engineCall(c)) counts.set(c.cmd, (counts.get(c.cmd) ?? 0) + 1);
  const all = [...counts.values()].reduce((a, b) => a + b, 0);
  const samples = [...counts].filter(([cmd]) => SAMPLING.has(cmd)).reduce((a, [, n]) => a + n, 0);
  // A remote engine's glance names it by id rather than an engine kind, so every glance is counted here.
  const glances = calls().filter((c) => c.seq > seq && c.cmd === GLANCE).length;
  const gpu = calls().filter((c) => c.seq > seq && c.cmd === GPU_SAMPLING).length;
  const energy = calls().filter((c) => c.seq > seq && c.cmd === ENERGY_SAMPLING).length;
  const energyReads = calls().filter((c) => c.seq > seq && c.cmd === ENERGY_STATUS).length;
  const scans = calls().filter((c) => c.seq > seq && c.cmd === MODEL_SCAN).length;
  const machines = calls().filter((c) => c.seq > seq && c.cmd === MACHINES_LIST).length;
  const usb = calls().filter((c) => c.seq > seq && c.cmd === USB_READ).length;
  const callLog = calls().filter((c) => c.seq > seq && c.cmd === CALL_LOG).length;
  return { all, polls: all - samples - (counts.get(GLANCE) ?? 0), samples, glances, gpu, energy, energyReads, scans, machines, usb, callLog, counts };
}

const breakdown = (counts: Map<string, number>) =>
  [...counts]
    .sort((a, b) => b[1] - a[1])
    .map(([cmd, n]) => `${cmd} ×${n}`)
    .join(", ");

beforeAll(async () => {
  // The Windows app, as the demo shows it, so Windows-only sections (WSL's on Storage and Settings) count too.
  document.documentElement.dataset.platform = "windows";
  class Inert {
    observe() {}
    unobserve() {}
    disconnect() {}
    takeRecords() {
      return [];
    }
  }
  vi.stubGlobal("ResizeObserver", Inert);
  vi.stubGlobal("IntersectionObserver", Inert);
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, onchange: null, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {}, dispatchEvent: () => false }));
  // jsdom has no canvas, scrolling or font loading; pages that use them do nothing with them here.
  HTMLCanvasElement.prototype.getContext = (() => null) as typeof HTMLCanvasElement.prototype.getContext;
  Element.prototype.scrollTo = () => {};
  Element.prototype.scrollIntoView = () => {};
  Object.defineProperty(document, "visibilityState", { configurable: true, get: () => visibility });
  Object.defineProperty(document, "hidden", { configurable: true, get: () => visibility === "hidden" });
  if (!("fonts" in document)) Object.defineProperty(document, "fonts", { configurable: true, value: { ready: Promise.resolve(), addEventListener() {}, removeEventListener() {} } });

  // A world with an NVIDIA GPU and a container using it, so the GPU route has something to sample,
  // and Labs features with tabs, polling or background work of their own on, so their routes count too.
  window.history.replaceState(null, "", "/?scenario=w1-gpu-nvidia&flags=change-timeline,resource-saver,energy,local-models,linux-machines,usb-devices,windows-containers,quayside-extensions,mcp-gateway");
  const { installMocks } = await import("../../../demo/fixtures/mock");
  installMocks({ log: true });
  const log = window.__quaysideIpc!;
  const push = log.push.bind(log);
  log.push = (...items: IpcCall[]) => push(...items.map((c) => Object.assign(c, { at: Date.now() })));
  // Dev containers come with their own scenarios; the dev container page needs some to show.
  (await import("../../../demo/fixtures/features/w2-devcontainers")).seedDevContainers();
  // Every page's chunk, loaded before the clock is faked: a lazy route then renders from the module cache.
  await Promise.all([
    import("../../pages/ContainerDetail"),
    import("../../pages/ImageDetail"),
    import("../../pages/Compare"),
    import("../../pages/Images"),
    import("../../pages/Builds"),
    import("../../pages/Bake"),
    import("../../pages/DockerfileWorkbench"),
    import("../../pages/Apps"),
    import("../../pages/DevContainer"),
    import("../../pages/ComposeToKube"),
    import("../../pages/KubeApp"),
    import("../../pages/KubeBrowser"),
    import("../../pages/Explore"),
    import("../../pages/Extensions"),
    import("../../pages/QuaysideExtension"),
    import("../../components/extensions/Frame"),
    import("../../components/extensions/Services"),
    import("../../pages/ExploreFiles"),
    import("../../pages/ExploreManifest"),
    import("../../pages/Deploy"),
    import("../../pages/Ai"),
    import("../../pages/Security"),
    import("../../pages/Resources"),
    import("../../pages/Diagnostics"),
    import("../../pages/Compatibility"),
    import("../../pages/Settings"),
    import("../../pages/Storage"),
    import("../../components/WslDoctor"),
    import("../../lib/wslCompactWatcher"),
    import("../../pages/Move"),
    import("../../pages/VolumeDetail"),
    import("../../pages/NetworkDetail"),
    import("../../pages/Ports"),
    import("../../pages/Devices"),
    import("../../pages/Sandboxes"),
    import("../../pages/Models"),
    import("../../pages/McpServer"),
    import("../../components/gateway/McpServers"),
    import("../../pages/SandboxDetail"),
    import("../../components/SandboxEgressListener"),
    import("../../pages/WindowsContainers"),
    import("../../lib/insightsRunner"),
    import("../../lib/backgroundDiagnosis"),
    import("../../components/ai/AskDock"),
    import("../../components/PaletteBody"),
    import("../../components/Timeline"),
    import("../../components/EnergyStats"),
    import("../../components/EnergyStatus"),
    import("../../components/ContainerPortability"),
    import("../../pages/Machines"),
    import("../../pages/Engines"),
  ]);
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "setImmediate", "clearImmediate", "Date", "requestAnimationFrame", "cancelAnimationFrame"] });
}, 60_000);

afterAll(() => {
  cleanup();
  vi.useRealTimers();
});

describe("the polling budget", () => {
  it("holds on every page, with the window showing and hidden", async () => {
    const { App } = await import("../../App");
    const { ActivityProvider } = await import("../../lib/activity");
    const { EngineProvider } = await import("../../lib/engine");
    const { PreferencesProvider } = await import("../../lib/preferences");
    const { UiProvider, useUi } = await import("../../lib/ui");
    const { UpdatesProvider } = await import("../../lib/updates");
    const { ContextMenuProvider } = await import("../../lib/contextMenu");
    function PaletteOpener() {
      setPalette = useUi().setPaletteOpen;
      return null;
    }
    const { queryDefaults } = await import("../../lib/queryDefaults");
    // As src/main.tsx builds it, with a memory router in place of the hash router.
    const client = new QueryClient({ defaultOptions: { queries: queryDefaults } });
    render(
      <PreferencesProvider>
        <QueryClientProvider client={client}>
          <MemoryRouter initialEntries={["/containers"]}>
            <ActivityProvider>
              <EngineProvider>
                <UpdatesProvider>
                  <UiProvider>
                    <ContextMenuProvider>
                      <Navigator />
                      <PaletteOpener />
                      <App />
                    </ContextMenuProvider>
                  </UiProvider>
                </UpdatesProvider>
              </EngineProvider>
            </ActivityProvider>
          </MemoryRouter>
        </QueryClientProvider>
      </PreferencesProvider>,
    );
    await run(SETTLE_MS);

    const { STATS_INTERVAL } = await import("../../lib/queries");
    const { pauseLiveUpdates, resumeLiveUpdates } = await import("../../lib/liveUpdates");
    const { GPU_SAMPLE_INTERVAL } = await import("../../lib/gpuDetails");
    const { ENERGY_SAMPLE_INTERVAL } = await import("../../lib/energy");
    const { SCAN_INTERVAL } = await import("../../lib/models");
    const { MACHINES_INTERVAL } = await import("../../lib/machines");
    const maxSamples = 60_000 / STATS_INTERVAL;
    const maxGpuSamples = 60_000 / GPU_SAMPLE_INTERVAL;
    const maxEnergySamples = 60_000 / ENERGY_SAMPLE_INTERVAL;
    const maxScans = 60_000 / SCAN_INTERVAL;
    const maxMachineReads = 60_000 / MACHINES_INTERVAL;
    const { USB_REFRESH } = await import("../../lib/usbDevices");
    const maxUsbReads = 60_000 / USB_REFRESH;
    const { GLANCE_INTERVAL } = await import("../../lib/engineOverview");
    const maxGlances = (60_000 / GLANCE_INTERVAL) * RUNNING_ENGINES;
    const { RECENT_LOG_INTERVAL, CALL_LOG_INTERVAL } = await import("../../lib/diagnostics");
    const maxCallLogReads = (route: string) => 60_000 / (CALL_LOG_ROUTES.has(route) ? CALL_LOG_INTERVAL : RECENT_LOG_INTERVAL) + (AGENT_ROUTES.has(route) ? 60_000 / AGENT_POLL_MS : 0);
    const { emit } = await import("@tauri-apps/api/event");
    const { dispatch } = await import("../../../demo/fixtures/handlers");
    const { active } = (await dispatch("engines_bootstrap")) as { active: { kind: string; generation: number } };
    /** A tag on the engine. Its event reads the containers list again between polls, as engine events do all day, so the page's own polls aren't in step with that list by chance. */
    const imageEvent = () => emit("engine://event", { engine: active.kind, generation: active.generation, objectType: "image", action: "tag", id: "sha256:0f1e", name: "shop-api:latest", time: null });
    const results: {
      route: string;
      polls: number;
      lists: number;
      focus: number;
      samples: number;
      glances: number;
      gpu: number;
      energy: number;
      energyReads: number;
      scans: number;
      machines: number;
      usb: number;
      hidden: number;
      hiddenGlances: number;
      hiddenGpu: number;
      hiddenEnergy: number;
      hiddenScans: number;
      hiddenMachines: number;
      hiddenUsb: number;
      callLog: number;
      hiddenCallLog: number;
      pausedCallLog: number;
      measured: number;
      showing: string;
      onFocus: string;
      whileHidden: string;
      paused: number;
      whilePaused: string;
      clusterReads: number;
      kubectl: number;
    }[] = [];
    for (const route of ROUTES) {
      const entered = last();
      await act(async () => navigate(route));
      await run(2_000);
      await act(async () => {
        await imageEvent();
      });
      await run(SETTLE_MS - 2_000);
      const shown = document.querySelector("main h1, main [role=heading]")?.textContent ?? null;
      expect(shown, `${route} rendered a page`).toBeTruthy();

      let from = last();
      await run(60_000);
      const visible = engineCallsSince(from);
      const lists = listsSince(from);

      // Back from another window, with no time passing, so only what the focus starts is counted.
      from = last();
      await act(async () => {
        focusWindow();
        for (let i = 0; i < 20; i++) await Promise.resolve();
      });
      const focused = engineCallsSince(from);

      show("hidden");
      await run(SETTLE_MS);
      from = last();
      await run(60_000);
      const hidden = engineCallsSince(from);
      const measured = calls().filter((c) => c.seq > entered && STORAGE_ONLY.has(c.cmd)).length;
      show("visible");

      // Pause Live Updates (WCAG 2.2.2): with the page showing, nothing reads anything until Resume.
      act(() => pauseLiveUpdates());
      await run(SETTLE_MS);
      from = last();
      await run(60_000);
      const held = engineCallsSince(from);
      act(() => resumeLiveUpdates());

      results.push({
        route,
        polls: visible.polls,
        lists,
        focus: focused.all,
        samples: visible.samples,
        glances: visible.glances,
        gpu: visible.gpu,
        energy: visible.energy,
        energyReads: visible.energyReads + hidden.energyReads,
        scans: visible.scans,
        machines: visible.machines,
        usb: visible.usb,
        hidden: hidden.all,
        hiddenGlances: hidden.glances,
        hiddenGpu: hidden.gpu,
        hiddenEnergy: hidden.energy,
        hiddenScans: hidden.scans,
        hiddenMachines: hidden.machines,
        hiddenUsb: hidden.usb,
        callLog: visible.callLog,
        hiddenCallLog: hidden.callLog,
        pausedCallLog: held.callLog,
        measured,
        showing: breakdown(visible.counts),
        onFocus: breakdown(focused.counts),
        whileHidden: breakdown(hidden.counts),
        paused: held.all + held.glances + held.gpu + held.energy + held.scans + held.machines + held.usb,
        whilePaused: breakdown(held.counts),
        clusterReads: visible.counts.get(CLUSTER_STATUS) ?? 0,
        kubectl: [...visible.counts].reduce((sum, [cmd, n]) => sum + (KUBECTL[cmd] ?? 0) * n, 0),
      });
    }

    // Opening the command palette reads nothing for Quayside's cluster: Start Quayside's Cluster
    // shows from the status a page read.
    const beforePalette = last();
    await act(async () => setPalette(true));
    await run(2_000);
    const paletteShown = !!document.querySelector(".palette");
    const paletteReads = calls().filter((c) => c.seq > beforePalette && c.cmd === CLUSTER_STATUS).length;
    await act(async () => setPalette(false));

    // QUAYSIDE_POLLING_REPORT=1 prints every route's counts, for docs/performance.md.
    const env = (globalThis as { process?: { env: Record<string, string | undefined> } }).process?.env ?? {};
    if (env.QUAYSIDE_POLLING_REPORT) console.table(results);
    const over = results.flatMap((r) => [
      ...(r.polls > BUDGET.visible ? [`${r.route}: ${r.polls} engine calls a minute while showing, besides stats (${r.showing}); the budget is ${BUDGET.visible}`] : []),
      ...(r.lists > (LIST_BUDGET[r.route] ?? Infinity) ? [`${r.route}: ${r.lists} container lists a minute (${r.showing}); the budget is ${LIST_BUDGET[r.route]}`] : []),
      ...(r.focus > FOCUS_BUDGET ? [`${r.route}: ${r.focus} engine calls when the window came back to the front (${r.onFocus}); the budget is ${FOCUS_BUDGET}`] : []),
      ...(r.samples > maxSamples ? [`${r.route}: ${r.samples} stats samples a minute (${r.showing}); one every ${STATS_INTERVAL / 1000} s is ${maxSamples}`] : []),
      ...(r.hidden > BUDGET.hidden ? [`${r.route}: ${r.hidden} engine calls a minute while hidden (${r.whileHidden}); the budget is ${BUDGET.hidden}`] : []),
      ...(r.gpu > (r.route === GPU_ROUTE ? maxGpuSamples : 0) ? [`${r.route}: ${r.gpu} GPU samples a minute; only a GPU container's Stats tab reads them, one every ${GPU_SAMPLE_INTERVAL / 1000} s`] : []),
      ...(r.hiddenGpu > 0 ? [`${r.route}: ${r.hiddenGpu} GPU samples a minute while hidden`] : []),
      ...(r.route === GPU_ROUTE && r.gpu === 0 ? [`${r.route}: no GPU samples while showing`] : []),
      ...(r.energy > (ENERGY_ROUTES.has(r.route) ? maxEnergySamples : 0) ? [`${r.route}: ${r.energy} energy samples a minute; only a container's Stats tab takes them, one every ${ENERGY_SAMPLE_INTERVAL / 1000} s`] : []),
      ...(r.hiddenEnergy > 0 ? [`${r.route}: ${r.hiddenEnergy} energy samples a minute while hidden`] : []),
      ...(ENERGY_ROUTES.has(r.route) && r.energy === 0 ? [`${r.route}: no energy samples while showing, with energy estimates on`] : []),
      ...(r.energyReads > 0 ? [`${r.route}: ${r.energyReads} energy status reads over two minutes; it's read once and kept fresh by its event`] : []),
      ...(r.machines > (MACHINE_ROUTES.has(r.route) ? maxMachineReads : 0) ? [`${r.route}: ${r.machines} machine list reads a minute; only the Machines pages read it, one every ${MACHINES_INTERVAL / 1000} s`] : []),
      ...(r.hiddenMachines > 0 ? [`${r.route}: ${r.hiddenMachines} machine list reads a minute while hidden`] : []),
      ...(MACHINE_ROUTES.has(r.route) && r.machines === 0 ? [`${r.route}: no machine list reads while showing, with Linux machines on`] : []),
      ...(r.usb > (r.route === USB_ROUTE ? maxUsbReads : 0) ? [`${r.route}: ${r.usb} USB device reads a minute; only the Devices page reads them, one every ${USB_REFRESH / 1000} s`] : []),
      ...(r.hiddenUsb > 0 ? [`${r.route}: ${r.hiddenUsb} USB device reads a minute while hidden`] : []),
      ...(r.route === USB_ROUTE && r.usb === 0 ? [`${r.route}: no USB device reads while showing, with USB devices on`] : []),
      ...(r.measured > (r.route === "/storage" ? STORAGE_LOOKS : 0) ? [`${r.route}: ${r.measured} WSL breakdowns over two minutes; only Storage measures WSL, ${STORAGE_LOOKS} looks as it opens`] : []),
      ...(r.route === "/storage" && r.measured === 0 ? [`${r.route}: no WSL breakdown, so the WSL sections didn't load`] : []),
      ...(r.scans > (MODEL_ROUTES.has(r.route) ? maxScans : 0) ? [`${r.route}: ${r.scans} model server scans a minute; only Models and AI setup ask, one every ${SCAN_INTERVAL / 1000} s`] : []),
      ...(r.hiddenScans > 0 ? [`${r.route}: ${r.hiddenScans} model server scans a minute while hidden`] : []),
      ...(r.route === "/models" && r.scans === 0 ? [`${r.route}: no model server scans while showing`] : []),
      ...(r.glances > (r.route === GLANCE_ROUTE ? maxGlances : 0) ? [`${r.route}: ${r.glances} engine glances a minute; only the Engines page glances, at each running engine every ${GLANCE_INTERVAL / 1000} s, ${maxGlances} here`] : []),
      ...(r.hiddenGlances > 0 ? [`${r.route}: ${r.hiddenGlances} engine glances a minute while hidden`] : []),
      ...(r.route === GLANCE_ROUTE && r.glances === 0 ? [`${r.route}: no engine glances while showing`] : []),
      ...(r.paused > 0 ? [`${r.route}: ${r.paused} reads a minute with live updates paused (${r.whilePaused || "samples and glances"}); paused, nothing reads`] : []),
      ...(r.clusterReads > 0 ? [`${r.route}: ${r.clusterReads} reads a minute of Quayside's cluster's status (${r.showing}); a page reads it once, as it first shows it`] : []),
      ...KUBECTL_BUDGETS.flatMap(([route, budget]) =>
        route.test(r.route) && r.kubectl > budget ? [`${r.route}: ${r.kubectl} kubectl processes a minute (${r.showing}); the budget is ${budget}`] : [],
      ),
      ...(r.callLog > maxCallLogReads(r.route) ? [`${r.route}: ${r.callLog} call log reads a minute while showing; ${maxCallLogReads(r.route)} at most here`] : []),
      ...(r.hiddenCallLog > 0 ? [`${r.route}: ${r.hiddenCallLog} call log reads a minute while hidden; nothing reads it then`] : []),
      ...(r.pausedCallLog > 0 ? [`${r.route}: ${r.pausedCallLog} call log reads a minute with live updates paused; nothing reads it then`] : []),
    ]);
    if (!paletteShown) over.push("the command palette didn't open, so its reads weren't counted");
    if (paletteReads > 0) over.push(`opening the command palette read Quayside's cluster's status ${paletteReads} times; it shows what a page read`);
    expect(over).toEqual([]);
    // About two minutes on a quiet PC; one busy building takes longer.
  }, 300_000);
});
