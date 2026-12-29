import { ServiceGraph } from "../components/Graphs";
import { AppModels } from "../components/models/AppModels";
import { Logs } from "../components/LogViewer";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { open } from "@tauri-apps/plugin-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { Rocket,
  Blocks,
  Bookmark,
  Check,
  Copy,
  ChevronRight,
  Download,
  LoaderCircle,
  Ellipsis,
  ExternalLink,
  FileStack,
  FileText,
  FolderCode,
  FolderGit2,
  FolderOpen,
  Hammer,
  HardDrive,
  Layers,
  MonitorDown,
  Network as NetworkIcon,
  PackageOpen,
  RefreshCw,
  RotateCw,
  ShipWheel,
  SquareCode,
  SquareTerminal,
  Trash,
  TriangleExclamationPoint,
} from "lucide-react";
import { useMemo, useState, lazy, Suspense } from "react";
import { Button as AriaButton, Breadcrumb, Breadcrumbs, Cell, Link, Menu, MenuItem, MenuTrigger, Popover, Row, Tab, Table, TableBody, TableHeader, TabList, TabPanel, Tabs, type Key } from "react-aria-components";
import { useNavigate, useParams, useSearchParams } from "react-router";
import { ContainerArt } from "../components/art";
import { ChecksPanel, preflightKey, PreflightProblems, problemsIn, usePreflight } from "../components/AppChecks";
import { PortabilityChips, PortabilityPanel } from "../components/Portability";
import { AppNotesPanel, useAppNoteCount } from "../components/AppNotes";
import { Collapsible, FocusToggle, useDetailFocus } from "../components/DetailFocus";
import { CopyButton, DetailHeader, Fact, Facts, MetaItem } from "../components/DetailLayout";
import { CodeView } from "../components/FilePreview";
import { ListStates } from "../components/ListStates";
import { MountsPanel } from "../components/Mounts";
import { AppNetworkPanel } from "../components/NetDiag";
import { Lamp, openPort, Ports, type LampSpec } from "../components/status";
import { browserUrl, savedBrowserPorts } from "../lib/endpoints";
import { useWatchStatus, WatchPanel, WatchToggle } from "../components/Watch";
import { ActionMenu, Banner, Button, ButtonGroup, EmptyState, IconButton, PlayIcon, SearchFilter, SkeletonRows, StopIcon } from "../components/ui";
import { RefreshButton } from "../components/RefreshButton";
import { api, type AppAction, type AppContainer, type AppModel, type ComposeProject, type Preflight } from "../lib/api";
import { allRunning, appContainers, appLamp, ROLE_LABEL, roleNote, serviceLamp } from "../lib/apps";
import { useActivity } from "../lib/activity";
import { useFileDrop } from "../lib/drop";
import { useActiveKind, useEngine } from "../lib/engine";
import { useT } from "../lib/i18n";
import { AppForward, type AppPorts } from "../components/RemotePorts";
import { useConfirmedMissing } from "../lib/queries";
import { useAssist } from "../components/ai/Assist";
import { chooseFolderToContainerize, containerizeHref } from "../lib/containerize";
import { convertHref } from "../lib/convert";
import { pluralize } from "../lib/format";
import { matches, SortableColumn, sortBy, useListState, TableFrame } from "../lib/list";
import { useUi } from "../lib/ui";
import { hasWatchRules, watchLamp } from "../lib/watch";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";
import { PageHeading } from "../components/PageHeading";
import { InsightMark } from "../components/InsightMark";
import { topInsightFor, useInsights } from "../lib/insights";
import { KubeControls, KubeNotices } from "../components/Kube";
import { AppSavePointDialog } from "../components/SavePoints";
import { canRestart, kubeHref, objectName, useKubeApps, useKubeJob, useKubeStatus } from "../lib/kube";
import { useFeature } from "../lib/features";
import { useExtensionTabs } from "../lib/quaysideExtensions";
import { ExtensionTabLabel, ExtensionTabPanel, extensionTabName } from "../components/extensions/Tabs";
import { DevChip } from "../components/DevContainerParts";
import { busyLamp, devHref, devLamp, isDevContainer, sourceSummary, useDevActions, useDevContainers, useDevRuns, type DevContainerApp } from "../lib/devcontainers";
import { bayApps } from "../lib/stacks";
import { CheckoutLine, StackBanners, StackLine, stackPortsFact, useStackActions, WorktreeChip, worktreeFact } from "../components/Stacks";

// Loaded on first open, so the startup bundle pays nothing for the change timeline.
const TimelinePanel = lazy(() => import("../components/Timeline").then((m) => ({ default: m.TimelinePanel })));

const APP_COLUMNS: (ColumnSpec & { id: string; label: string; className: string })[] = [
  { id: "name", label: "App", className: "", min: 160, max: 360, grow: 1 },
  { id: "status", label: "Status", className: "col-status", min: 96, max: 200, keep: true },
  { id: "services", label: "Services", className: "", min: 140, max: 480, grow: 1, hide: 1 },
  { id: "actions", label: "Actions", className: "col-actions-wide", fixed: true },
];

const SERVICE_COLUMNS: (ColumnSpec & { id: string; label: string; className: string })[] = [
  { id: "name", label: "Service", className: "", min: 120, max: 280, grow: 1 },
  { id: "status", label: "Status", className: "col-status", min: 96, max: 200, keep: true },
  { id: "image", label: "Image", className: "", min: 120, max: 360, grow: 1, hide: 2 },
  { id: "ports", label: "Ports", className: "col-ports", min: 96, max: 260, hide: 1, keep: true },
];

/** Compose files `aspire publish` wrote land in an aspire-output folder. */
const isAspireOutput = (file: string | null | undefined) => !!file && /[\\/]aspire-output[\\/]/i.test(file);

function useApps() {
  const engine = useActiveKind();
  // Container events refresh apps; the slow poll only catches what the engine doesn't report.
  return useQuery({ queryKey: [engine, "apps"], queryFn: () => api.apps(engine), refetchInterval: 30_000, staleTime: 5_000 });
}

const VERBS: Record<AppAction, [string, string]> = {
  up: ["Start", "Started"],
  start: ["Start", "Started"],
  stop: ["Stop", "Stopped"],
  restart: ["Restart", "Restarted"],
  down: ["Remove", "Removed"],
  pull: ["Pull images for", "Pulled images for"],
  build: ["Build", "Built"],
};

