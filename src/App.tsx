import { useQueryClient } from "@tanstack/react-query";
import { Boxes, Database, HardDrive, Layers, Network, PanelLeftClose, PanelLeftOpen, Settings, Unplug, type LucideIcon } from "lucide-react";
import { useEffect, useRef } from "react";
import { Button as AriaButton, RouterProvider } from "react-aria-components";
import { Navigate, NavLink, Route, Routes, useHref, useLocation, useNavigate } from "react-router";
import { StatusBar } from "./components/Activity";
import { CommandPalette } from "./components/CommandPalette";
import { EngineSwitcher } from "./components/EngineSwitcher";
import { TitleBar } from "./components/TitleBar";
import { Toasts } from "./components/Toasts";
import { Banner, Button } from "./components/ui";
import { useEngine } from "./lib/engine";
import { formatCount } from "./lib/format";
import { useContainers, useImages, useNetworks, useVolumes } from "./lib/queries";
import { useShortcuts } from "./lib/shortcuts";
import { useUi } from "./lib/ui";
import { ContainerDetailPage } from "./pages/ContainerDetail";
import { ContainersPage } from "./pages/Containers";
import { ImageDetailPage } from "./pages/ImageDetail";
import { ImagesPage } from "./pages/Images";
import { NetworksPage, VolumesPage } from "./pages/Resources";
import { SettingsPage } from "./pages/Settings";
import { StoragePage } from "./pages/Storage";
import { VolumeDetailPage } from "./pages/VolumeDetail";
import { NetworkDetailPage } from "./pages/NetworkDetail";
import { WelcomePage } from "./pages/Welcome";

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
];

function NavItem({ to, icon: Icon, label, count }: { to: string; icon: LucideIcon; label: string; count?: number }) {
  return (
    <li>
      <NavLink to={to} className="nav-link" data-label={label} aria-label={count != null ? `${label}, ${formatCount(count)}` : label}>
        <Icon className="nav-icon" size={16} aria-hidden="true" />
        <span className="nav-label">{label}</span>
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
    <AriaButton className="nav-link nav-toggle" data-label={`${label} (Ctrl+B)`} aria-label={label} aria-keyshortcuts="Control+B" onPress={toggleSidebar}>
      <Icon className="nav-icon" size={16} aria-hidden="true" />
      <span className="nav-label">Collapse</span>
      <span className="nav-count" aria-hidden="true">
        Ctrl+B
      </span>
    </AriaButton>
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
        <NavItem to="/images" icon={Layers} label="Images" count={images.data?.length} />
        <NavItem to="/volumes" icon={HardDrive} label="Volumes" count={volumes.data?.length} />
        <NavItem to="/networks" icon={Network} label="Networks" count={networks.data?.length} />
        <NavItem to="/storage" icon={Database} label="Storage" />
      </ul>
      <span className="nav-spacer" />
      <ul className="nav">
        <NavItem to="/settings" icon={Settings} label="Settings" />
        <li>
          <SidebarToggle />
        </li>
      </ul>
    </nav>
  );
}

function ConnectionBanner() {
  const { connected, activeInfo, disconnectReason, refresh } = useEngine();
  if (connected) return null;
  return (
    <div style={{ padding: "var(--s4) var(--s6) 0" }}>
      <Banner
        tone="warn"
        icon={Unplug}
        title={`Lost contact with ${activeInfo?.displayName ?? "the engine"}`}
        actions={
          <Button size="sm" onPress={() => void refresh()}>
            Check Engine
          </Button>
        }
      >
        Berth is reconnecting automatically, so lists may be out of date until it's back.
        {disconnectReason ? ` ${disconnectReason}` : ""}
      </Banner>
    </div>
  );
}

function Workspace() {
  const location = useLocation();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const { active } = useEngine();
  const { setPaletteOpen, openPull, setActivityOpen, activityOpen, toggleSidebar } = useUi();
  const main = useRef<HTMLElement>(null);
  const firstRender = useRef(true);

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
        <Routes>
          <Route path="/" element={<Navigate to="/containers" replace />} />
          <Route path="/containers" element={<ContainersPage />} />
          <Route path="/containers/:id" element={<ContainerDetailPage />} />
          <Route path="/images" element={<ImagesPage />} />
          <Route path="/images/:ref" element={<ImageDetailPage />} />
          <Route path="/volumes" element={<VolumesPage />} />
          <Route path="/volumes/:name" element={<VolumeDetailPage />} />
          <Route path="/networks" element={<NetworksPage />} />
          <Route path="/networks/:name" element={<NetworkDetailPage />} />
          <Route path="/storage" element={<StoragePage />} />
          <Route path="/settings" element={<SettingsPage />} />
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

  return (
    <RouterProvider navigate={navigate} useHref={useHref}>
      <div className="window">
        <TitleBar />
        <div className="window-body">{phase === "ready" && active ? <Workspace key={active.kind} /> : <WelcomePage />}</div>
      </div>
      <CommandPalette />
      <Toasts />
    </RouterProvider>
  );
}
