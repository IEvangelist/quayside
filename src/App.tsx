import { useQueryClient } from "@tanstack/react-query";
import { Blocks, Boxes, ChevronDown, Database, Hammer, HardDrive, Layers, LoaderCircle, Network, PanelLeftClose, PanelLeftOpen, RotateCw, Settings, Rocket, ShieldCheck, Stethoscope, Telescope, Unplug, type LucideIcon } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { Button as AriaButton, RouterProvider } from "react-aria-components";
import { Navigate, NavLink, Route, Routes, useHref, useLocation, useNavigate } from "react-router";
import { StatusBar } from "./components/Activity";
import { CommandPalette } from "./components/CommandPalette";
import { EngineSwitcher } from "./components/EngineSwitcher";
import { TitleBar } from "./components/TitleBar";
import { Toasts } from "./components/Toasts";
import { Button, SkeletonRows } from "./components/ui";
import { useEngine } from "./lib/engine";
import { formatCount } from "./lib/format";
import { useContainers, useImages, useNetworks, useVolumes } from "./lib/queries";
import { useShortcuts } from "./lib/shortcuts";
import { useUi } from "./lib/ui";
import { ContainerDetailPage } from "./pages/ContainerDetail";
import { ContainersPage } from "./pages/Containers";
import { ImageDetailPage } from "./pages/ImageDetail";
import { ImagesPage } from "./pages/Images";
import { BuildDetailPage, BuildsPage } from "./pages/Builds";
import { AppDetailPage, AppsPage } from "./pages/Apps";
import { ExplorePage, ExploreRepoPage } from "./pages/Explore";
import { DeployPage } from "./pages/Deploy";
import { SecurityPage } from "./pages/Security";
import { NetworksPage, VolumesPage } from "./pages/Resources";
import { DiagnosticsPage } from "./pages/Diagnostics";
import { SettingsPage } from "./pages/Settings";
import { StoragePage } from "./pages/Storage";
import { VolumeDetailPage } from "./pages/VolumeDetail";
import { NetworkDetailPage } from "./pages/NetworkDetail";
import { WelcomePage } from "./pages/Welcome";
import { useRestartEngine } from "./components/EngineResources";
import { useTrayBridge } from "./lib/tray";
import { PolishLab } from "./components/PolishLab";
import { usePolishFlag } from "./lib/polish";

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
 * The location the routes render. With page transitions on (Polish Lab), a path change swaps
 * inside a view transition, so every way of navigating animates. Filter, sort and tab changes
 * (same path) apply directly.
 */