/** App actions run as Activity jobs, so their output streams and they can be cancelled. */
export function useAppActions() {
  const engine = useActiveKind();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const { runTask, notify, jobs } = useActivity();
  const { confirm } = useUi();
  const [checking, setChecking] = useState<string | null>(null);

  const start = (app: Pick<AppModel, "name" | "file">, action: AppAction, removeVolumes = false) => {
    const [verb, done] = VERBS[action];
    runTask(engine, `${verb} ${app.name}`, (id, onOutput) => api.appJob(engine, { action, name: app.name, file: app.file, removeVolumes }, id, onOutput), {
      title: `${done} ${app.name}`,
      action: action === "down" ? undefined : { label: "View App", href: `/apps/${encodeURIComponent(app.name)}` },
      invalidate: ["apps", "containers", "networks", "volumes", "images", "preflight", "mounts"],
    });
  };

  /** Starting from a compose file runs preflight first; problems ask before going ahead, warnings don't. */
  const run = async (app: Pick<AppModel, "name" | "file">, action: AppAction, removeVolumes = false) => {
    if (action !== "up" || !app.file) return start(app, action, removeVolumes);
    setChecking(app.name);
    let report: Preflight | null = null;
    try {
      report = await api.appPreflight(engine, app.file);
      queryClient.setQueryData(preflightKey(engine, app.file), report);
    } catch {
      // A failed check shouldn't stand between you and your app; Up reports real errors itself.
    } finally {
      setChecking(null);
    }
    const problems = problemsIn(report?.findings);
    if (report && problems.length > 0) {
      const ok = await confirm({
        title: `${app.name} has ${pluralize(problems.length, "problem")} to fix first`,
        body: <PreflightProblems name={app.name} findings={report.findings} />,
        confirmLabel: "Start Anyway",
      });
      if (!ok) return;
    }
    start(app, action, removeVolumes);
  };

  /** The action running on an app right now, if any; its last line says what it's doing. */
  const busy = (name: string) => {
    if (checking === name) return { title: `Checking ${name}`, step: null };
    const job = jobs.find((j) => j.kind === "task" && j.status === "running" && j.engine === engine && Object.values(VERBS).some(([verb]) => j.title === `${verb} ${name}`));
    if (!job) return null;
    const last = job.output.at(-1);
    return { title: job.title, step: last?.replace(" | ", ": ") ?? null };
  };

  /** Opens a compose file, or a folder with one. Returns why it couldn't, or null once it's open (or the picker was cancelled). */
  const openFile = async (path?: string, quiet = false): Promise<string | null> => {
    const picked =
      path ??
      (await open({ title: "Open a compose file", filters: [{ name: "Compose file", extensions: ["yaml", "yml"] }] }).then((p) => (typeof p === "string" ? p : null)));
    if (!picked) return null;
    try {
      const project = await api.appOpen(engine, picked);
      void queryClient.invalidateQueries({ queryKey: [engine, "apps"] });
      navigate(`/apps/${encodeURIComponent(project.name)}`);
      return null;
    } catch (e) {
      const why = (e as { message: string }).message;
      if (!quiet) notify({ tone: "danger", title: "Quayside can't open that as an app", description: why }, "failure");
      return why;
    }
  };

  const remove = async (app: Pick<AppModel, "name" | "file">, withVolumes = false) => {
    const ok = await confirm({
      title: withVolumes ? `Remove ${app.name} and its data?` : `Remove ${app.name}?`,
      body: withVolumes
        ? "Its containers, networks and volumes are deleted, including any data in those volumes. Images and the compose file stay. This can't be undone."
        : "Its containers and networks are deleted. Volumes keep their data, and starting the app again recreates everything else.",
      confirmLabel: withVolumes ? "Remove App and Data" : "Remove App",
    });
    if (ok) start(app, "down", withVolumes);
  };

  const forget = async (app: AppModel) => {
    try {
      await api.appForget(engine, app.name);
      void queryClient.invalidateQueries({ queryKey: [engine, "apps"] });
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't forget ${app.name}`, description: (e as { message: string }).message }, "failure");
    }
  };

  return { run, openFile, remove, forget, busy };
}

function firstWebPort(services: AppContainer[]) {
  const saved = savedBrowserPorts();
  for (const s of services) {
    if (s.state !== "running") continue;
    const url = browserUrl(s.containerName ?? s.name, s.ports, saved);
    if (url) return url;
  }
  return null;
}

/** Service names as small state dots, so a glance shows which part of an app is down. */
function ServiceDots({ services }: { services: AppContainer[] }) {
  const shown = services.slice(0, 6);
  return (
    <span className="app-services">
      {shown.map((s) => {
        const lamp = serviceLamp(s);
        const role = s.role === "main" ? "" : ` (${ROLE_LABEL[s.role].toLowerCase()})`;
        return (
          <span key={s.name} className="app-service" data-tone={lamp.tone} data-role={s.role} title={`${s.name}${role}: ${lamp.label}`} translate="no">
            <span className="app-dot" aria-hidden="true" />
            <span className="app-service-name">{s.name}</span>
            <span className="visually-hidden">
              {role}, {lamp.label}
            </span>
          </span>
        );
      })}
      {services.length > shown.length && <span className="subtle">+{services.length - shown.length}</span>}
    </span>
  );
}

/** Where an app's page is: by name for Compose, by namespace and name for Kubernetes, by key for a dev container. */
const appHref = (app: AppModel) => (isDevContainer(app) ? devHref(app) : app.kube ? kubeHref(app) : `/apps/${encodeURIComponent(app.name)}`);
const appKey = (app: AppModel) => (isDevContainer(app) ? `devcontainer:${app.devcontainer.key}` : (app.kube?.id ?? app.name));

/** A dropped path that names a dev container rather than a compose file. */
const DEV_PATH = /(?:^|[\\/])(?:\.?devcontainer\.json|\.devcontainer)[\\/]?$/i;

/** Restart and Delete for a Kubernetes app in the list, as Activity jobs. */
function useKubeListActions() {
  const kubeJob = useKubeJob();
  const { confirm } = useUi();
  const restart = (app: AppModel) => {
    const kube = app.kube!;
    const workloads = app.workloads.filter(canRestart).map((w) => ({ kind: w.kind!, name: objectName(w.name) }));
    kubeJob(kube.context, { action: "restart", namespace: kube.namespace, workloads }, `Restart ${app.name}`, `Restarted ${app.name}`, kubeHref(app));
  };
  const remove = async (app: AppModel) => {
    const kube = app.kube!;
    const ok = await confirm({
      title: `Delete ${app.name}?`,
      body: `Deletes its ${pluralize(app.workloads.length, "workload")} and ${pluralize(kube.services.length, "Service")} from ${kube.namespace} on ${kube.context}. Its claims and their data stay.`,
      confirmLabel: "Delete App",
    });
    if (!ok) return;
    const objects = [...app.workloads.map((w) => ({ kind: w.kind ?? "Pod", name: objectName(w.name) })), ...kube.services.map((s) => ({ kind: "Service", name: s.name }))];
    kubeJob(kube.context, { action: "delete", namespace: kube.namespace, objects }, `Remove ${app.name}`, `Removed ${app.name}`);
  };
  return { restart, remove };
}

