import { useQueryClient } from "@tanstack/react-query";
import { Blocks, Box, Boxes, Database, EthernetPort, Group, Hammer, HardDrive, Layers, LayoutTemplate, LoaderCircle, Network, PanelLeftClose, PanelLeftOpen, Puzzle, RotateCw, Server, Settings, Rocket, ShieldCheck, ShipWheel, Sparkles, Stethoscope, Telescope, TestTubeDiagonal, Unplug, Usb, type LucideIcon } from "lucide-react";
import { lazy, Suspense, useEffect, useLayoutEffect, useRef, useState, type ComponentType } from "react";
import { flushSync } from "react-dom";
import { Button as AriaButton, RouterProvider } from "react-aria-components";
import { Navigate, NavLink, Route, Routes, useHref, useLocation, useNavigate } from "react-router";
import { StatusBar } from "./components/Activity";
import { CommandPalette } from "./components/CommandPalette";
import { ContainerOpsHost } from "./components/ContainerOps";
import { PodmanHost } from "./components/podman/Host";
import { AssistHost } from "./components/ai/Assist";
import { RemoteEngineDialogHost } from "./components/RemoteEngines";
import { ErrorBoundary, ViewCrash } from "./components/ErrorBoundary";
import { EngineSwitcher } from "./components/EngineSwitcher";
import { canGoBack, TitleBar } from "./components/TitleBar";
import { Toasts } from "./components/Toasts";
import { McpConfirm } from "./components/McpConfirm";
import { Button } from "./components/ui";
import { useEngine } from "./lib/engine";
import { isOn, useFeatures } from "./lib/features";
import { useT, type Translate } from "./lib/i18n";
import { useAiOn } from "./lib/ai";
import { toggleAsk, useAsk } from "./lib/ask";
import { useActivity } from "./lib/activity";
import type { EngineErrorPayload } from "./lib/api";
import { formatCount } from "./lib/format";
import { whenIdle } from "./lib/idle";
import { attention, useInsights } from "./lib/insights";
import { usePreferences } from "./lib/preferences";
import { useContainers, useImages, useNetworks, useVolumes } from "./lib/queries";
import { ariaShortcut, shortcutText } from "./lib/platform";
import { useShortcuts } from "./lib/shortcuts";
import { refreshEngine } from "./lib/refresh";
import { useUi, useUiFlags } from "./lib/ui";
import { ContainersPage } from "./pages/Containers";
import { WelcomePage } from "./pages/Welcome";
import { useRestartEngine } from "./lib/restartEngine";
import { RestingBanner } from "./components/ResourceSaver";
import { useTrayBridge } from "./lib/tray";
import { useOtelBridge } from "./lib/otel";
import { useSavePointBridge } from "./lib/savepoints";
import { useResourceSaverBridge } from "./lib/resourceSaver";
import { pagesOf, useQuaysideExtensions } from "./lib/quaysideExtensions";
import { Splash } from "./components/Splash";

/** Every page but Containers (where Quayside opens) loads on demand, keeping startup light. */
const pages = {
  containerDetail: () => import("./pages/ContainerDetail"),
  imageDetail: () => import("./pages/ImageDetail"),
  compare: () => import("./pages/Compare"),
  images: () => import("./pages/Images"),
  builds: () => import("./pages/Builds"),
  bake: () => import("./pages/Bake"),
  dockerfile: () => import("./pages/DockerfileWorkbench"),
  containerize: () => import("./pages/Containerize"),
  apps: () => import("./pages/Apps"),
  devContainer: () => import("./pages/DevContainer"),
  composeToKube: () => import("./pages/ComposeToKube"),
  kubeApp: () => import("./pages/KubeApp"),
  explore: () => import("./pages/Explore"),
  extensions: () => import("./pages/Extensions"),
  exploreFiles: () => import("./pages/ExploreFiles"),
  exploreManifest: () => import("./pages/ExploreManifest"),
  deploy: () => import("./pages/Deploy"),
  ai: () => import("./pages/Ai"),
  security: () => import("./pages/Security"),
  resources: () => import("./pages/Resources"),
  diagnostics: () => import("./pages/Diagnostics"),
  compatibility: () => import("./pages/Compatibility"),
  settings: () => import("./pages/Settings"),
  storage: () => import("./pages/Storage"),
  move: () => import("./pages/Move"),
  volumeDetail: () => import("./pages/VolumeDetail"),
  networkDetail: () => import("./pages/NetworkDetail"),
  ports: () => import("./pages/Ports"),
  devices: () => import("./pages/Devices"),
  sandboxes: () => import("./pages/Sandboxes"),
  sandboxDetail: () => import("./pages/SandboxDetail"),
  templates: () => import("./pages/Templates"),
  pods: () => import("./pages/Pods"),
  models: () => import("./pages/Models"),
  tests: () => import("./pages/Tests"),
  machines: () => import("./pages/Machines"),
  windowsContainers: () => import("./pages/WindowsContainers"),
};

