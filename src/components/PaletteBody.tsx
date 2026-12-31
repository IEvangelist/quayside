import { NoResults } from "./NoResults";
import { open } from "@tauri-apps/plugin-dialog";
import { workbenchHref } from "../lib/craft";
import { chooseFolderToContainerize, containerizeHref } from "../lib/containerize";
import { convertHref } from "../lib/convert";
import { Info, RefreshCw, Bell, Blocks, Box, Boxes, BrainCircuit, Bug, Container as ContainerIcon, Database, Download, Eraser, EthernetPort, Eye, EyeOff, FileCode, FilePlus, FlaskConical, Gauge, Group, Hammer, HardDrive, KeyRound, Layers, LayoutTemplate, ListChecks, Monitor, Moon, Network, PackageOpen, PanelLeft, Pause, Play, Puzzle, RotateCw, Route, ScanSearch, ScrollText, Search, Server, ServerCog, Settings, Sparkles, Sun, Rocket, ShieldCheck, ShipWheel, Stethoscope, Telescope, TestTubeDiagonal, Trash, Truck, Usb } from "lucide-react";
import { openAssist, useAiOn, useExplainables, type AssistRequest } from "../lib/ai";
import { jobFacts } from "../lib/aiAssist";
import { useDeferredValue, useMemo, useState } from "react";
import { Autocomplete, Collection, Header, Input, Menu, MenuItem, MenuSection, SearchField, useFilter } from "react-aria-components";
import { useLocation, useNavigate } from "react-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { api, supportOf, type AppModel, type Container, type EngineErrorPayload, type Image, type WatchStatus } from "../lib/api";
import { PlayIcon, StopIcon, type IconType } from "./ui";
import { useActivity, useJobs } from "../lib/activity";
import { useEngine } from "../lib/engine";
import { formatBytes } from "../lib/format";
import { openAddRemote } from "../lib/remoteEngines";
import { featuresApi, FEATURES_KEY, isOn, useFeatures } from "../lib/features";
import { featureCommands, KEEPS_AFTER_OFF } from "../lib/labsFeatures";
import { T, useT } from "../lib/i18n";
import { localImages } from "../lib/localImages";
import { usePreferences } from "../lib/preferences";
import { useContainerAction, useRemove } from "../lib/queries";
import { useUi, useUiFlags } from "../lib/ui";
import { useUpdates } from "../lib/updates";
import { appOnScreen, arrange, filterSections, firstOf, readRecent, recentCommands, rememberRecent, watchCommand, withAsk, words, type PaletteCommand, type PaletteSection } from "../lib/palette";
import { openContainerOp } from "../lib/containerOps";
import { containerOnScreen, paletteOps } from "../lib/containerPaletteOps";
import { openPodmanDialog } from "../lib/podmanOpen";
import { OP_ICONS } from "./ContainerOps";
import { setWatching } from "../lib/watching";
import { askQuestion, openAsk } from "../lib/ask";
import { osName, shortcutText } from "../lib/platform";
import { catalogKey, templatesApi } from "../lib/templates";
import { useKubeClusterOnce } from "../lib/kube";
import { canStart, useStartCluster } from "../lib/kubeRecovery";
import { useAskBeforeSwitch } from "../lib/portability";
import { pagesOf, useQuaysideExtensions } from "../lib/quaysideExtensions";
import { commandsOf, runExtensionCommand } from "../lib/quaysideExtensionsHost";
import { setLiveUpdatesPaused, useLiveUpdatesPaused } from "../lib/liveUpdates";

/** A command; one shown under Recent names the command it repeats in `source`. */
type Command = PaletteCommand<IconType> & { source?: string };
type Section = PaletteSection<Command>;

const NO_CONTAINERS: Container[] = [];
const NO_IMAGES: Image[] = [];
/** How many containers, images and apps show with nothing typed; typing finds the rest. */
const FIRST_CONTAINERS = 8;
const FIRST_IMAGES = 6;
const FIRST_APPS = 6;
/** How many of a section's matches show once something is typed, so a short query over hundreds of containers stays quick. */
const MOST_MATCHES = 50;

const isActive = (c: Container) => c.state === "running" || c.state === "restarting" || c.state === "paused";

// i18n-ignore-start: what people type from the CLI to find a command; never shown
const CLI = {
  run: "docker run",
  pull: "docker pull",
  build: ["docker build", "Dockerfile"],
  login: "docker login",
  logs: "docker logs",
  clean: ["prune", "rm"],
  rm: "rm",
  rmi: "rmi",
  cache: ["builder", "BuildKit"],
  newDockerfile: ["Dockerfile", "Containerfile"],
};
// i18n-ignore-end