type AppActions = ReturnType<typeof useAppActions>;

/**
 * One table of apps. The page shows one, or a bay per repository with stacks in it and one for the
 * rest, all on one column layout so their columns line up.
 */
function AppsTable({
  label,
  apps,
  inBay = false,
  layout,
  sort,
  onSortChange,
  actions,
  kubeActions,
  devActions,
  devRuns,
  stackActions,
  insights,
}: {
  label: string;
  apps: AppModel[];
  /** A repository's bay: the main checkout's app says its branch, the way its stacks do. */
  inBay?: boolean;
  layout: ReturnType<typeof useColumnLayout<(typeof APP_COLUMNS)[number]>>;
  sort: ReturnType<typeof useListState>["sort"];
  onSortChange: ReturnType<typeof useListState>["setSort"];
  actions: AppActions;
  kubeActions: ReturnType<typeof useKubeListActions>;
  devActions: ReturnType<typeof useDevActions>;
  devRuns: ReturnType<typeof useDevRuns>;
  stackActions: ReturnType<typeof useStackActions>;
  insights: ReturnType<typeof useInsights>["shown"];
}) {
  const navigate = useNavigate();
  const columns = layout.columns;
  return (
    <TableFrame {...layout.containerProps}>
      <Table
        aria-label={label}
        className="table apps-table"
        sortDescriptor={sort}
        onSortChange={onSortChange}
        onRowAction={(key) => {
          const app = apps.find((a) => appKey(a) === key);
          if (app) navigate(appHref(app));
        }}
      >
        <TableHeader columns={columns} dependencies={[layout.columnProps]}>
          {(col) => (
            <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className} allowsSorting={col.id !== "actions"} isRowHeader={col.id === "name"}>
              {col.id === "actions" ? <span className="visually-hidden">{col.label}</span> : col.label}
            </SortableColumn>
          )}
        </TableHeader>
        <TableBody items={apps.map((a) => ({ ...a, id: appKey(a) }))} dependencies={[columns, insights, devRuns]}>
          {(app) => {
            const dev: DevContainerApp | null = isDevContainer(app) ? app : null;
            const devRun = dev ? devRuns.find((r) => r.key === dev.devcontainer.key) : undefined;
            const devBusy = devRun?.status === "running";
            const working = dev ? null : actions.busy(app.name);
            const stack = app.stack;
            // A stack whose worktree is gone, with nothing of it running: all that's left is removing it.
            const gone = !!stack?.missing && app.running === 0;
            const lamp: LampSpec = dev
              ? (busyLamp(devRun) ?? devLamp(dev))
              : working
                ? { tone: "info", label: `${working.title.replace(` ${app.name}`, "")}…`, icon: LoaderCircle, spin: true }
                : gone
                  ? { tone: "warn", label: "Worktree missing", icon: TriangleExclamationPoint }
                  : appLamp(app);
            const services = appContainers(app);
            const created = services.some((s) => s.containerId);
            const allUp = allRunning(app);
            const web = firstWebPort(services);
            const kubeInfo = app.kube;
            return (
              <Row id={app.id} columns={columns} className="react-aria-Row row-enter">
                {(col) => {
                  switch (col.id) {
                    case "name":
                      return (
                        <Cell textValue={app.name}>
                          <span className="build-cell">
                            <span className="app-name-line">
                              <Link className="cell-title cell-link mono" href={appHref(app)} translate="no">
                                {app.name}
                              </Link>
                              {stack && <WorktreeChip />}
                              {kubeInfo && (
                                <span className="app-origin" title={`Kubernetes, in ${kubeInfo.namespace} on ${kubeInfo.context}`}>
                                  <ShipWheel size={11} aria-hidden="true" /> Kubernetes
                                </span>
                              )}
                              {dev && <DevChip />}
                              {isAspireOutput(app.file) && (
                                <span className="app-origin" title="Published by Aspire">
                                  <Rocket size={11} aria-hidden="true" /> Aspire
                                </span>
                              )}
                              {!kubeInfo && <InsightMark insight={topInsightFor(insights, { app: app.name, containers: services.flatMap((s) => (s.containerId ? [s.containerId] : [])) })} />}
                            </span>
                            {kubeInfo ? (
                              <span className="build-context mono" title={`${kubeInfo.context} / ${kubeInfo.namespace}`} translate="no">
                                {kubeInfo.namespace} · {kubeInfo.context}
                              </span>
                            ) : stack ? (
                              <StackLine stack={stack} />
                            ) : inBay && app.git ? (
                              <CheckoutLine app={app} />
                            ) : (
                              app.dir && (
                                <span className="build-context mono" title={app.file ?? app.dir} translate="no">
                                  {app.dir}
                                </span>
                              )
                            )}
                          </span>
                        </Cell>
                      );
                    case "status":
                      return (
                        <Cell textValue={lamp.label}>
                          <Lamp spec={lamp} />
                        </Cell>
                      );
                    case "services":
                      if (dev && !dev.devcontainer.composeProject) {
                        // One container with a made-up name says less than what it's built from.
                        const source = sourceSummary(dev);
                        return (
                          <Cell textValue={source}>
                            <span className={dev.devcontainer.config ? "code truncate devc-source" : "subtle truncate devc-source"} title={source} translate={dev.devcontainer.config ? "no" : undefined}>
                              {source}
                            </span>
                          </Cell>
                        );
                      }
                      return (
                        <Cell textValue={services.map((s) => s.name).join(", ")}>
                          <ServiceDots services={services} />
                        </Cell>
                      );
                    default:
                      if (dev) {
                        const info = dev.devcontainer;
                        return (
                          <Cell>
                            <span className="cell-actions">
                              <IconButton
                                size="sm"
                                icon={SquareCode}
                                label={`Open ${app.name} in VS Code`}
                                tooltip={info.configMissing ? "Its devcontainer.json is missing" : "Open in VS Code"}
                                isDisabled={info.configMissing || devBusy}
                                onPress={() => void devActions.openInVsCode(dev)}
                              />
                              <ActionMenu
                                label={`Actions for ${app.name}`}
                                actions={[
                                  ...(created
                                    ? [dev.running > 0 ? { id: "stop", label: "Stop", icon: StopIcon, disabled: devBusy } : { id: "start", label: "Start", icon: PlayIcon, disabled: devBusy }]
                                    : []),
                                  { id: "rebuild", label: "Rebuild…", icon: Hammer, disabled: devBusy || !info.config },
                                  ...(web ? [{ id: "browse", label: "Open in Browser", icon: ExternalLink }] : []),
                                  { id: "copy", label: "Copy VS Code Command", icon: Copy, separatorBefore: true },
                                  { id: "folder", label: "Show in Folder", icon: FolderOpen },
                                  ...(created
                                    ? [{ id: "remove", label: "Remove…", icon: Trash, danger: true, separatorBefore: true, disabled: devBusy }]
                                    : info.openedMs != null
                                      ? [{ id: "forget", label: "Forget", icon: Trash, separatorBefore: true, disabled: devBusy }]
                                      : []),
                                ]}
                                onAction={(id) => {
                                  if (id === "start" || id === "stop") devActions.run(dev, id);
                                  else if (id === "rebuild") navigate(`${devHref(dev)}?rebuild=1`);
                                  else if (id === "browse" && web) openPort(web);
                                  else if (id === "copy") devActions.copyCommand(dev);
                                  else if (id === "folder") void revealItemInDir(info.configFile);
                                  else if (id === "remove") void devActions.remove(dev);
                                  else if (id === "forget") void devActions.forget(dev);
                                }}
                                trigger={
                                  <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={`More actions for ${app.name}`}>
                                    <Ellipsis size={16} aria-hidden="true" />
                                  </AriaButton>
                                }
                              />
                            </span>
                          </Cell>
                        );
                      }
                      if (kubeInfo) {
                        const restartable = app.workloads.some(canRestart);
                        return (
                          <Cell>
                            <span className="cell-actions">
                              <IconButton
                                size="sm"
                                icon={RotateCw}
                                label={`Restart ${app.name}`}
                                tooltip={restartable ? "Restart (rolls out new pods)" : "Nothing here rolls out new pods"}
                                isDisabled={!restartable || !!working}
                                onPress={() => kubeActions.restart(app)}
                              />
                              <ActionMenu
                                label={`Actions for ${app.name}`}
                                actions={[
                                  ...(web ? [{ id: "browse", label: "Open in Browser", icon: ExternalLink }] : []),
                                  { id: "remove", label: "Delete…", icon: Trash, danger: true, separatorBefore: !!web },
                                ]}
                                onAction={(id) => {
                                  if (id === "browse" && web) openPort(web);
                                  else if (id === "remove") void kubeActions.remove(app);
                                }}
                                trigger={
                                  <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={`More actions for ${app.name}`}>
                                    <Ellipsis size={16} aria-hidden="true" />
                                  </AriaButton>
                                }
                              />
                            </span>
                          </Cell>
                        );
                      }
                      if (gone) {
                        return (
                          <Cell>
                            <span className="cell-actions">
                              <IconButton
                                size="sm"
                                icon={Trash}
                                label={`Remove ${app.name} and its volumes`}
                                tooltip="Remove Stack and Its Volumes"
                                isDisabled={!!working}
                                onPress={() => void stackActions.remove(app)}
                              />
                              <ActionMenu
                                label={`Actions for ${app.name}`}
                                actions={[{ id: "remove-stack", label: "Remove Stack and Its Volumes…", icon: Trash, danger: true, disabled: !!working }]}
                                onAction={(id) => {
                                  if (id === "remove-stack") void stackActions.remove(app);
                                }}
                                trigger={
                                  <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={`More actions for ${app.name}`}>
                                    <Ellipsis size={16} aria-hidden="true" />
                                  </AriaButton>
                                }
                              />
                            </span>
                          </Cell>
                        );
                      }
                      return (
                        <Cell>
                          <span className="cell-actions">
                            {allUp ? (
                              <IconButton size="sm" icon={StopIcon} label={`Stop ${app.name}`} tooltip="Stop" isDisabled={!!working} onPress={() => actions.run(app, "stop")} />
                            ) : (
                              <IconButton
                                size="sm"
                                icon={PlayIcon}
                                label={`Start ${app.name}`}
                                tooltip={app.file ? "Start" : "Start (its compose file isn't known, so only existing containers start)"}
                                isDisabled={(app.missing && !created) || !!working}
                                onPress={() => actions.run(app, app.file ? "up" : "start")}
                              />
                            )}
                            <ActionMenu
                              label={`Actions for ${app.name}`}
                              actions={[
                                ...(web ? [{ id: "browse", label: "Open in Browser", icon: ExternalLink }] : []),
                                { id: "restart", label: "Restart", icon: RotateCw, disabled: !created || !!working },
                                { id: "pull", label: "Pull Images", icon: Download, disabled: !app.file || !!working },
                                ...(app.dir ? [{ id: "folder", label: "Show in Folder", icon: FolderOpen }] : []),
                                ...(app.file ? [{ id: "kubernetes", label: "Preview for Kubernetes…", icon: ShipWheel }] : []),
                                ...(stack ? [{ id: "compose", label: "Copy Compose Command", icon: SquareTerminal, disabled: !app.file || app.missing }] : []),
                                ...(created
                                  ? [{ id: "remove", label: "Remove…", icon: Trash, danger: true, separatorBefore: true, disabled: !!working }]
                                  : [{ id: "forget", label: "Forget", icon: Trash, separatorBefore: true, disabled: !!working }]),
                                ...(stack ? [{ id: "remove-stack", label: "Remove Stack and Its Volumes…", icon: Trash, danger: true, disabled: !!working }] : []),
                              ]}
                              onAction={(id) => {
                                if (id === "browse" && web) openPort(web);
                                else if (id === "restart") actions.run(app, "restart");
                                else if (id === "pull") actions.run(app, "pull");
                                else if (id === "folder" && app.file) void revealItemInDir(app.file);
                                else if (id === "kubernetes") navigate(convertHref(app.name));
                                else if (id === "compose") void stackActions.copyCommand(app);
                                else if (id === "remove") void actions.remove(app);
                                else if (id === "forget") void actions.forget(app);
                                else if (id === "remove-stack") void stackActions.remove(app);
                              }}
                              trigger={
                                <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={`More actions for ${app.name}`}>
                                  <Ellipsis size={16} aria-hidden="true" />
                                </AriaButton>
                              }
                            />
                          </span>
                        </Cell>
                      );
                  }
                }}
              </Row>
            );
          }}
        </TableBody>
      </Table>
    </TableFrame>
  );
}