function page<M>(load: () => Promise<M>, pick: (module: M) => ComponentType) {
  return lazy(() => load().then((module) => ({ default: pick(module) })));
}

const ContainerDetailPage = page(pages.containerDetail, (m) => m.ContainerDetailPage);
const ImageDetailPage = page(pages.imageDetail, (m) => m.ImageDetailPage);
const ComparePage = page(pages.compare, (m) => m.ComparePage);
const ImagesPage = page(pages.images, (m) => m.ImagesPage);
const BuildsPage = page(pages.builds, (m) => m.BuildsPage);
const BuildDetailPage = page(pages.builds, (m) => m.BuildDetailPage);
const BakePage = page(pages.bake, (m) => m.BakePage);
const DockerfileWorkbenchPage = page(pages.dockerfile, (m) => m.DockerfileWorkbenchPage);
const ContainerizePage = page(pages.containerize, (m) => m.ContainerizePage);
const AppsPage = page(pages.apps, (m) => m.AppsPage);
const AppDetailPage = page(pages.apps, (m) => m.AppDetailPage);
const DevContainerPage = page(pages.devContainer, (m) => m.DevContainerPage);
const ComposeToKubePage = page(pages.composeToKube, (m) => m.ComposeToKubePage);
const KubeAppPage = page(pages.kubeApp, (m) => m.KubeAppPage);
const KubeBrowserPage = page(() => import("./pages/KubeBrowser"), (m) => m.KubeBrowserPage);
const ExplorePage = page(pages.explore, (m) => m.ExplorePage);
const ExtensionsPage = page(pages.extensions, (m) => m.ExtensionsPage);
const ExtensionViewPage = page(pages.extensions, (m) => m.ExtensionViewPage);
const QuaysideExtensionPage = page(() => import("./pages/QuaysideExtension"), (m) => m.QuaysideExtensionPage);

const ExploreRepoPage = page(pages.explore, (m) => m.ExploreRepoPage);
const ExploreFilesPage = page(pages.exploreFiles, (m) => m.ExploreFilesPage);
const ExploreManifestPage = page(pages.exploreManifest, (m) => m.ExploreManifestPage);
const DeployPage = page(pages.deploy, (m) => m.DeployPage);
const AiPage = page(pages.ai, (m) => m.AiPage);
const SecurityPage = page(pages.security, (m) => m.SecurityPage);
const NetworksPage = page(pages.resources, (m) => m.NetworksPage);
const VolumesPage = page(pages.resources, (m) => m.VolumesPage);
const DiagnosticsPage = page(pages.diagnostics, (m) => m.DiagnosticsPage);
const CompatibilityPage = page(pages.compatibility, (m) => m.CompatibilityPage);
const SettingsPage = page(pages.settings, (m) => m.SettingsPage);
const StoragePage = page(pages.storage, (m) => m.StoragePage);
const MovePage = page(pages.move, (m) => m.MovePage);
const VolumeDetailPage = page(pages.volumeDetail, (m) => m.VolumeDetailPage);
const NetworkDetailPage = page(pages.networkDetail, (m) => m.NetworkDetailPage);
const PortsPage = page(pages.ports, (m) => m.PortsPage);
const DevicesPage = page(pages.devices, (m) => m.DevicesPage);
const SandboxesPage = page(pages.sandboxes, (m) => m.SandboxesPage);
const SandboxDetailPage = page(pages.sandboxDetail, (m) => m.SandboxDetailPage);
const TemplatesPage = page(pages.templates, (m) => m.TemplatesPage);
const PodsPage = page(pages.pods, (m) => m.PodsPage);
const PodDetailPage = page(pages.pods, (m) => m.PodDetailPage);
const ModelsPage = page(pages.models, (m) => m.ModelsPage);
/** Models' sidebar glyph loads with its code, so the Labs page adds only its route to startup. */
const ModelsIcon = lazy(() => import("./lib/models").then((m) => ({ default: m.ModelsIcon })));
const TestsPage = page(pages.tests, (m) => m.TestsPage);
const TestSessionPage = page(pages.tests, (m) => m.TestSessionPage);
const MachinesPage = page(pages.machines, (m) => m.MachinesPage);
const MachineDetailPage = page(pages.machines, (m) => m.MachineDetailPage);
const WindowsContainersPage = page(pages.windowsContainers, (m) => m.WindowsContainersPage);
/** Insight detection loads after startup; the sidebar's count reads its results when they arrive. */
const InsightsRunner = lazy(() => import("./lib/insightsRunner"));
const BackgroundDiagnosis = lazy(() => import("./lib/backgroundDiagnosis"));
/** Alert rules' notifications load only while the `log-alerts` flag is on. */
const LogAlertsListener = lazy(() => import("./components/logs/LogAlertsListener"));
/** Hosts a sandbox asks for while it runs: a toast, a desktop notification and the cards' data. */
const SandboxEgressListener = lazy(() => import("./components/SandboxEgressListener"));
/** Extensions' tools and palette commands run in hidden frames, loaded only while `quayside-extensions` is on. */
const ExtensionServices = lazy(() => import("./components/extensions/Services"));
/** Automatic image update checks load only while Settings > Images turns them on, so Off costs nothing. */
const UpdatesRunner = lazy(() => import("./lib/updatesRunner"));