function useShownLocation() {
  const location = useLocation();
  const enabled = usePolishFlag("transitions");
  const [shown, setShown] = useState(location);

  useLayoutEffect(() => {
    if (location === shown) return;
    const reduced = document.documentElement.dataset.motion === "reduced" || matchMedia("(prefers-reduced-motion: reduce)").matches;
    if (!enabled || reduced || location.pathname === shown.pathname || !document.startViewTransition) {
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
    void transition.finished.finally(() => {
      if (root.dataset.vt) delete root.dataset.vt;
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [location]);

  return enabled ? shown : location;
}

const titles: [RegExp, string][] = [
  [/^\/containers\/.+/, "Container"],
  [/^\/containers/, "Containers"],
  [/^\/images\/.+/, "Image"],
  [/^\/images/, "Images"],
  [/^\/volumes\/.+/, "Volume"],
  [/^\/volumes/, "Volumes"],
  [/^\/networks\/.+/, "Network"],
  [/^\/networks/, "Networks"],
  [/^\/storage/, "Storage"],
  [/^\/settings/, "Settings"],
  [/^\/diagnostics/, "Diagnostics"],
];

function NavItem({ to, icon: Icon, label, count }: { to: string; icon: LucideIcon; label: string; count?: number }) {
  return (
    <li>
      <NavLink to={to} className="nav-link" data-label={label} aria-label={count != null ? `${label} ${formatCount(count)}` : label}>
        <Icon className="nav-icon" size={16} aria-hidden="true" />
        <span className="nav-label">{label}</span>{" "}
        {count != null && (
          <span className="nav-count" aria-hidden="true">
            {formatCount(count)}
          </span>
        )}
      </NavLink>
    </li>
  );
}

function SidebarToggle() {
  const { sidebarRail, toggleSidebar } = useUi();
  const label = sidebarRail ? "Expand Sidebar" : "Collapse Sidebar";
  const Icon = sidebarRail ? PanelLeftOpen : PanelLeftClose;
  return (
    <AriaButton className="nav-link nav-toggle" data-label={`${label} (Ctrl+B)`} aria-keyshortcuts="Control+B" onPress={toggleSidebar}>
      <Icon className="nav-icon" size={16} aria-hidden="true" />
      <span className="nav-label">{label}</span>{" "}
      <span className="nav-count">Ctrl+B</span>
    </AriaButton>
  );
}

const ENGINE_HINT = "berth.hasEngine.v1";

const skeletonNav: { icon: LucideIcon; label: string; to: string; count: boolean }[] = [
  { icon: Boxes, label: "Containers", to: "/containers", count: true },
  { icon: Blocks, label: "Apps", to: "/apps", count: false },
  { icon: Layers, label: "Images", to: "/images", count: true },
  { icon: Hammer, label: "Builds", to: "/builds", count: false },
  { icon: HardDrive, label: "Volumes", to: "/volumes", count: true },
  { icon: Network, label: "Networks", to: "/networks", count: true },
  { icon: Database, label: "Storage", to: "/storage", count: false },
  { icon: ShieldCheck, label: "Security", to: "/security", count: false },
];

/**
 * Startup placeholder in the exact shape of the workspace, so connecting to the engine fills the
 * layout in rather than replacing it. Static labels are real; only data shimmers.
 */
function ShellSkeleton() {
  const location = useLocation();
  const title = titles.find(([pattern]) => pattern.test(location.pathname))?.[1] ?? "Containers";
  const current = skeletonNav.find((n) => location.pathname.startsWith(n.to))?.to ?? (["/settings", "/diagnostics"].find((p) => location.pathname.startsWith(p)) ?? "/containers");
  const item = (n: { icon: LucideIcon; label: string; to: string; count?: boolean }) => (
    <li key={n.to}>
      <span className="nav-link" aria-current={current === n.to ? "page" : undefined} data-label={n.label}>
        <n.icon className="nav-icon" size={16} aria-hidden="true" />
        <span className="nav-label">{n.label}</span>
        {n.count && <span className="skeleton skeleton-count" />}
      </span>
    </li>
  );
  return (
    <div className="shell shell-skeleton" aria-busy="true">
      <nav className="sidebar" aria-label="Primary">
        <span className="engine-plate">
          <span className="skeleton skeleton-dot" />
          <span className="engine-plate-text">
            <span className="engine-plate-label">Engine</span>
            <span className="skeleton" style={{ width: "7.5rem", height: "0.875rem", marginTop: 3 }} />
          </span>
          <ChevronDown size={14} className="subtle" aria-hidden="true" />
        </span>
        <ul className="nav">{skeletonNav.map(item)}</ul>
        <span className="nav-spacer" />
        <ul className="nav">
          {item({ icon: Telescope, label: "Explore", to: "/explore" })}
          {item({ icon: Rocket, label: "Deploy", to: "/deploy" })}
          {item({ icon: Stethoscope, label: "Diagnostics", to: "/diagnostics" })}
          {item({ icon: Settings, label: "Settings", to: "/settings" })}
          <li>
            <span className="nav-link">
              <PanelLeftClose className="nav-icon" size={16} aria-hidden="true" />
              <span className="nav-label">Collapse</span>
              <span className="nav-count">Ctrl+B</span>
            </span>
          </li>
        </ul>
      </nav>
      <main className="main" role="status" aria-label={`Connecting to your container engine to load ${title.toLowerCase()}`}>
        <div className="page">
          <header className="page-header">
            <div className="page-title">
              <h1>{title}</h1>
              <span className="skeleton" style={{ width: "9rem" }} />
            </div>
          </header>
          <div className="toolbar">
            <span className="skeleton skeleton-field" />
            <span className="skeleton skeleton-field" style={{ width: "12rem" }} />
          </div>
          <SkeletonRows rows={6} label="Loading" header />
        </div>
      </main>
      <footer className="statusbar" aria-hidden="true">
        <span className="statusbar-item">
          <span className="skeleton skeleton-dot" />
          <span>Connecting…</span>
        </span>
      </footer>
    </div>
  );
}

function Sidebar() {
  const containers = useContainers();
  const images = useImages();
  const volumes = useVolumes();
  const networks = useNetworks();
  return (
    <nav className="sidebar" aria-label="Primary">
      <EngineSwitcher />
      <ul className="nav">
        <NavItem to="/containers" icon={Boxes} label="Containers" count={containers.data?.length} />
        <NavItem to="/apps" icon={Blocks} label="Apps" />
        <NavItem to="/images" icon={Layers} label="Images" count={images.data?.length} />
        <NavItem to="/builds" icon={Hammer} label="Builds" />
        <NavItem to="/volumes" icon={HardDrive} label="Volumes" count={volumes.data?.length} />
        <NavItem to="/networks" icon={Network} label="Networks" count={networks.data?.length} />
        <NavItem to="/storage" icon={Database} label="Storage" />
        <NavItem to="/security" icon={ShieldCheck} label="Security" />
      </ul>
      <span className="nav-spacer" />
      <ul className="nav">
        <NavItem to="/explore" icon={Telescope} label="Explore" />
        <NavItem to="/deploy" icon={Rocket} label="Deploy" />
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
  const { connected, restarting, activeInfo, disconnectReason, reconnect } = useEngine();
  const restartEngine = useRestartEngine();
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

  // The backend turns WSL's "not in the correct state" into this sentence; a restart is the fix.
  const stuck = disconnectReason?.includes("Restarting the engine usually fixes it") ?? false;
  return (
    <div className="connection-bar" data-tone="warn" role="status">
      <Unplug className="connection-bar-icon" size={16} aria-hidden="true" />
      <span className="connection-bar-text">
        <strong>Can't reach {name}</strong>
        <span>{stuck ? disconnectReason : `${disconnectReason ? `${disconnectReason} ` : ""}Lists may be out of date; Berth keeps trying.`}</span>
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
            } finally {
              setTrying(false);
            }
          }}
        >
          Try Again
        </Button>
        <Button size="sm" variant={stuck ? "primary" : "default"} icon={RotateCw} onPress={() => void restartEngine()}>
          Restart Engine
        </Button>
      </span>
    </div>
  );
}

function Workspace() {
  const location = useLocation();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const { active } = useEngine();
  const { setPaletteOpen, openPull, setActivityOpen, activityOpen, toggleSidebar, setShortcutsOpen } = useUi();
  const main = useRef<HTMLElement>(null);
  const firstRender = useRef(true);
  const shown = useShownLocation();

  useEffect(() => {
    const title = titles.find(([pattern]) => pattern.test(location.pathname))?.[1];
    document.title = title ? `${title} · Berth` : "Berth";
    if (firstRender.current) {
      firstRender.current = false;
      return;
    }
    main.current?.scrollTo({ top: 0 });
    main.current?.focus({ preventScroll: true });
  }, [location.pathname]);

  useTrayBridge();
  useShortcuts({
    palette: () => setPaletteOpen(true),
    containers: () => navigate("/containers"),
    images: () => navigate("/images"),
    volumes: () => navigate("/volumes"),
    networks: () => navigate("/networks"),
    storage: () => navigate("/storage"),
    settings: () => navigate("/settings"),
    pull: () => openPull(),
    activity: () => setActivityOpen(true),
    help: () => setShortcutsOpen(true),
    sidebar: toggleSidebar,
    search: () => main.current?.querySelector<HTMLInputElement>(".search input")?.focus(),
    refresh: () => void queryClient.invalidateQueries({ queryKey: [active?.kind] }),
  });

  return (
    <div className="shell">
      <a className="skip-link" href="#main" onClick={(e) => (e.preventDefault(), main.current?.focus())}>
        Skip to content
      </a>
      <Sidebar />
      <main className="main" id="main" ref={main} tabIndex={-1}>
        <ConnectionBanner />
        <Routes location={shown}>
          <Route path="/" element={<Navigate to="/containers" replace />} />
          <Route path="/containers" element={<ContainersPage />} />
          <Route path="/containers/:id" element={<ContainerDetailPage />} />
          <Route path="/images" element={<ImagesPage />} />
          <Route path="/images/:ref" element={<ImageDetailPage />} />
          <Route path="/apps" element={<AppsPage />} />
          <Route path="/apps/:name" element={<AppDetailPage />} />
          <Route path="/deploy" element={<DeployPage />} />
          <Route path="/explore" element={<ExplorePage />} />
          <Route path="/explore/repo" element={<ExploreRepoPage />} />
          <Route path="/builds" element={<BuildsPage />} />
          <Route path="/builds/:id" element={<BuildDetailPage />} />
          <Route path="/volumes" element={<VolumesPage />} />
          <Route path="/volumes/:name" element={<VolumeDetailPage />} />
          <Route path="/networks" element={<NetworksPage />} />
          <Route path="/networks/:name" element={<NetworkDetailPage />} />
          <Route path="/storage" element={<StoragePage />} />
          <Route path="/security" element={<SecurityPage />} />
          <Route path="/settings" element={<SettingsPage />} />
          <Route path="/diagnostics" element={<DiagnosticsPage />} />
          <Route path="*" element={<Navigate to="/containers" replace />} />
        </Routes>
      </main>
      <StatusBar activityOpen={activityOpen} onActivityOpenChange={setActivityOpen} />
    </div>
  );
}

export function App() {
  const navigate = useNavigate();
  const { active, phase } = useEngine();
  const { setPaletteOpen } = useUi();
  useShortcuts(active ? {} : { palette: () => setPaletteOpen(true) });
  const [returning] = useState(() => localStorage.getItem(ENGINE_HINT) === "1");
  useEffect(() => {
    if (phase === "ready" && active) localStorage.setItem(ENGINE_HINT, "1");
  }, [phase, active]);

  return (
    <RouterProvider navigate={navigate} useHref={useHref}>
      <div className="window">
        <TitleBar />
        <div className="window-body">
          {phase === "ready" && active ? (
            <Workspace key={active.kind} />
          ) : phase === "loading" && returning ? (
            <ShellSkeleton />
          ) : (
            <WelcomePage />
          )}
        </div>
      </div>
      <CommandPalette />
      <Toasts />
      <PolishLab />
    </RouterProvider>
  );
}