export function AppsPage() {
  const navigate = useNavigate();
  const { data, isPending, error, refetch, isRefetching } = useApps();
  const actions = useAppActions();
  const kubeActions = useKubeListActions();
  const devActions = useDevActions();
  const devRuns = useDevRuns();
  const { notify } = useActivity();
  const kubeStatus = useKubeStatus();
  const kubeContext = kubeStatus.data?.problem ? null : (kubeStatus.data?.context ?? null);
  const kube = useKubeApps(kubeContext, kubeStatus.data?.namespace);
  const devs = useDevContainers();
  const all = useMemo(() => {
    // A Compose dev container lists once, as the dev container, not again as its Compose project.
    const claimed = new Set((devs.data ?? []).flatMap((d) => (d.devcontainer.composeProject ? [d.devcontainer.composeProject] : [])));
    return [...(data ?? []).filter((a) => !claimed.has(a.name)), ...(devs.data ?? []), ...(kube.data?.apps ?? [])];
  }, [data, devs.data, kube.data]);
  const list = useListState<"name" | "status" | "services">({ sort: "name" });
  const openDropped = async (path: string) => {
    if (DEV_PATH.test(path)) return void devActions.openFolder(path);
    const why = await actions.openFile(path, true);
    if (why === null) return;
    // A folder without a compose file can still hold a dev container.
    if (await devActions.openFolder(path, true)) return;
    notify({ tone: "danger", title: "Quayside can't open that as an app", description: why }, "failure");
  };
  const dragging = useFileDrop((path) => void openDropped(path));
  const insights = useInsights().shown;

  const visible = useMemo(
    () =>
      sortBy(
        all.filter((a) => matches(list.query, a.name, a.dir ?? "", a.kube?.namespace ?? "", isDevContainer(a) ? "dev container" : "", ...a.workloads.map((w) => w.name))),
        list.sort,
        { name: (a) => a.name, status: (a) => a.running, services: (a) => a.workloads.length },
      ),
    [all, list.query, list.sort],
  );

  const layout = useColumnLayout("apps", APP_COLUMNS, visible);
  const stackActions = useStackActions();
  // Each repository with a stack in it gets a bay of its own, as Compose projects do on Containers.
  const { bays, rest } = useMemo(() => bayApps(visible), [visible]);
  const [folded, setFolded] = useState<Set<string>>(() => new Set());
  const fold = (key: string) =>
    setFolded((prev) => {
      const next = new Set(prev);
      if (!next.delete(key)) next.add(key);
      return next;
    });
  const tableProps = { layout, sort: list.sort, onSortChange: list.setSort, actions, kubeActions, devActions, devRuns, stackActions, insights };
  return (
    <div className="page apps-page">
      {dragging && (
        <div className="drop-zone" aria-hidden="true">
          <span className="drop-zone-card">
            <Blocks size={28} />
            <strong>Drop to open the app</strong>
            <span>A compose.yaml or devcontainer.json, or a folder with one in it.</span>
          </span>
        </div>
      )}
      <header className="page-header">
        <div className="page-title">
          <PageHeading>Apps</PageHeading>
          {data && <span className="page-meta">{pluralize(all.length, "app")}</span>}
        </div>
        <div className="header-actions">
          <RefreshButton list="apps" />
          <KubeControls />
          <Button variant="quiet" icon={Rocket} onPress={() => navigate("/deploy")}>
            Publish from Aspire…
          </Button>
          <Button variant="quiet" icon={FolderCode} onPress={() => void devActions.openFolder()}>
            Open Dev Container…
          </Button>
          <Button variant="primary" icon={FileStack} onPress={() => void actions.openFile()}>
            Open Compose File…
          </Button>
        </div>
      </header>

      {all.length > 0 && (
        <div className="toolbar" role="search">
          <SearchFilter label="Filter apps" value={list.query} onChange={list.setQuery} placeholder="Filter by app, folder, namespace or service…" />
        </div>
      )}

      {kubeContext && <KubeNotices apps={kube.data} error={kube.error} context={kubeContext} />}

      <div ref={layout.ref} style={{ display: "grid", gap: "var(--s5)", minWidth: 0 }}>
        <ListStates
          noun="apps"
          isPending={isPending}
          error={error}
          refetch={() => void refetch()}
          isRefetching={isRefetching}
          total={all.length}
          shown={visible.length}
          onClearFilters={list.clear}
          query={list.query}
          empty={
            <EmptyState
              art={<ContainerArt />}
              title="No apps yet"
              actions={
                <>
                  <Button icon={PackageOpen} onPress={() => void chooseFolderToContainerize().then((picked) => picked && navigate(containerizeHref(picked)))}>
                    Containerize a Folder…
                  </Button>
                  <Button icon={FolderCode} onPress={() => void devActions.openFolder()}>
                    Open Dev Container…
                  </Button>
                  <Button variant="primary" icon={FileStack} onPress={() => void actions.openFile()}>
                    Open Compose File…
                  </Button>
                </>
              }
            >
              An app is a set of services described in a compose.yaml. Open one, or drop it anywhere on this page, to start, stop and watch the whole stack together. No compose.yaml yet?
              Containerize a project folder and Quayside drafts one. Building with Aspire? Publish your AppHost from Deploy and run it here. Dev containers from VS Code show here on
              their own, and Open Dev Container lists a folder's before it's built. Apps on a Kubernetes cluster show here once you pick its kubectl context.
            </EmptyState>
          }
        >
          {bays.length === 0 ? (
            <AppsTable label="Apps" apps={visible} {...tableProps} />
          ) : (
            <>
              {bays.map((bay, i) => {
                const open = !folded.has(bay.key);
                const panelId = `repo-bay-${i}`;
                return (
                  <section key={bay.key} className="group bay app-bay" data-open={open || undefined} aria-label={`Repository ${bay.name}`}>
                    <div className="group-head">
                      <AriaButton className="group-toggle" aria-expanded={open} aria-controls={panelId} onPress={() => fold(bay.key)}>
                        <ChevronRight className="group-chevron" size={14} aria-hidden="true" />
                        <FolderGit2 size={14} aria-hidden="true" />
                        <span className="stencil" translate="no">
                          {bay.name}
                        </span>
                      </AriaButton>
                      <span className="group-meta">
                        {pluralize(bay.stacks, "worktree stack")}
                        {bay.running > 0 && ` · ${bay.running} running`}
                      </span>
                      <span className="app-bay-repo mono" title={bay.repo} translate="no">
                        {bay.repo}
                      </span>
                    </div>
                    <div id={panelId} hidden={!open}>
                      {open && <AppsTable label={`Apps in ${bay.name}`} apps={bay.apps} inBay {...tableProps} />}
                    </div>
                  </section>
                );
              })}
              {rest.length > 0 && (
                <section className="group bay" data-open aria-label="Other apps">
                  <div className="group-head">
                    <span className="stencil" style={{ paddingLeft: "var(--s2)" }}>
                      Other apps
                    </span>
                    <span className="group-meta">{pluralize(rest.length, "app")}</span>
                  </div>
                  <AppsTable label="Other apps" apps={rest} {...tableProps} />
                </section>
              )}
            </>
          )}
        </ListStates>
      </div>
    </div>
  );
}