function UpdatesSchedule() {
  const on = usePreferences().preferences.imageUpdateChecks !== "off";
  return on ? <UpdatesRunner /> : null;
}
/** Compact When Idle's watcher: nothing at all until a disk is waiting for its engine to be idle. */
const WslCompactWatcher = lazy(() => import("./lib/wslCompactWatcher"));
/** Ask Quayside's dock loads the first time it opens. */
const AskDock = lazy(() => import("./components/ai/AskDock").then((m) => ({ default: m.AskDock })));

/** The dock stays mounted once opened, so its conversation survives closing it and moving between pages. */
function AskDockSlot() {
  const { mounted } = useAsk();
  const aiOn = useAiOn();
  if (!mounted || !aiOn) return null;
  return (
    <Suspense fallback={null}>
      <AskDock />
    </Suspense>
  );
}

/** Fetches the other pages once the first one is up, so moving between them never waits. */
function usePreloadPages() {
  useEffect(
    () =>
      whenIdle(() => {
        for (const load of Object.values(pages)) void load().catch(() => undefined);
      }, 3000),
    [],
  );
}

/** The last table row pressed, so its name can fly into the detail page it opens. */
let pressedRow: { row: Element; at: number } | null = null;
if (typeof window !== "undefined") {
  window.addEventListener(
    "pointerdown",
    (e) => {
      const row = (e.target as Element | null)?.closest?.("[role=row]");
      pressedRow = row ? { row, at: Date.now() } : pressedRow;
    },
    true,
  );
}

function pressedTitle(): HTMLElement | null {
  if (!pressedRow || Date.now() - pressedRow.at > 2000 || !pressedRow.row.isConnected) return null;
  return pressedRow.row.querySelector<HTMLElement>(".cell-title, .cell-link, .files-name");
}

/**
 * The location the routes render. A path change swaps inside a view transition, so every way of
 * navigating animates. Filter, sort and tab changes (same path) apply directly.
 */