/**
 * Where the container ops go: with nothing typed, the open container's sit in a section of their own
 * that leads the list. Once something is typed, every container's follow the Containers section's
 * own commands.
 */
function withContainerOps(sections: Section[], ops: Command[], onScreen: string | null): Section[] {
  if (!ops.length) return sections;
  if (onScreen) return [{ id: "container-ops", title: onScreen, items: ops }, ...sections];
  return sections.map((s) => (s.id === "containers" ? { ...s, items: [...s.items, ...ops] } : s));
}

/**
 * Mounted only while the palette is open, so app activity never re-renders it in the background.
 * Loaded after startup (see CommandPalette); `typedEarly` is what someone typed while it loaded.
 */
export function PaletteBody({ close, typedEarly = "" }: { close: () => void; typedEarly?: string }) {
  const [typed, setTyped] = useState(typedEarly);
  // Typing paints first; filtering the list can wait a frame when the machine is busy.
  const query = useDeferredValue(typed);
  const { openPull, openRun, setActivityOpen, toggleSidebar, openSignIn, openBuild, confirm } = useUi();
  const { sidebarRail } = useUiFlags();
  const updates = useUpdates();
  const { engines, active, activeInfo, select, remotes, selectRemote } = useEngine();
  const askBeforeSwitch = useAskBeforeSwitch();
  const { update, managed } = usePreferences();
  const themeLocked = "theme" in managed.locked;
  const features = useFeatures().data;
  const t = useT();
  const { notify } = useActivity();
  // The latest failed jobs, which AI can look into from here.
  const failed = useJobs((jobs) => jobs.filter((j) => j.status === "failed").slice(0, 3));
  const aiOn = useAiOn();
  const onScreen = useExplainables();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const { contains, startsWith } = useFilter({ sensitivity: "base" });
  // Restart and Remove act as the Containers page's do, so its rows show them in progress.
  const { mutate: act } = useContainerAction();
  const { mutate: removeContainer } = useRemove("container");
  // What was run from here before, read once each time the palette opens.
  const [recent] = useState(readRecent);
  // The lists the sidebar keeps; the palette reads them as they are and never asks the engine.
  const containers = (active && queryClient.getQueryData<Container[]>([active.kind, "containers"])) || NO_CONTAINERS;
  const images = (active && queryClient.getQueryData<Image[]>([active.kind, "images"])) || NO_IMAGES;
  const apps = active ? queryClient.getQueryData<AppModel[]>([active.kind, "apps"]) : undefined;
  // The app whose page is open can be watched from here, as its Watch toggle would.
  const { pathname } = useLocation();
  const appName = appOnScreen(pathname);
  const app = active && appName ? apps?.find((a) => a.name === appName) : undefined;
  const watch = watchCommand(app, active && app ? queryClient.getQueryData<WatchStatus[]>([active.kind, "watch"])?.find((s) => s.app === app.name) : null);
  const [watchOn, watchLabel] = [watch?.on, watch?.label];
  // Quayside's own list, read once per engine; it never reaches the engine.
  const templates = useQuery({ queryKey: catalogKey(active?.kind ?? "docker"), queryFn: () => templatesApi.catalog(active!.kind), enabled: !!active, staleTime: Infinity }).data;
  // Pages and commands Quayside extensions add, while they're on.
  const extensions = useQuaysideExtensions().data;
  // Quayside's cluster as a page or Quayside's own changes left it, for Start Quayside's Cluster. Only
  // when nothing has read it this session does opening the palette read it, once.
  const cluster = useKubeClusterOnce();
  const startCluster = useStartCluster();
  const liveUpdatesPaused = useLiveUpdatesPaused();

  const sections = useMemo((): { all: Section[]; opens: Command[] } => {
    const cleanWords = words(t("palette.keywords.cleanup", "clean, clean up, delete, free up space, disk"), ...CLI.clean);
    const go: Command[] = [
      { id: "go-containers", label: t("palette.go.containers", "Go to Containers"), icon: Boxes, hint: "Ctrl+1", run: () => navigate("/containers") },
      { id: "go-images", label: t("palette.go.images", "Go to Images"), icon: Layers, hint: "Ctrl+2", run: () => navigate("/images") },
      { id: "go-apps", label: t("palette.go.apps", "Go to Apps"), icon: Blocks, run: () => navigate("/apps") },
      { id: "go-explore", label: t("palette.go.explore", "Explore Registries"), icon: Telescope, run: () => navigate("/explore") },
      { id: "go-templates", label: t("palette.go.templates", "Go to Templates"), icon: LayoutTemplate, run: () => navigate("/templates") },
      ...(isOn(features, "local-models") ? [{ id: "go-models", label: t("palette.go.models", "Go to Models"), icon: BrainCircuit, run: () => navigate("/models") }] : []),
      { id: "go-tests", label: t("palette.go.tests", "Go to Tests"), icon: TestTubeDiagonal, run: () => navigate("/tests") },
      { id: "go-deploy", label: t("palette.go.deploy", "Deploy with Aspire"), icon: Rocket, run: () => navigate("/deploy") },
      { id: "go-security", label: t("palette.go.security", "Go to Security"), icon: ShieldCheck, run: () => navigate("/security") },
      { id: "go-kubernetes", label: t("palette.go.kubernetes", "Browse Kubernetes"), icon: ShipWheel, run: () => navigate("/kubernetes") },
      { id: "go-sandboxes", label: t("palette.go.sandboxes", "Go to Sandboxes"), icon: Box, run: () => navigate("/sandboxes") },
      { id: "go-extensions", label: t("palette.go.extensions", "Go to Extensions"), icon: Puzzle, run: () => navigate("/extensions") },
      { id: "go-builds", label: t("palette.go.builds", "Go to Builds"), icon: Hammer, run: () => navigate("/builds") },
      { id: "go-volumes", label: t("palette.go.volumes", "Go to Volumes"), icon: HardDrive, hint: "Ctrl+3", run: () => navigate("/volumes") },
      { id: "go-networks", label: t("palette.go.networks", "Go to Networks"), icon: Network, hint: "Ctrl+4", run: () => navigate("/networks") },
      { id: "go-ports", label: t("palette.go.ports", "Go to Ports"), icon: EthernetPort, run: () => navigate("/ports") },
      // The Devices page, while its Labs flag is on.
      ...(isOn(features, "usb-devices") ? [{ id: "go-devices", label: t("palette.go.devices", "Go to Devices"), icon: Usb, run: () => navigate("/devices") }] : []),
      ...(active?.kind === "podman"
        ? [
            { id: "go-pods", label: t("palette.go.pods", "Go to Pods"), icon: Group, run: () => navigate("/pods") },
            { id: "go-secrets", label: t("palette.go.secrets", "Go to Secrets"), icon: KeyRound, run: () => navigate("/pods?tab=secrets") },
            { id: "go-units", label: t("palette.go.units", "Go to systemd Units"), icon: ServerCog, run: () => navigate("/pods?tab=units") },
          ]
        : []),
      { id: "go-storage", label: t("palette.go.storage", "Go to Storage"), icon: Database, hint: "Ctrl+5", keywords: words(t("palette.keywords.storage", "disk, space, free up space, clean up")), run: () => navigate("/storage") },
      { id: "go-engines", label: t("palette.go.engines", "Go to Engines"), icon: Gauge, run: () => navigate("/engines") },
      ...(isOn(features, "linux-machines") ? [{ id: "go-machines", label: t("palette.go.machines", "Go to Machines"), icon: Server, run: () => navigate("/machines") }] : []),
      // Windows containers' setup page, while its Labs flag is on.
      ...(isOn(features, "windows-containers") ? [{ id: "go-windows-containers", label: t("palette.go.windowsContainers", "Go to Windows Containers"), icon: ContainerIcon, run: () => navigate("/windows-containers") }] : []),
      { id: "go-ai", label: t("palette.go.ai", "Go to AI"), icon: Sparkles, hint: "Ctrl+I", run: () => navigate("/ai") },
      { id: "go-diagnostics", label: t("palette.go.diagnostics", "Open Diagnostics"), icon: Stethoscope, run: () => navigate("/diagnostics") },
      { id: "go-compatibility", label: t("palette.go.compatibility", "Open Engine Compatibility"), icon: ListChecks, run: () => navigate("/compatibility") },
      { id: "go-settings", label: t("palette.go.settings", "Open Settings"), icon: Settings, hint: "Ctrl+,", keywords: words(t("palette.keywords.settings", "preferences, options")), run: () => navigate("/settings") },
      { id: "go-labs", label: t("palette.go.labs", "Open Labs"), icon: FlaskConical, keywords: words(t("palette.keywords.labs", "experimental, preview, features, flags")), run: () => navigate("/settings?section=labs") },
      { id: "move", label: t("palette.go.move", "Move to Another Engine…"), icon: Truck, run: () => navigate("/move") },
      { id: "about", label: t("palette.go.about", "About Quayside"), icon: Info, run: () => navigate("/settings?section=about") },
      {
        id: "updates",
        label:
          updates.status === "ready"
            ? t("palette.updates.restart", "Restart to Update")
            : updates.status === "available"
              ? t("palette.updates.available", "Update to {{version}}", { version: updates.info?.version ?? "" })
              : t("palette.updates.check", "Check for Updates"),
        icon: RefreshCw,
        run: () => (updates.status === "available" || updates.status === "ready" ? updates.setDialogOpen(true) : void updates.check(true)),
      },
    ];
    const actions: Command[] = [
      ...(active && app && watchLabel
        ? [{ id: "watch-toggle", label: watchLabel, icon: watchOn ? Eye : EyeOff, run: () => void setWatching(active.kind, app, !!watchOn, { notify, queryClient }) }]
        : []),
      ...(app?.provider === "compose" && app.file ? [{ id: "app-kubernetes", label: t("palette.actions.kubernetes", "Preview {{app}} for Kubernetes…", { app: app.name }), icon: ShipWheel, run: () => navigate(convertHref(app.name)) }] : []),
      ...(active && aiOn ? [{ id: "ask-open", label: t("palette.actions.ask", "Ask Quayside…"), icon: Sparkles, hint: "Ctrl+J", run: openAsk }] : []),
      ...(active
        ? [
            { id: "run", label: t("palette.actions.run", "Run a Container…"), icon: Play, keywords: words(t("palette.keywords.run", "start, new, launch, create"), CLI.run), run: () => openRun() },
            { id: "pull", label: t("palette.actions.pull", "Pull an Image…"), icon: Download, hint: "Ctrl+Shift+D", keywords: words(t("palette.keywords.pull", "download, fetch, get"), CLI.pull), run: () => openPull() },
          ]
        : []),
      ...(isOn(features, "local-models") ? [{ id: "pull-model", label: t("palette.actions.pullModel", "Pull a Model…"), icon: BrainCircuit, run: () => navigate("/models?pull=1") }] : []),
      ...(active ? [{ id: "build", label: t("palette.actions.build", "Build an Image…"), icon: Hammer, keywords: CLI.build, run: () => openBuild() }] : []),
      {
        id: "check-dockerfile",
        label: t("palette.actions.checkDockerfile", "Check a Dockerfile…"),
        icon: FileCode,
        run: () =>
          void open({ multiple: false, title: t("palette.actions.chooseDockerfile", "Choose a Dockerfile") }).then((picked) => {
            if (typeof picked !== "string") return;
            void api.buildResolveDrop(picked).then(
              (target) => navigate(workbenchHref(target.file, target.context)),
              (e: { message: string }) => notify({ tone: "danger", title: t("palette.actions.notDockerfile", "That isn't a Dockerfile"), description: e.message }, "failure"),
            );
          }),
      },
      { id: "containerize", label: t("palette.actions.containerize", "Containerize a Folder…"), icon: PackageOpen, run: () => void chooseFolderToContainerize().then((picked) => picked && navigate(containerizeHref(picked))) },
      {
        id: "new-dockerfile",
        label: t("palette.actions.newDockerfile", "New Dockerfile…"),
        icon: FilePlus,
        keywords: words(t("palette.keywords.newDockerfile", "create, add, write, starter, template"), ...CLI.newDockerfile),
        run: () => navigate("/builds?new=1"),
      },
      ...(active ? [{ id: "sign-in", label: t("palette.actions.signIn", "Sign In to a Registry…"), icon: KeyRound, keywords: [CLI.login], run: () => openSignIn() }] : []),
      ...(active ? [{ id: "trace", label: t("palette.actions.trace", "Trace a Request…"), icon: Route, run: () => navigate("/networks?trace=1") }] : []),
      ...(active ? [{ id: "network-doctor", label: t("palette.actions.networkDoctor", "Run Network Doctor…"), icon: Stethoscope, run: () => navigate("/diagnostics?tab=network") }] : []),
      ...(active ? [{ id: "create-network", label: t("palette.actions.createNetwork", "Create a Network…"), icon: Network, run: () => navigate("/networks?create=1") }] : []),
      ...(active ? [{ id: "check-port", label: t("palette.actions.checkPort", "Check a Port…"), icon: ScanSearch, run: () => navigate("/ports?check=1") }] : []),
      // Each cleanup opens the confirmation the page that owns it shows, saying what goes.
      ...(active
        ? [
            { id: "cleanup-containers", label: t("palette.cleanup.containers", "Remove Stopped Containers…"), icon: Eraser, keywords: cleanWords, run: () => navigate("/storage?cleanup=containers") },
            { id: "cleanup-images", label: t("palette.cleanup.images", "Remove Unused Images…"), icon: Eraser, keywords: [...cleanWords, CLI.rmi], run: () => navigate("/storage?cleanup=images") },
            { id: "cleanup-volumes", label: t("palette.cleanup.volumes", "Remove Unused Volumes…"), icon: Eraser, keywords: cleanWords, run: () => navigate("/storage?cleanup=volumes") },
            { id: "cleanup-networks", label: t("palette.cleanup.networks", "Remove Unused Networks…"), icon: Eraser, keywords: cleanWords, run: () => navigate("/networks?cleanup=unused") },
          ]
        : []),
      ...(supportOf(activeInfo, "builds.cache")?.support === "available"
        ? [{ id: "cleanup-build-cache", label: t("palette.cleanup.buildCache", "Clear Build Cache…"), icon: Eraser, keywords: [...cleanWords, ...CLI.cache], run: () => navigate("/storage?cleanup=buildCache") }]
        : []),
      ...(active?.kind === "podman"
        ? [
            { id: "create-pod", label: t("palette.actions.createPod", "Create a Pod…"), icon: Group, run: () => openPodmanDialog({ kind: "createPod" }) },
            { id: "play-kube", label: t("palette.actions.playKube", "Play Kubernetes YAML…"), icon: FileCode, run: () => openPodmanDialog({ kind: "play" }) },
            { id: "new-secret", label: t("palette.actions.newSecret", "New Secret…"), icon: KeyRound, run: () => openPodmanDialog({ kind: "secret" }) },
            { id: "new-unit", label: t("palette.actions.newUnit", "Run a Container as a systemd Service…"), icon: ServerCog, run: () => openPodmanDialog({ kind: "quadlet" }) },
          ]
        : []),
      { id: "activity", label: t("palette.actions.activity", "Show Activity"), icon: Bell, hint: "Ctrl+Shift+A", run: () => setActivityOpen(true) },
      {
        id: "live-updates",
        label: liveUpdatesPaused ? t("palette.liveUpdates.resume", "Resume Live Updates") : t("palette.liveUpdates.pause", "Pause Live Updates"),
        icon: liveUpdatesPaused ? Play : Pause,
        run: () => setLiveUpdatesPaused(!liveUpdatesPaused),
      },
      ...(cluster && canStart(cluster) ? [{ id: "kube-cluster-start", label: t("palette.kubeCluster.start", "Start Quayside's Cluster"), icon: ShipWheel, run: startCluster }] : []),
      ...(isOn(features, "linux-machines") ? [{ id: "new-machine", label: t("palette.actions.newMachine", "New Linux Machine…"), icon: Server, run: () => navigate("/machines?create=1") }] : []),
      { id: "sidebar", label: sidebarRail ? t("palette.actions.expandSidebar", "Expand Sidebar") : t("palette.actions.collapseSidebar", "Collapse Sidebar"), icon: PanelLeft, hint: "Ctrl+B", run: toggleSidebar },
      ...engines
        .filter((e) => (!!active?.remote || e.kind !== active?.kind) && e.state.kind === "ready")
        .map((e) => ({
          id: `engine-${e.kind}`,
          label: t("palette.actions.switchTo", "Switch to {{engine}}", { engine: e.displayName }),
          icon: Monitor,
          run: () =>
            void askBeforeSwitch(e.kind)
              .then(async (go) => {
                if (go) await select(e.kind);
              })
              .catch((err: { message: string }) => notify({ tone: "danger", title: t("palette.actions.switchFailed", "Couldn't switch to {{engine}}", { engine: e.displayName }), description: err.message }, "failure")),
        })),
      ...remotes
        .filter((r) => r.id !== active?.remote?.id)
        .map((r) => ({
          id: `remote-${r.id}`,
          label: t("palette.actions.switchTo", "Switch to {{engine}}", { engine: r.name }),
          icon: Server,
          hint: r.label,
          run: () =>
            void askBeforeSwitch({ remote: r.id, name: r.name })
              .then(async (go) => {
                if (go) await selectRemote(r.id);
              })
              .catch((err: { message: string; detail?: string | null }) =>
                notify({ tone: "danger", title: t("palette.actions.switchFailed", "Couldn't switch to {{engine}}", { engine: r.name }), description: err.detail ?? err.message }, "failure"),
              ),
        })),
      { id: "remote-add", label: t("palette.actions.addRemote", "Add a Remote Engine…"), icon: Server, run: () => openAddRemote() },
      ...(themeLocked
        ? []
        : [
            { id: "theme-light", label: t("palette.actions.themeLight", "Use Light Theme"), icon: Sun, run: () => update({ theme: "light" }) },
            { id: "theme-dark", label: t("palette.actions.themeDark", "Use Dark Theme"), icon: Moon, run: () => update({ theme: "dark" }) },
            { id: "theme-system", label: t("palette.actions.themeSystem", "Match {{os}} Theme", { os: osName }), icon: Monitor, run: () => update({ theme: "system" }) },
          ]),
    ];
    // Turn On sends a flag that's never been on to Labs first, so its card says what it changes.
    const labsWord = t("palette.sections.labs", "Labs");
    const labs: Command[] = featureCommands(features).map((c) => ({
      id: `labs-${c.id}`,
      label: c.label,
      icon: FlaskConical,
      keywords: [labsWord],
      run: () =>
        c.asks
          ? navigate(`/settings?section=labs&confirm=${c.id}`)
          : void featuresApi.set(c.id, c.on).then(
              (view) => {
                queryClient.setQueryData(FEATURES_KEY, view);
                notify(
                  {
                    tone: "ok",
                    title: c.on ? t("palette.labs.on", "{{feature}} is on", { feature: c.title }) : t("palette.labs.off", "{{feature}} is off", { feature: c.title }),
                    action: !c.on && KEEPS_AFTER_OFF.includes(c.id) ? { label: t("palette.labs.reviewKept", "Review What It Kept"), href: `/settings?section=labs&kept=${c.id}` } : undefined,
                  },
                  "info",
                );
              },
              (err: EngineErrorPayload) =>
                notify(
                  {
                    tone: "danger",
                    title: c.on ? t("palette.labs.turnOnFailed", "Couldn't turn on {{feature}}", { feature: c.title }) : t("palette.labs.turnOffFailed", "Couldn't turn off {{feature}}", { feature: c.title }),
                    description: err.message,
                  },
                  "failure",
                ),
            ),
    }));
    // Running ones first, then the newest: the order they show in with nothing typed.
    const ordered = [...containers].sort((a, b) => Number(isActive(b)) - Number(isActive(a)) || (b.createdAt ?? 0) - (a.createdAt ?? 0));
    const opens: Command[] = ordered.map((c) => ({
      id: `open-${c.id}`,
      label: t("palette.containers.open", "Open {{name}}", { name: c.name }),
      icon: Boxes,
      hint: c.image,
      // Its image finds it too: "nginx" finds the containers that run nginx.
      keywords: [c.image],
      run: () => navigate(`/containers/${encodeURIComponent(c.id)}`),
    }));
    const containerCommands: Command[] = ordered.flatMap((c, i) => {
      const running = c.state === "running";
      const page = `/containers/${encodeURIComponent(c.id)}`;
      return [
        opens[i],
        {
          id: `toggle-${c.id}`,
          label: running ? t("palette.containers.stop", "Stop {{name}}", { name: c.name }) : t("palette.containers.start", "Start {{name}}", { name: c.name }),
          icon: running ? StopIcon : PlayIcon,
          run: () => {
            if (!active) return;
            api
              .containerAction(active.kind, c.id, running ? "stop" : "start")
              .then(() => queryClient.invalidateQueries({ queryKey: [active.kind, "containers"] }))
              .catch((err: { message: string }) =>
                notify(
                  {
                    tone: "danger",
                    title: running ? t("palette.containers.stopFailed", "Couldn't stop {{name}}", { name: c.name }) : t("palette.containers.startFailed", "Couldn't start {{name}}", { name: c.name }),
                    description: err.message,
                  },
                  "failure",
                ),
              );
          },
        },
        { id: `logs-${c.id}`, label: t("palette.containers.logs", "View Logs of {{name}}", { name: c.name }), icon: ScrollText, keywords: [CLI.logs], run: () => navigate(`${page}?tab=logs`) },
        ...(isActive(c) ? [{ id: `restart-${c.id}`, label: t("palette.containers.restart", "Restart {{name}}", { name: c.name }), icon: RotateCw, run: () => act({ id: c.id, name: c.name, action: "restart" }) }] : []),
        ...(running ? [{ id: `debug-${c.id}`, label: t("palette.containers.debug", "Open Debug Shell in {{name}}", { name: c.name }), icon: Bug, run: () => navigate(`${page}?tab=terminal&debug=1`) }] : []),
        {
          id: `remove-${c.id}`,
          label: t("palette.containers.remove", "Remove {{name}}…", { name: c.name }),
          icon: Trash,
          keywords: [CLI.rm],
          // The same confirmation as the container's row menu on the Containers page.
          run: () => {
            const live = isActive(c);
            void confirm({
              title: t("containers.containerCommands.removeTitle", "Remove {{name}}?", { name: c.name }),
              body: live
                ? t("containers.containerCommands.runningQuaysideStopsDeletes", "It's running. Quayside stops it, then deletes the container and its writable layer. Named volumes and the image are kept.")
                : t("containers.containerCommands.containerWritableLayerDeleted", "The container and its writable layer are deleted. Named volumes and the image are kept."),
              confirmLabel: live ? t("containers.containerCommands.stopRemove", "Stop and Remove") : t("containers.containerCommands.removeContainer", "Remove Container"),
            }).then((ok) => ok && removeContainer({ id: c.id, name: c.name, force: live }));
          },
        },
      ];
    });
    // Each image here, newest first, straight into the Run dialog.
    const imageCommands: Command[] = active
      ? localImages(images).map((i) => ({
          id: `run-image-${i.reference}`,
          label: t("palette.images.run", "Run {{image}}…", { image: i.reference }),
          icon: PlayIcon,
          hint: i.sizeBytes != null ? formatBytes(i.sizeBytes) : undefined,
          run: () => openRun(i.reference),
        }))
      : [];
    // The apps the Apps page listed, or, before it has, the Compose projects the containers belong to.
    const appNames = apps
      ? [...apps].sort((a, b) => (b.openedMs ?? 0) - (a.openedMs ?? 0) || a.name.localeCompare(b.name)).map((a) => a.name)
      : [...new Set(ordered.map((c) => c.composeProject).filter((p): p is string => !!p))];
    const appCommands: Command[] = appNames.map((name) => ({
      id: `app-${name}`,
      label: t("palette.apps.open", "Open {{app}}", { app: name }),
      icon: Blocks,
      run: () => navigate(`/apps/${encodeURIComponent(name)}`),
    }));
    // What AI can look into right now: assists on screen, then the latest failed jobs.
    const requests: AssistRequest[] = aiOn
      ? [
          ...onScreen,
          ...failed.map((j) => ({ label: t("ai.assist.diagnose", "Diagnose"), subject: j.title, input: () => ({ assist: "failure" as const, engine: j.engine, job: jobFacts(j) }) })),
        ]
      : [];
    const seen = new Set<string>();
    const explain: Command[] = requests
      .filter((r) => {
        const key = `${r.label}\u0000${r.subject}`;
        return !seen.has(key) && (seen.add(key), true);
      })
      .slice(0, 8)
      .map((r, i) => ({ id: `explain-${i}`, label: t("palette.ai.label", "{{assist}}: {{subject}}", { assist: r.label, subject: r.subject }), icon: Sparkles, run: () => openAssist(r) }));
    const templatesWord = t("palette.sections.templates", "Templates");
    const templateCommands: Command[] = active
      ? (templates?.templates ?? [])
          .filter((template) => template.support === "available")
          .map((template) => ({
            id: `template-${template.id}`,
            label: t("palette.templates.launch", "Launch {{name}}…", { name: template.name }),
            icon: LayoutTemplate,
            hint: templates?.categories.find((c) => c.id === template.category)?.name,
            keywords: [templatesWord],
            run: () => navigate(`/templates?template=${encodeURIComponent(template.id)}`),
          }))
      : [];
    const extensionItems: Command[] = [
      ...pagesOf(extensions).map((e) => ({
        id: `ext-page-${e.ext.manifest.id}-${e.page.id}`,
        label: t("palette.extensions.openPage", "Open {{page}}", { page: e.page.title }),
        icon: Puzzle,
        hint: e.ext.manifest.name,
        run: () => navigate(e.href),
      })),
      ...commandsOf(extensions).map((c) => ({
        id: `ext-command-${c.ext.manifest.id}-${c.command.id}`,
        label: c.command.title,
        icon: Puzzle,
        hint: c.ext.manifest.name,
        run: () => runExtensionCommand(c.ext.manifest.id, c.command.id),
      })),
    ];
    return {
      all: [
        ...(explain.length ? [{ id: "explain", title: t("palette.sections.ai", "AI"), items: explain }] : []),
        { id: "go", title: t("palette.sections.go", "Go to"), items: go },
        { id: "actions", title: t("palette.sections.actions", "Actions"), items: actions },
        ...(extensionItems.length ? [{ id: "extensions", title: t("palette.extensions.title", "Extensions"), items: extensionItems }] : []),
        ...(labs.length ? [{ id: "labs", title: labsWord, items: labs }] : []),
        ...(templateCommands.length ? [{ id: "templates", title: templatesWord, items: templateCommands }] : []),
        ...(containerCommands.length ? [{ id: "containers", title: t("palette.sections.containers", "Containers"), items: containerCommands }] : []),
        ...(imageCommands.length ? [{ id: "images", title: t("palette.sections.images", "Images"), items: imageCommands }] : []),
        ...(appCommands.length ? [{ id: "apps", title: t("palette.sections.apps", "Apps"), items: appCommands }] : []),
      ],
      opens,
    };
  }, [act, active, activeInfo, aiOn, app, apps, askBeforeSwitch, cluster, confirm, containers, engines, extensions, features, images, liveUpdatesPaused, navigate, notify, onScreen, openPull, openRun, queryClient, remotes, removeContainer, select, selectRemote, setActivityOpen, sidebarRail, startCluster, t, templates, themeLocked, toggleSidebar, openSignIn, openBuild, update, updates, watchLabel, watchOn, failed]);

  // Rename, Duplicate, Commit and Export: for the container whose page is open, and for every
  // container once something is typed. Built apart from the rest, so typing doesn't rebuild those.
  // `t` is a dependency because paletteOps' labels are in the window's language.
  const typedAny = query.trim() !== "";
  const containerOps = useMemo(() => {
    const onScreenId = containerOnScreen(pathname);
    const items: Command[] = paletteOps(containers, onScreenId, typedAny, activeInfo).map(({ op, container, label }) => ({
      id: `op-${op}-${container.id}`,
      label,
      icon: OP_ICONS[op],
      run: () => openContainerOp(op, container),
    }));
    const here = typedAny ? undefined : containers.find((c) => c.id === onScreenId || c.name === onScreenId || (!!onScreenId && c.id.startsWith(onScreenId)));
    return { items, onScreen: here?.name ?? null };
  }, [activeInfo, containers, pathname, typedAny, t]);

  const shown = useMemo(() => {
    const all = withContainerOps(sections.all, containerOps.items, containerOps.onScreen);
    const text = query.trim();
    let listed: Section[];
    if (text) {
      // Commands first, then what matches among containers, images, apps, Labs switches and templates, each kept short.
      listed = filterSections(arrange(all, true), text, contains, startsWith).map((s) => firstOf(s, MOST_MATCHES));
    } else {
      // Nothing typed: recent commands, then a few of each: containers (to open), images (to run) and apps.
      const again = recentCommands(recent, all);
      listed = arrange(
        [
          ...(again.length ? [{ id: "recent", title: t("palette.sections.recent", "Recent"), items: again }] : []),
          ...all.map((s) =>
            s.id === "containers" ? firstOf({ ...s, items: sections.opens }, FIRST_CONTAINERS) : s.id === "images" ? firstOf(s, FIRST_IMAGES) : s.id === "apps" ? firstOf(s, FIRST_APPS) : s,
          ),
        ],
        false,
      );
    }
    // What's typed can be looked for on every engine at once, on the Engines page.
    const find: Section[] = text
      ? [{ id: "find-engines", title: t("palette.find.title", "Every engine"), items: [{ id: "find-on-engines", label: t("palette.find.label", "Find on Every Engine: {{text}}", { text }), icon: Gauge, run: () => navigate(`/engines?q=${encodeURIComponent(text)}`) }] }]
      : [];
    return withAsk([...listed, ...find], query, aiOn, (q): Command => ({
      id: "ask-quayside",
      label: t("palette.ask.label", "Ask Quayside: {{question}}", { question: q }),
      icon: Sparkles,
      run: () => askQuestion(q),
    }));
  }, [sections, containerOps, query, contains, startsWith, aiOn, t, navigate, recent]);
  const byId = useMemo(() => new Map(shown.flatMap((s) => s.items).map((c) => [c.id, c])), [shown]);

  return (
    <Autocomplete inputValue={typed} onInputChange={setTyped}>
      <SearchField aria-label={t("palette.search.label", "Search commands")} className="palette-search" autoFocus>
        <Search size={18} className="subtle" aria-hidden="true" />
        <Input className="input" placeholder={t("palette.search.placeholder", "Type a command or container name…")} spellCheck={false} autoComplete="off" />
      </SearchField>
      <Menu
        className="palette-list"
        aria-label={t("palette.list.label", "Commands")}
        items={shown}
        renderEmptyState={() => (
          <NoResults
            what="commands"
            fact={
              query.trim() ? (
                <T id="palette.noResults.query" message="No commands match “{{query}}”." values={{ query: <span className="no-results-query">{query.trim()}</span> }} />
              ) : (
                t("palette.noResults.filters", "No commands match these filters.")
              )
            }
            query={query}
            compact
          />
        )}
        onAction={(key) => {
          const command = byId.get(String(key));
          close();
          if (command) rememberRecent(command.source ?? command.id);
          command?.run();
        }}
      >
        {(section) => (
          <MenuSection id={section.id}>
            <Header className="palette-section-title">{section.title}</Header>
            <Collection items={section.items}>
              {(item) => (
                <MenuItem id={item.id} className="menu-item" textValue={item.label}>
                  <item.icon size={16} aria-hidden="true" />
                  <span className="menu-item-label truncate">{item.label}</span>
                  {item.hint && (
                    <span className="menu-item-hint truncate" style={{ maxWidth: "40%" }}>
                      {shortcutText(item.hint)}
                    </span>
                  )}
                </MenuItem>
              )}
            </Collection>
          </MenuSection>
        )}
      </Menu>
    </Autocomplete>
  );
}