// ───────────── Merged logs ─────────────

/** Every service's log in one stream, in time order, each line tagged with its service. */
/** Turns Compose profiles on or off for an app. Apply Changes starts or removes their services. */
function ProfilePicker({ project, file, isDisabled }: { project: ComposeProject; file: string; isDisabled?: boolean }) {
  const queryClient = useQueryClient();
  const engine = useActiveKind();
  const { notify } = useActivity();
  const active = project.activeProfiles.filter((p) => p !== "*");
  const label = active.length ? `Profiles: ${active.join(", ")}` : "No profiles";
  const choose = async (keys: Set<string>) => {
    try {
      const next = await api.appProfilesSet(file, [...keys]);
      queryClient.setQueryData(["compose", file], next);
      void queryClient.invalidateQueries({ queryKey: preflightKey(engine, file) });
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't change the profiles", description: (e as { message: string }).message }, "failure");
    }
  };
  return (
    <MenuTrigger>
      <Button size="sm" variant="quiet" icon={Layers} isDisabled={isDisabled} aria-label={`${label}. ${pluralize(project.skipped.length, "service")} skipped. Choose profiles`}>
        {label}
        {project.skipped.length > 0 && ` · ${project.skipped.length} skipped`}
      </Button>
      <Popover className="popover" placement="bottom start" offset={4}>
        <Menu
          className="menu"
          aria-label="Profiles to turn on"
          selectionMode="multiple"
          selectedKeys={active}
          onSelectionChange={(keys) => void choose(new Set(keys === "all" ? project.profiles : [...keys].map(String)))}
        >
          {project.profiles.map((profile) => (
            <MenuItem key={profile} id={profile} className="menu-item" textValue={profile}>
              {({ isSelected }) => (
                <>
                  <Check size={16} aria-hidden="true" style={{ visibility: isSelected ? "visible" : "hidden" }} />
                  <span className="menu-item-label" translate="no">
                    {profile}
                  </span>
                </>
              )}
            </MenuItem>
          ))}
        </Menu>
      </Popover>
    </MenuTrigger>
  );
}