function useShownLocation() {
  const location = useLocation();
  const [shown, setShown] = useState(location);

  useLayoutEffect(() => {
    if (location === shown) return;
    const reduced = document.documentElement.dataset.motion === "reduced" || matchMedia("(prefers-reduced-motion: reduce)").matches;
    if (reduced || location.pathname === shown.pathname || !document.startViewTransition) {
      setShown(location);
      return;
    }
    const root = document.documentElement;
    const forward = location.pathname.startsWith(`${shown.pathname}/`);
    const back = shown.pathname.startsWith(`${location.pathname}/`);
    root.dataset.vt = forward ? "forward" : back ? "back" : "lateral";
    const hero = forward ? pressedTitle() : null;
    if (hero) hero.style.viewTransitionName = "hero";
    const transition = document.startViewTransition(() => {
      if (hero) hero.style.viewTransitionName = "";
      flushSync(() => setShown(location));
    });
    // A newer navigation skips this transition, which rejects `ready`; the swap still happens.
    transition.ready.catch(() => {});
    void transition.finished.finally(() => {
      if (root.dataset.vt) delete root.dataset.vt;
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [location]);

  return shown;
}

// A title in the catalog is a function, so it's read in the window's language.
const titles: [RegExp, string | ((t: Translate) => string)][] = [
  [/^\/containers\/.+/, "Container"],
  [/^\/containers/, "Containers"],
  [/^\/images\/.+/, "Image"],
  [/^\/images/, "Images"],
  [/^\/volumes\/.+/, "Volume"],
  [/^\/volumes/, "Volumes"],
  [/^\/networks\/.+/, "Network"],
  [/^\/networks/, "Networks"],
  [/^\/ports/, "Ports"],
  [/^\/devices/, (t) => t("nav.devices", "Devices")],
  [/^\/pods\/.+/, "Pod"],
  [/^\/pods/, "Pods"],
  [/^\/machines\/.+/, "Machine"],
  [/^\/machines/, "Machines"],
  [/^\/storage/, "Storage"],
  [/^\/sandboxes/, "Sandboxes"],
  [/^\/templates/, "Templates"],
  [/^\/models/, "Models"],
  [/^\/tests\/.+/, "Test Session"],
  [/^\/tests/, "Tests"],
  [/^\/(?:extensions\/.+|ext\/)/, "Extension"],
  [/^\/extensions/, "Extensions"],
  [/^\/move/, "Move to Another Engine"],
  [/^\/windows-containers/, "Windows containers"],
  [/^\/ai/, "AI"],
  [/^\/settings/, "Settings"],
  [/^\/diagnostics/, "Diagnostics"],
];

function NavItem({ to, icon: Icon, label, count, alert }: { to: string; icon: LucideIcon; label: string; count?: number; alert?: { count: number; tone: "danger" | "warn"; words: string } }) {
  const name = alert ? `${label}, ${alert.words}` : count != null ? `${label} ${formatCount(count)}` : label;
  return (
    <li>
      <NavLink to={to} className="nav-link" data-label={alert ? name : label} data-alert={alert?.tone} aria-label={name}>
        <Icon className="nav-icon" size={16} aria-hidden="true" />
        <span className="nav-label">{label}</span>{" "}
        {count != null && (
          <span className="nav-count" aria-hidden="true">
            {formatCount(count)}
          </span>
        )}
        {alert && (
          <span className="nav-count nav-alert" data-tone={alert.tone} aria-hidden="true">
            {formatCount(alert.count)}
          </span>
        )}
      </NavLink>
    </li>
  );
}

/** AI, with how many insights need attention (problems and warnings; info never counts). */
function AiNavItem() {
  const { shown } = useInsights();
  const { count, tone } = attention(shown);
  const alert = tone ? { count, tone, words: count === 1 ? "1 insight needs attention" : `${formatCount(count)} insights need attention` } : undefined;
  return <NavItem to="/ai" icon={Sparkles} label="AI" alert={alert} />;
}

function SidebarToggle() {
  const { toggleSidebar } = useUi();
  const { sidebarRail } = useUiFlags();
  const label = sidebarRail ? "Expand Sidebar" : "Collapse Sidebar";
  const Icon = sidebarRail ? PanelLeftOpen : PanelLeftClose;
  return (
    <AriaButton className="nav-link nav-toggle" data-label={`${label} (${shortcutText("Ctrl+B")})`} aria-keyshortcuts={ariaShortcut("Control+B")} onPress={toggleSidebar}>
      <Icon className="nav-icon" size={16} aria-hidden="true" />
      <span className="nav-label">{label}</span>{" "}
      <span className="nav-count">{shortcutText("Ctrl+B")}</span>
    </AriaButton>
  );
}

/** Pages Quayside extensions add, while they're on. */
function ExtensionNav() {
  const t = useT();
  const entries = pagesOf(useQuaysideExtensions().data);
  if (!entries.length) return null;
  return (
    <div className="nav-group">
      <span className="nav-heading" id="nav-extension-pages">
        <span className="nav-heading-text">{t("nav.extensionPages", "Extensions")}</span>
      </span>
      <ul className="nav" aria-labelledby="nav-extension-pages">
        {entries.map((e) => (
          <NavItem key={e.href} to={e.href} icon={Puzzle} label={e.page.title} />
        ))}
      </ul>
    </div>
  );
}

function Sidebar() {
  const containers = useContainers();
  const images = useImages();
  const volumes = useVolumes();
  const networks = useNetworks();
  // Pods are Podman's own; the item shows only while it's the engine in use.
  const podman = useEngine().active?.kind === "podman";
  const modelsOn = isOn(useFeatures().data, "local-models");
  // Machines shows while its Labs flag is on.
  const machines = isOn(useFeatures().data, "linux-machines");
  // Devices shows while its Labs flag is on.
  const devices = isOn(useFeatures().data, "usb-devices");
  const t = useT();
  return (
    <nav className="sidebar" aria-label="Primary">
      <EngineSwitcher />
      <div className="nav-group">
        <span className="nav-heading" id="nav-engine">
          <span className="nav-heading-text">Engine</span>
        </span>
        <ul className="nav" aria-labelledby="nav-engine">
          <NavItem to="/containers" icon={Boxes} label="Containers" count={containers.data?.length} />
          {podman && <NavItem to="/pods" icon={Group} label="Pods" />}
          <NavItem to="/apps" icon={Blocks} label="Apps" />
          <NavItem to="/images" icon={Layers} label="Images" count={images.data?.length} />
          <NavItem to="/builds" icon={Hammer} label="Builds" />
          <NavItem to="/volumes" icon={HardDrive} label="Volumes" count={volumes.data?.length} />
          <NavItem to="/networks" icon={Network} label="Networks" count={networks.data?.length} />
          <NavItem to="/ports" icon={EthernetPort} label="Ports" />
          {devices && <NavItem to="/devices" icon={Usb} label={t("nav.devices", "Devices")} />}
        </ul>
      </div>
      <div className="nav-group">
        <span className="nav-heading" id="nav-workflows">
          <span className="nav-heading-text">Workflows</span>
        </span>
        <ul className="nav" aria-labelledby="nav-workflows">
          <NavItem to="/explore" icon={Telescope} label="Explore" />
          <NavItem to="/templates" icon={LayoutTemplate} label="Templates" />
          {modelsOn && (
            <Suspense fallback={null}>
              <NavItem to="/models" icon={ModelsIcon} label="Models" />
            </Suspense>
          )}
          <NavItem to="/deploy" icon={Rocket} label="Deploy" />
          <NavItem to="/kubernetes" icon={ShipWheel} label="Kubernetes" />
          <NavItem to="/sandboxes" icon={Box} label="Sandboxes" />
          <NavItem to="/tests" icon={TestTubeDiagonal} label="Tests" />
          {machines && <NavItem to="/machines" icon={Server} label="Machines" />}
          <NavItem to="/security" icon={ShieldCheck} label="Security" />
          <NavItem to="/storage" icon={Database} label="Storage" />
        </ul>
      </div>
      <ExtensionNav />
      <span className="nav-spacer" />
      <ul className="nav">
        <NavItem to="/extensions" icon={Puzzle} label="Extensions" />
        <AiNavItem />
        <NavItem to="/diagnostics" icon={Stethoscope} label="Diagnostics" />
        <NavItem to="/settings" icon={Settings} label="Settings" />
        <li>
          <SidebarToggle />
        </li>
      </ul>
    </nav>
  );
}

/** A slim bar pinned above the page while the engine is unreachable or restarting. */
function ConnectionBanner() {
  const { connected, restarting, active, activeInfo, engines, disconnectReason, disconnectCode, reconnect } = useEngine();
  const restartEngine = useRestartEngine();
  const navigate = useNavigate();
  const { notify } = useActivity();
  const [trying, setTrying] = useState(false);
  const name = activeInfo?.displayName ?? "the engine";

  if (restarting) {
    return (
      <div className="connection-bar" data-tone="info" role="status">
        <LoaderCircle className="connection-bar-icon pull-spinner" size={16} aria-hidden="true" />
        <span className="connection-bar-text">
          <strong>Restarting {name}…</strong>
          <span>Containers with a restart policy come back on their own.</span>
        </span>
      </div>
    );
  }
  if (connected) return null;

  // A WSL session in the wrong state comes back after a restart.
  const stuck = disconnectCode === "sessionStuck";
  const others = engines.some((e) => (!!active?.remote || e.kind !== active?.kind) && e.state.kind === "ready");
  return (
    <div className="connection-bar" data-tone="warn" role="status">
      <Unplug className="connection-bar-icon" size={16} aria-hidden="true" />
      <span className="connection-bar-text">
        <strong>Can't reach {name}</strong>
        <span>{stuck ? disconnectReason : `${disconnectReason ? `${disconnectReason} ` : ""}Lists may be out of date; Quayside keeps trying.`}</span>
      </span>
      <span className="connection-bar-actions">
        <Button
          size="sm"
          variant={stuck ? "default" : "primary"}
          isPending={trying}
          onPress={async () => {
            setTrying(true);
            try {
              await reconnect();
            } catch (e) {
              const error = e as EngineErrorPayload;
              notify({ tone: "danger", title: `${name} still isn't answering`, description: error.detail ?? error.message }, "failure");
            } finally {
              setTrying(false);
            }
          }}
        >
          Try Again
        </Button>
        {!active?.remote && (
          <Button size="sm" variant={stuck ? "primary" : "default"} icon={RotateCw} onPress={() => void restartEngine()}>
            Restart Engine
          </Button>
        )}
        {others && (
          <Button size="sm" variant="default" onPress={() => navigate("/settings?section=engines")}>
            Choose Another Engine
          </Button>
        )}
      </span>
    </div>
  );
}

function Workspace() {
  const location = useLocation();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const { active } = useEngine();
  const { setPaletteOpen, openPull, setActivityOpen, toggleSidebar, setShortcutsOpen } = useUi();
  const main = useRef<HTMLElement>(null);
  const firstRender = useRef(true);
  const shown = useShownLocation();
  const aiOn = useAiOn();
  const t = useT();

  useEffect(() => {
    const found = titles.find(([pattern]) => pattern.test(location.pathname))?.[1];
    const title = typeof found === "function" ? found(t) : found;
    document.title = title ? `${title} · Quayside` : "Quayside";
    if (firstRender.current) {
      firstRender.current = false;
      return;
    }
    main.current?.scrollTo({ top: 0 });
    main.current?.focus({ preventScroll: true });
  }, [location.pathname]);

  useTrayBridge();
  useOtelBridge();
  useSavePointBridge();
  useResourceSaverBridge();
  usePreloadPages();
  // Labs flags, read once and kept fresh by their event, so nothing gated waits on them later.
  const features = useFeatures();
  const alertsOn = isOn(features.data, "log-alerts");
  const extensionsOn = isOn(features.data, "quayside-extensions");
  useShortcuts({
    palette: () => setPaletteOpen(true),
    back: () => canGoBack() && navigate(-1),
    forward: () => navigate(1),
    containers: () => navigate("/containers"),
    images: () => navigate("/images"),
    volumes: () => navigate("/volumes"),
    networks: () => navigate("/networks"),
    storage: () => navigate("/storage"),
    ai: () => navigate("/ai"),
    ask: () => (aiOn ? toggleAsk() : navigate("/ai")),
    settings: () => navigate("/settings"),
    pull: () => openPull(),
    activity: () => setActivityOpen(true),
    help: () => setShortcutsOpen(true),
    sidebar: toggleSidebar,
    search: () => main.current?.querySelector<HTMLInputElement>(".search input")?.focus(),
    refresh: () => active && void refreshEngine(queryClient, active.kind),
  });

  return (
    <div className="shell">
      <a className="skip-link" href="#main" onClick={(e) => (e.preventDefault(), main.current?.focus())}>
        Skip to content
      </a>
      <Sidebar />
      <Suspense fallback={null}>
        <InsightsRunner />
        <BackgroundDiagnosis />
        {alertsOn && <LogAlertsListener />}
        <SandboxEgressListener />
        {extensionsOn && <ExtensionServices />}
        <UpdatesSchedule />
        <WslCompactWatcher />
      </Suspense>
      <main className="main" id="main" ref={main} tabIndex={-1}>
        <ConnectionBanner />
        <RestingBanner />
        <ErrorBoundary scope="view" resetKey={shown.pathname} fallback={(props) => <ViewCrash {...props} />}>
          <Suspense fallback={null}>
            <Routes location={shown}>
              <Route path="/" element={<Navigate to="/containers" replace />} />
              <Route path="/containers" element={<ContainersPage />} />
              <Route path="/containers/:id" element={<ContainerDetailPage />} />
              <Route path="/images" element={<ImagesPage />} />
            <Route path="/images/compare" element={<ComparePage />} />
              <Route path="/images/:ref" element={<ImageDetailPage />} />
              <Route path="/apps" element={<AppsPage />} />
              <Route path="/apps/:name" element={<AppDetailPage />} />
              <Route path="/apps/devcontainer/:key" element={<DevContainerPage />} />
              <Route path="/apps/:name/kubernetes" element={<ComposeToKubePage />} />
            <Route path="/apps/k8s/:namespace/:name" element={<KubeAppPage />} />
              <Route path="/kubernetes" element={<KubeBrowserPage />} />
              <Route path="/deploy" element={<DeployPage />} />
              <Route path="/extensions" element={<ExtensionsPage />} />
              <Route path="/extensions/:id" element={<ExtensionViewPage />} />
              <Route path="/ext/:id/:page?" element={<QuaysideExtensionPage />} />
              <Route path="/ai" element={<AiPage />} />
              <Route path="/explore" element={<ExplorePage />} />
              <Route path="/explore/repo" element={<ExploreRepoPage />} />
              <Route path="/explore/files" element={<ExploreFilesPage />} />
              <Route path="/explore/manifest" element={<ExploreManifestPage />} />
              <Route path="/builds" element={<BuildsPage />} />
              <Route path="/builds/dockerfile" element={<DockerfileWorkbenchPage />} />
              <Route path="/builds/containerize" element={<ContainerizePage />} />
              <Route path="/builds/bake" element={<BakePage />} />
          <Route path="/builds/:id" element={<BuildDetailPage />} />
              <Route path="/volumes" element={<VolumesPage />} />
              <Route path="/volumes/:name" element={<VolumeDetailPage />} />
              <Route path="/networks" element={<NetworksPage />} />
              <Route path="/networks/:name" element={<NetworkDetailPage />} />
              <Route path="/ports" element={<PortsPage />} />
              <Route path="/devices" element={<DevicesPage />} />
              <Route path="/pods" element={<PodsPage />} />
              <Route path="/pods/:name" element={<PodDetailPage />} />
              <Route path="/machines" element={<MachinesPage />} />
              <Route path="/machines/:provider/:name" element={<MachineDetailPage />} />
              <Route path="/storage" element={<StoragePage />} />
              <Route path="/sandboxes" element={<SandboxesPage />} />
              <Route path="/sandboxes/:id" element={<SandboxDetailPage />} />
              <Route path="/templates" element={<TemplatesPage />} />
              <Route path="/models" element={<ModelsPage />} />
              <Route path="/tests" element={<TestsPage />} />
              <Route path="/tests/:id" element={<TestSessionPage />} />
              <Route path="/move" element={<MovePage />} />
              <Route path="/security" element={<SecurityPage />} />
              <Route path="/settings" element={<SettingsPage />} />
              <Route path="/diagnostics" element={<DiagnosticsPage />} />
              <Route path="/compatibility" element={<CompatibilityPage />} />
              <Route path="/windows-containers" element={<WindowsContainersPage />} />
              <Route path="*" element={<Navigate to="/containers" replace />} />
            </Routes>
          </Suspense>
        </ErrorBoundary>
      </main>
      <AskDockSlot />
      <ContainerOpsHost />
      <PodmanHost />
      <StatusBarSlot />
    </div>
  );
}

/** Reads the Activity panel's state here, so opening it doesn't re-render the whole workspace. */
function StatusBarSlot() {
  const { activityOpen } = useUiFlags();
  const { setActivityOpen } = useUi();
  return <StatusBar activityOpen={activityOpen} onActivityOpenChange={setActivityOpen} />;
}

export function App() {
  const navigate = useNavigate();
  const { active, phase } = useEngine();
  const { setPaletteOpen } = useUi();
  useShortcuts(active ? {} : { palette: () => setPaletteOpen(true) });

  return (
    <RouterProvider navigate={navigate} useHref={useHref}>
      <div className="window">
        <TitleBar />
        <div className="window-body">
          {phase === "ready" && active ? <Workspace key={`${active.kind}:${active.remote?.id ?? ""}`} /> : phase === "loading" ? null : <WelcomePage />}
          <Splash />
        </div>
      </div>
      <CommandPalette />
      <AssistHost />
      <RemoteEngineDialogHost />
      <Toasts />
      <McpConfirm />
    </RouterProvider>
  );
}