function AppLogs({ name, services }: { name: string; services: AppContainer[] }) {
  const sources = useMemo(
    () => services.flatMap((s, i) => (s.containerId ? [{ id: s.containerId, name: s.name, state: s.state, color: i % 8 }] : [])),
    [services],
  );
  const scope = useMemo(() => ({ kind: "app" as const, name }), [name]);
  if (sources.length === 0) return <EmptyState title="Nothing to show yet">Start the app, and every service's output streams here together.</EmptyState>;
  return <Logs sources={sources} label={name} initialTail={300} emptyText="Waiting for output…" saved={scope} alerts={scope} />;
}

// ───────────── Detail ─────────────

export function ServicesTable({ app, services }: { app: AppModel; services: AppContainer[] }) {
  const navigate = useNavigate();
  const layout = useColumnLayout("app-services", SERVICE_COLUMNS, services);
  const columns = layout.columns;
  return (
    <TableFrame ref={layout.ref} {...layout.containerProps}>
      <Table
        aria-label={`Services in ${app.name}`}
        className="table"
        onRowAction={(key) => {
          const s = services.find((x) => x.name === key);
          if (s?.containerId) navigate(`/containers/${encodeURIComponent(s.containerId)}`);
        }}
      >
        <TableHeader columns={columns} dependencies={[layout.columnProps]}>
          {(col) => (
            <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className} allowsSorting={false} isRowHeader={col.id === "name"}>
              {col.label}
            </SortableColumn>
          )}
        </TableHeader>
        <TableBody items={services.map((s) => ({ ...s, id: s.name }))} dependencies={[columns, app.edges]}>
          {(s) => {
            const lamp = serviceLamp(s);
            const waitsFor = app.edges.filter((e) => e.kind === "dependsOn" && e.to === s.name).map((e) => e.from);
            const note = roleNote(s) ?? (waitsFor.length > 0 ? `After ${waitsFor.join(", ")}` : null);
            return (
              <Row id={s.name} columns={columns} className="react-aria-Row" data-role={s.role}>
                {(col) => {
                  switch (col.id) {
                    case "name":
                      return (
                        <Cell textValue={s.name}>
                          <span className="build-cell">
                            <span className="app-name-line">
                              {s.containerId ? (
                                <Link className="cell-title cell-link mono" href={`/containers/${encodeURIComponent(s.containerId)}`} translate="no">
                                  {s.name}
                                </Link>
                              ) : (
                                <span className="cell-title mono" translate="no">
                                  {s.name}
                                </span>
                              )}
                              {s.role !== "main" && <span className="app-role">{ROLE_LABEL[s.role]}</span>}
                            </span>
                            {note && <span className="build-context">{note}</span>}
                          </span>
                        </Cell>
                      );
                    case "status":
                      return (
                        <Cell textValue={lamp.label}>
                          <Lamp spec={lamp} />
                        </Cell>
                      );
                    case "image":
                      return (
                        <Cell textValue={s.image ?? ""}>
                          <span className="code truncate" title={s.image ?? undefined} translate="no">
                            {s.build ? (
                              <>
                                <Hammer size={12} aria-label="Built from source" /> {s.image}
                              </>
                            ) : (
                              s.image
                            )}
                          </span>
                        </Cell>
                      );
                    default:
                      return (
                        <Cell>
                          {s.role === "sidecar" && s.ports.length === 0 && s.sidecarOf ? (
                            <span className="subtle">Uses {s.sidecarOf}'s</span>
                          ) : (
                            <Ports ports={s.ports} running={s.state === "running"} />
                          )}
                        </Cell>
                      );
                  }
                }}
              </Row>
            );
          }}
        </TableBody>
      </Table>
    </TableFrame>
  );
}

export function AppDetailPage() {
  const { name: raw = "" } = useParams();
  const name = decodeURIComponent(raw);
  const navigate = useNavigate();
  const [params, setParams] = useSearchParams();
  const focus = useDetailFocus();
  const actions = useAppActions();
  const apps = useApps();
  const app = apps.data?.find((a) => a.name === name);
  const project = useQuery({ queryKey: ["compose", app?.file], queryFn: () => api.appLoad(app!.file!), enabled: !!app?.file, staleTime: 0, retry: false });
  const preflight = usePreflight(app?.file);
  const watchStatus = useWatchStatus(name);
  const services = useMemo(() => (app ? appContainers(app) : []), [app]);
  const tab = params.get("tab") ?? "graph";
  const engine = useActiveKind();
  const missing = useConfirmedMissing(apps, !!app, `${engine}/${name}`);
  const troubled = !!app && ["unhealthy", "failed", "partial"].includes(app.status.phase);
  const explain = useAssist({ label: "Diagnose", subject: name, enabled: troubled && !actions.busy(name), input: () => ({ assist: "app", engine, name }) });
  const harden = useAssist({ label: "Harden This App", subject: name, enabled: !!app?.file && !app.missing, input: () => ({ assist: "harden", engine, name }) });
  const noteCount = useAppNoteCount(name);
  // The tab shows while the flag is on, and for a link straight to it, which explains how to turn it on.
  const timeline = useFeature("change-timeline") || tab === "timeline";
  // Tabs Quayside extensions add to every app's page, while they're on.
  const extensionTabs = useExtensionTabs("app");
  const live = useMemo(() => services.flatMap((s) => (s.containerId && s.containerName ? [{ name: s.containerName, id: s.containerId }] : [])), [services]);
  const [saving, setSaving] = useState(false);
  const appVolumes = useMemo(() => [...new Set(services.flatMap((s) => s.mounts.flatMap((m) => (m.kind === "volume" && m.volume ? [m.volume] : []))))].sort(), [services]);
  const t = useT();
  // On a remote engine, the app's ports can be forwarded to this computer (Forward This App's Ports).
  const remote = useEngine().active?.remote ?? null;
  const forwardable = useMemo<AppPorts[]>(
    () => services.flatMap((s) => (s.containerId && s.containerName ? [{ id: s.containerId, name: s.containerName, service: s.name, running: s.state === "running", ports: s.ports }] : [])),
    [services],
  );

  if (missing === "checking") {
    return (
      <div className="page">
        <SkeletonRows rows={3} label="Loading app" />
      </div>
    );
  }
  if (!app) {
    return (
      <div className="page">
        <EmptyState
          art={<ContainerArt />}
          title="This app isn't here anymore"
          actions={
            <Button variant="primary" onPress={() => navigate("/apps")}>
              Back to Apps
            </Button>
          }
        >
          Its containers were removed and Quayside doesn't know its compose file. Open the file again to bring it back.
        </EmptyState>
      </div>
    );
  }

  const working = actions.busy(name);
  // A stack whose worktree is gone can't start again: its compose file and folders went with it.
  // The banner under the facts offers to remove it.
  const gone = !!app.stack?.missing && app.running === 0;
  const lamp: LampSpec = working
    ? { tone: "info", label: `${working.title.replace(` ${name}`, "")}…`, icon: LoaderCircle, spin: true }
    : gone
      ? { tone: "warn", label: "Worktree missing", icon: TriangleExclamationPoint }
      : appLamp(app);
  const created = services.some((s) => s.containerId);
  const allUp = allRunning(app);
  const web = firstWebPort(services);
  const p = project.data;
  const findings = preflight.data?.findings ?? [];
  const problems = problemsIn(findings).length;
  const watching = watchLamp(watchStatus);

  return (
    <div className="page page-detail" data-focus={focus.expanded || undefined}>
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/apps">Apps</Link>
          </Breadcrumb>
          <Breadcrumb>
            <Link aria-current="page">{name}</Link>
          </Breadcrumb>
        </Breadcrumbs>
      </div>

      <Collapsible collapsed={focus.expanded}>
        <DetailHeader
          title={name}
          status={
            <>
              <Lamp spec={lamp} />
              {app.stack && (
                <MetaItem title={app.stack.worktree}>
                  <span className="stack-meta">
                    <WorktreeChip />
                    <span translate="no">{app.stack.branch}</span>
                  </span>
                </MetaItem>
              )}
              {watching && (
                <MetaItem>
                  <Link className="app-watch-lamp" href={`/apps/${encodeURIComponent(name)}?tab=watch`} aria-label={`${watching.label}. Open the Watch tab`}>
                    <Lamp spec={watching} />
                  </Link>
                </MetaItem>
              )}
              {working?.step ? (
                <MetaItem>
                  <span className="app-step" aria-live="polite" translate="no">
                    {working.step}
                  </span>
                </MetaItem>
              ) : app.status.detail ? (
                <MetaItem>{app.status.detail}</MetaItem>
              ) : (
                <MetaItem>{pluralize(app.workloads.length, "service")}</MetaItem>
              )}
              {!working && app.status.inits > 0 && (
                <MetaItem title="Init containers run once, before what waits on them.">
                  {app.status.initsDone} of {pluralize(app.status.inits, "init step")} done
                </MetaItem>
              )}
              {p && p.profiles.length > 0 && app.file ? (
                <MetaItem>
                  <ProfilePicker project={p} file={app.file} isDisabled={!!working} />
                </MetaItem>
              ) : (
                p && p.skipped.length > 0 && <MetaItem title={p.skipped.join(", ")}>{pluralize(p.skipped.length, "profile service")} skipped</MetaItem>
              )}
              {explain.button}
              {harden.button}
            </>
          }
          actions={
            <>
              {created && <IconButton icon={Trash} label={`Remove ${name}`} tooltip="Remove app" isDisabled={!!working} onPress={() => void actions.remove(app)} />}
              {created && appVolumes.length > 0 && <IconButton icon={Bookmark} label={`Take a save point of ${name}`} tooltip="Take save point" isDisabled={!!working} onPress={() => setSaving(true)} />}
              {app.file && !gone && <IconButton icon={ShipWheel} label={`Preview ${name} for Kubernetes`} tooltip="Preview for Kubernetes" onPress={() => navigate(convertHref(name))} />}
              {hasWatchRules(app.watch) && <WatchToggle app={app} status={watchStatus} />}
              <ButtonGroup label="App lifecycle">
                <Button icon={StopIcon} isDisabled={app.running === 0 || !!working} onPress={() => actions.run(app, "stop")}>
                  Stop
                </Button>
                <Button icon={RotateCw} isDisabled={!created || gone || !!working} onPress={() => actions.run(app, "restart")}>
                  Restart
                </Button>
                {/* Before anything exists, the primary Start does the same job. */}
                {app.file && created && !gone && (
                  <Button icon={RefreshCw} isDisabled={!!working} onPress={() => actions.run(app, "up")}>
                    Apply Changes
                  </Button>
                )}
              </ButtonGroup>
              {allUp && web ? (
                <Button variant="primary" icon={ExternalLink} onPress={() => openPort(web)}>
                  Open in Browser
                </Button>
              ) : (
                <Button variant="primary" icon={PlayIcon} isDisabled={allUp || gone || (!app.file && !created) || !!working} onPress={() => actions.run(app, app.file ? "up" : "start")}>
                  Start
                </Button>
              )}
            </>
          }
        />
        <PortabilityChips name={name} file={app.missing ? null : app.file} />
        {explain.panel}
        {harden.panel}
        <AppSavePointDialog
          app={name}
          volumes={appVolumes}
          running={services.filter((s) => s.state === "running").map((s) => s.containerName ?? s.name)}
          isOpen={saving}
          onClose={() => setSaving(false)}
        />
        <Facts label={`About ${name}`}>
          {app.file && (
            <Fact icon={FileText} label="Compose file" wide action={<CopyButton value={app.file} label="Copy compose file path" />}>
              <span className="mono truncate fact-line" title={app.file} translate="no">
                {app.file}
              </span>
            </Fact>
          )}
          {app.stack && worktreeFact(app.stack)}
          <Fact icon={Blocks} label="Services">
            {app.workloads.map((w) => w.name).join(", ")}
          </Fact>
          {app.stack && stackPortsFact(app, app.stack, app.running > 0)}
          {remote && forwardable.length > 0 && (
            <Fact icon={MonitorDown} label={t("remotePorts.app.label", "On this computer")} wide>
              <AppForward app={name} containers={forwardable} />
            </Fact>
          )}
          {p && (
            <Fact icon={NetworkIcon} label="Networks">
              <span className="mono truncate fact-line" translate="no">
                {app.networks.map((n) => n.name).join(", ") || "—"}
              </span>
            </Fact>
          )}
          {p && (
            <Fact icon={HardDrive} label="Volumes">
              <span className="mono truncate fact-line" translate="no">
                {app.volumes.map((v) => v.name).join(", ") || <span className="subtle">None</span>}
              </span>
            </Fact>
          )}
        </Facts>
      </Collapsible>

      <StackBanners app={app} />
      {project.error && (
        <Banner tone="warn" icon={TriangleExclamationPoint} title="Quayside can't read this app's compose file">
          {project.error.message} Running containers still work; Start, Pull and Apply Changes need the file.
        </Banner>
      )}
      {!app.file && created && (
        <Banner tone="info" icon={FileStack} title="Started outside Quayside" actions={<Button size="sm" onPress={() => void actions.openFile()}>Open Compose File…</Button>}>
          Its containers don't say where the compose file is. Open it to apply changes or pull images from here.
        </Banner>
      )}
      {p && p.warnings.length > 0 && (
        <Banner tone="warn" icon={TriangleExclamationPoint} title={`Quayside skips ${pluralize(p.warnings.length, "setting")} in this file`}>
          <ul className="app-warnings">
            {p.warnings.map((w) => (
              <li key={w}>{w}</li>
            ))}
          </ul>
        </Banner>
      )}

      <Tabs className="tabs" selectedKey={tab} onSelectionChange={(k: Key) => setParams((x) => (x.set("tab", String(k)), x), { replace: true })}>
        <div className="tabs-bar">
          <TabList className="tab-list" aria-label="App views">
            <Tab id="graph" className="tab">
              Graph
            </Tab>
            <Tab id="services" className="tab">
              Services ({services.length})
            </Tab>
            <Tab id="logs" className="tab">
              Logs
            </Tab>
            {timeline && (
              <Tab id="timeline" className="tab">
                Timeline
              </Tab>
            )}
            <Tab id="watch" className="tab">
              Watch
            </Tab>
            <Tab id="network" className="tab">
              Network
            </Tab>
            <Tab id="storage" className="tab">
              Storage
            </Tab>
            <Tab id="checks" className="tab">
              Checks
              {problems > 0 && (
                <span className="tab-alert" title={`${pluralize(problems, "problem")} to fix before starting`}>
                  <TriangleExclamationPoint size={12} aria-hidden="true" />
                  <span>{problems}</span>
                  <span className="visually-hidden"> {problems === 1 ? "problem" : "problems"}</span>
                </span>
              )}
            </Tab>
            <Tab id="portability" className="tab">
              Portability
            </Tab>
            {p && (
              <Tab id="file" className="tab">
                Compose File
              </Tab>
            )}
            <Tab id="notes" className="tab">
              Notes{noteCount > 0 && ` (${noteCount})`}
            </Tab>
            {extensionTabs.map((entry) => (
              <Tab key={entry.key} id={entry.key} className="tab" aria-label={extensionTabName(entry)}>
                <ExtensionTabLabel entry={entry} />
              </Tab>
            ))}
          </TabList>
          <FocusToggle expanded={focus.expanded} onToggle={focus.toggle} />
        </div>
        <TabPanel id="graph" className="tab-panel">
          <ServiceGraph app={app} />
        </TabPanel>
        <TabPanel id="services" className="tab-panel">
          <ServicesTable app={app} services={services} />
          <AppModels app={app} />
        </TabPanel>
        <TabPanel id="logs" className="tab-panel">
          <AppLogs name={app.name} services={services} />
        </TabPanel>
        {timeline && (
          <TabPanel id="timeline" className="tab-panel">
            <Suspense fallback={<SkeletonRows rows={4} label="Loading the timeline" />}>
              <TimelinePanel subject={{ kind: "app", name: app.name }} file={app.file} live={live} diagnose={(e) => ({ assist: "app", engine, name: app.name, at: e.at })} />
            </Suspense>
          </TabPanel>
        )}
        <TabPanel id="watch" className="tab-panel">
          <WatchPanel app={app} status={watchStatus} />
        </TabPanel>
        <TabPanel id="network" className="tab-panel">
          <AppNetworkPanel name={app.name} />
        </TabPanel>
        <TabPanel id="storage" className="tab-panel">
          <MountsPanel scope={{ kind: "app", name: app.name, file: app.file }} label={app.name} />
        </TabPanel>
        <TabPanel id="checks" className="tab-panel">
          <ChecksPanel name={app.name} file={app.file} />
        </TabPanel>
        <TabPanel id="portability" className="tab-panel">
          <PortabilityPanel name={app.name} file={app.missing ? null : app.file} />
        </TabPanel>
        {p && (
          <TabPanel id="file" className="tab-panel">
            <div className="build-dockerfile">
              <div className="build-log-bar">
                <span className="mono subtle truncate" title={p.file} translate="no">
                  {p.file}
                </span>
                <span className="toolbar-spacer" />
                <Button size="sm" icon={FolderOpen} onPress={() => void revealItemInDir(p.file)}>
                  Show in Folder
                </Button>
              </div>
              <div className="build-dockerfile-body">
                <CodeView text={p.source.replace(/\r?\n$/, "")} lang="yaml" />
              </div>
            </div>
          </TabPanel>
        )}
        <TabPanel id="notes" className="tab-panel">
          <AppNotesPanel app={app.name} />
        </TabPanel>
        {extensionTabs.map((entry) => (
          <TabPanel key={entry.key} id={entry.key} className="tab-panel">
            <ExtensionTabPanel entry={entry} context={{ kind: "tab", tab: entry.tab.id, target: "app", name: app.name }} />
          </TabPanel>
        ))}
      </Tabs>
    </div>
  );
}
