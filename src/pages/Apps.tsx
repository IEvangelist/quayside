import { ServiceGraph } from "../components/Graphs";
import { Logs } from "../components/LogViewer";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { open } from "@tauri-apps/plugin-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { Rocket,
  Blocks,
  CircleDashed,
  Download,
  LoaderCircle,
  Ellipsis,
  ExternalLink,
  FileStack,
  FileText,
  FolderOpen,
  Hammer,
  HardDrive,
  Network as NetworkIcon,
  RefreshCw,
  RotateCw,
  Trash,
  TriangleExclamationPoint,
} from "lucide-react";
import { useMemo } from "react";
import { Button as AriaButton, Breadcrumb, Breadcrumbs, Cell, Link, Row, Tab, Table, TableBody, TableHeader, TabList, TabPanel, Tabs, type Key } from "react-aria-components";
import { useNavigate, useParams, useSearchParams } from "react-router";
import { ContainerArt } from "../components/art";
import { Collapsible, FocusToggle, useDetailFocus } from "../components/DetailFocus";
import { CopyButton, DetailHeader, Fact, Facts, MetaItem } from "../components/DetailLayout";
import { CodeView } from "../components/FilePreview";
import { ListStates } from "../components/ListStates";
import { AppNetworkPanel } from "../components/NetDiag";
import { containerLamp, Lamp, openPort, portUrl, Ports, type LampSpec } from "../components/status";
import { ActionMenu, Banner, Button, ButtonGroup, EmptyState, IconButton, PlayIcon, SearchFilter, SkeletonRows, StopIcon } from "../components/ui";
import { api, type AppAction, type AppService, type AppSummary, type ComposeProject } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useFileDrop } from "../lib/drop";
import { useActiveKind } from "../lib/engine";
import { pluralize } from "../lib/format";
import { matches, SortableColumn, sortBy, useListState, TableFrame } from "../lib/list";
import { useUi } from "../lib/ui";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";
import { PageHeading } from "../components/PageHeading";

const APP_COLUMNS: (ColumnSpec & { id: string; label: string; className: string })[] = [
  { id: "name", label: "App", className: "", min: 160, max: 360, grow: 1 },
  { id: "status", label: "Status", className: "col-status", min: 96, max: 200 },
  { id: "services", label: "Services", className: "", min: 140, max: 480, grow: 1, hide: 1 },
  { id: "actions", label: "Actions", className: "col-actions-wide", fixed: true },
];

const SERVICE_COLUMNS: (ColumnSpec & { id: string; label: string; className: string })[] = [
  { id: "name", label: "Service", className: "", min: 120, max: 280, grow: 1 },
  { id: "status", label: "Status", className: "col-status", min: 96, max: 200 },
  { id: "image", label: "Image", className: "", min: 120, max: 360, grow: 1, hide: 2 },
  { id: "ports", label: "Ports", className: "col-ports", min: 96, max: 260, hide: 1 },
];

const NOT_STARTED: LampSpec = { tone: "idle", label: "Not started", icon: CircleDashed };

/** One lamp for a whole app: running, partly running, stopped, not started, or missing its file. */
/** Compose files `aspire publish` wrote land in an aspire-output folder. */
const isAspireOutput = (file: string | null | undefined) => !!file && /[\\/]aspire-output[\\/]/i.test(file);

export function appLamp(app: Pick<AppSummary, "services" | "running" | "missing">): LampSpec {
  const created = app.services.filter((s) => s.containerId).length;
  if (app.missing && created === 0) return { tone: "warn", label: "File missing", icon: TriangleExclamationPoint };
  if (created === 0) return NOT_STARTED;
  if (app.running === 0) return { ...containerLamp({ state: "exited", health: null }), label: "Stopped" };
  if (app.running < app.services.length) return { tone: "warn", label: `${app.running} of ${app.services.length} running`, icon: CircleDashed };
  const unhealthy = app.services.some((s) => s.health === "unhealthy");
  return unhealthy ? { tone: "danger", label: "Unhealthy", icon: TriangleExclamationPoint } : containerLamp({ state: "running", health: null });
}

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

  const run = (app: Pick<AppSummary, "name" | "file">, action: AppAction, removeVolumes = false) => {
    const [verb, done] = VERBS[action];
    runTask(engine, `${verb} ${app.name}`, (id, onOutput) => api.appJob(engine, { action, name: app.name, file: app.file, removeVolumes }, id, onOutput), {
      title: `${done} ${app.name}`,
      action: action === "down" ? undefined : { label: "View App", href: `/apps/${encodeURIComponent(app.name)}` },
      invalidate: ["apps", "containers", "networks", "volumes", "images"],
    });
  };

  /** The action running on an app right now, if any; its last line says what it's doing. */
  const busy = (name: string) => {
    const job = jobs.find((j) => j.kind === "task" && j.status === "running" && Object.values(VERBS).some(([verb]) => j.title === `${verb} ${name}`));
    if (!job) return null;
    const last = job.output.at(-1);
    return { title: job.title, step: last?.replace(" | ", ": ") ?? null };
  };

  const openFile = async (path?: string) => {
    const picked =
      path ??
      (await open({ title: "Open a compose file", filters: [{ name: "Compose file", extensions: ["yaml", "yml"] }] }).then((p) => (typeof p === "string" ? p : null)));
    if (!picked) return;
    try {
      const project = await api.appOpen(engine, picked);
      void queryClient.invalidateQueries({ queryKey: [engine, "apps"] });
      navigate(`/apps/${encodeURIComponent(project.name)}`);
    } catch (e) {
      notify({ tone: "danger", title: "Quayside can't open that as an app", description: (e as { message: string }).message }, "failure");
    }
  };

  const remove = async (app: Pick<AppSummary, "name" | "file">, withVolumes = false) => {
    const ok = await confirm({
      title: withVolumes ? `Remove ${app.name} and its data?` : `Remove ${app.name}?`,
      body: withVolumes
        ? "Its containers, networks and volumes are deleted, including any data in those volumes. Images and the compose file stay. This can't be undone."
        : "Its containers and networks are deleted. Volumes keep their data, and starting the app again recreates everything else.",
      confirmLabel: withVolumes ? "Remove App and Data" : "Remove App",
    });
    if (ok) run(app, "down", withVolumes);
  };

  const forget = async (app: AppSummary) => {
    await api.appForget(engine, app.name);
    void queryClient.invalidateQueries({ queryKey: [engine, "apps"] });
  };

  return { run, openFile, remove, forget, busy };
}

function firstWebPort(services: AppService[]) {
  for (const s of services) {
    if (s.state !== "running") continue;
    for (const p of s.ports) {
      const url = portUrl(p);
      if (url) return url;
    }
  }
  return null;
}

/** Service names as small state dots, so a glance shows which part of an app is down. */
function ServiceDots({ services }: { services: AppService[] }) {
  const shown = services.slice(0, 6);
  return (
    <span className="app-services">
      {shown.map((s) => {
        const lamp = s.state ? containerLamp({ state: s.state, health: s.health }) : NOT_STARTED;
        return (
          <span key={s.name} className="app-service" data-tone={lamp.tone} title={`${s.name}: ${lamp.label}`} translate="no">
            <span className="app-dot" aria-hidden="true" />
            {s.name}
            <span className="visually-hidden">, {lamp.label}</span>
          </span>
        );
      })}
      {services.length > shown.length && <span className="subtle">+{services.length - shown.length}</span>}
    </span>
  );
}

export function AppsPage() {
  const navigate = useNavigate();
  const { data, isPending, error, refetch, isRefetching } = useApps();
  const actions = useAppActions();
  const all = data ?? [];
  const list = useListState<"name" | "status" | "services">({ sort: "name" });
  const dragging = useFileDrop((path) => void actions.openFile(path));

  const visible = useMemo(
    () =>
      sortBy(
        all.filter((a) => matches(list.query, a.name, a.dir ?? "", ...a.services.map((s) => s.name))),
        list.sort,
        { name: (a) => a.name, status: (a) => a.running, services: (a) => a.services.length },
      ),
    [all, list.query, list.sort],
  );

  const layout = useColumnLayout("apps", APP_COLUMNS, visible);
  const columns = layout.columns;
  return (
    <div className="page apps-page">
      {dragging && (
        <div className="drop-zone" aria-hidden="true">
          <span className="drop-zone-card">
            <Blocks size={28} />
            <strong>Drop to open the app</strong>
            <span>A compose.yaml, or a folder with one in it.</span>
          </span>
        </div>
      )}
      <header className="page-header">
        <div className="page-title">
          <PageHeading>Apps</PageHeading>
          {data && <span className="page-meta">{pluralize(all.length, "app")}</span>}
        </div>
        <div className="header-actions">
          <Button variant="quiet" icon={Rocket} onPress={() => navigate("/deploy")}>
            Publish from Aspire…
          </Button>
          <Button variant="primary" icon={FileStack} onPress={() => void actions.openFile()}>
            Open Compose File…
          </Button>
        </div>
      </header>

      {all.length > 0 && (
        <div className="toolbar" role="search">
          <SearchFilter label="Filter apps" value={list.query} onChange={list.setQuery} placeholder="Filter by app, folder or service…" />
        </div>
      )}

      <div ref={layout.ref} style={{ minWidth: 0 }}>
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
                <Button variant="primary" icon={FileStack} onPress={() => void actions.openFile()}>
                  Open Compose File…
                </Button>
              }
            >
              An app is a set of services described in a compose.yaml. Open one, or drop it anywhere on this page, to start, stop and watch the whole stack together. Building with
              Aspire? Publish your AppHost from Deploy and run it here.
            </EmptyState>
          }
        >
          <TableFrame {...layout.containerProps}>
            <Table aria-label="Apps" className="table apps-table" sortDescriptor={list.sort} onSortChange={list.setSort} onRowAction={(key) => navigate(`/apps/${encodeURIComponent(String(key))}`)}>
              <TableHeader columns={columns} dependencies={[layout.columnProps]}>
                {(col) => (
                  <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className} allowsSorting={col.id !== "actions"} isRowHeader={col.id === "name"}>
                    {col.id === "actions" ? <span className="visually-hidden">{col.label}</span> : col.label}
                  </SortableColumn>
                )}
              </TableHeader>
              <TableBody items={visible.map((a) => ({ ...a, id: a.name }))} dependencies={[columns]}>
                {(app) => {
                  const working = actions.busy(app.name);
                  const lamp: LampSpec = working ? { tone: "info", label: `${working.title.replace(` ${app.name}`, "")}…`, icon: LoaderCircle, spin: true } : appLamp(app);
                  const created = app.services.some((s) => s.containerId);
                  const allUp = created && app.running >= app.services.length;
                  const web = firstWebPort(app.services);
                  return (
                    <Row id={app.name} columns={columns} className="react-aria-Row row-enter">
                      {(col) => {
                        switch (col.id) {
                          case "name":
                            return (
                              <Cell textValue={app.name}>
                                <span className="build-cell">
                                  <span className="app-name-line">
                                    <Link className="cell-title cell-link mono" href={`/apps/${encodeURIComponent(app.name)}`} translate="no">
                                      {app.name}
                                    </Link>
                                    {isAspireOutput(app.file) && (
                                      <span className="app-origin" title="Published by Aspire">
                                        <Rocket size={11} aria-hidden="true" /> Aspire
                                      </span>
                                    )}
                                  </span>
                                  {app.dir && (
                                    <span className="build-context mono" title={app.file ?? app.dir} translate="no">
                                      {app.dir}
                                    </span>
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
                            return (
                              <Cell textValue={app.services.map((s) => s.name).join(", ")}>
                                <ServiceDots services={app.services} />
                              </Cell>
                            );
                          default:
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
                                      { id: "restart", label: "Restart", icon: RotateCw, disabled: !created },
                                      { id: "pull", label: "Pull Images", icon: Download, disabled: !app.file },
                                      ...(app.dir ? [{ id: "folder", label: "Show in Folder", icon: FolderOpen }] : []),
                                      ...(created
                                        ? [{ id: "remove", label: "Remove…", icon: Trash, danger: true, separatorBefore: true }]
                                        : [{ id: "forget", label: "Forget", icon: Trash, separatorBefore: true }]),
                                    ]}
                                    onAction={(id) => {
                                      if (id === "browse" && web) openPort(web);
                                      else if (id === "restart") actions.run(app, "restart");
                                      else if (id === "pull") actions.run(app, "pull");
                                      else if (id === "folder" && app.file) void revealItemInDir(app.file);
                                      else if (id === "remove") void actions.remove(app);
                                      else if (id === "forget") void actions.forget(app);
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
        </ListStates>
      </div>
    </div>
  );
}

// ───────────── Merged logs ─────────────

/** Every service's log in one stream, in time order, each line tagged with its service. */
function AppLogs({ name, services }: { name: string; services: AppService[] }) {
  const sources = useMemo(
    () => services.flatMap((s, i) => (s.containerId ? [{ id: s.containerId, name: s.name, state: s.state, color: i % 8 }] : [])),
    [services],
  );
  if (sources.length === 0) return <EmptyState title="Nothing to show yet">Start the app, and every service's output streams here together.</EmptyState>;
  return <Logs sources={sources} label={name} initialTail={300} emptyText="Waiting for output…" />;
}

// ───────────── Detail ─────────────

function ServicesTable({ app, project }: { app: AppSummary; project: ComposeProject | undefined }) {
  const navigate = useNavigate();
  const layout = useColumnLayout("app-services", SERVICE_COLUMNS, app.services);
  const columns = layout.columns;
  return (
    <TableFrame ref={layout.ref} {...layout.containerProps}>
      <Table
        aria-label={`Services in ${app.name}`}
        className="table"
        onRowAction={(key) => {
          const s = app.services.find((x) => x.name === key);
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
        <TableBody items={app.services.map((s) => ({ ...s, id: s.name }))} dependencies={[columns, project]}>
          {(s) => {
            const def = project?.services.find((d) => d.name === s.name);
            const lamp = s.state ? containerLamp({ state: s.state, health: s.health }) : NOT_STARTED;
            const waitsFor = def?.dependsOn.map((d) => d.service) ?? [];
            return (
              <Row id={s.name} columns={columns} className="react-aria-Row">
                {(col) => {
                  switch (col.id) {
                    case "name":
                      return (
                        <Cell textValue={s.name}>
                          <span className="build-cell">
                            {s.containerId ? (
                              <Link className="cell-title cell-link mono" href={`/containers/${encodeURIComponent(s.containerId)}`} translate="no">
                                {s.name}
                              </Link>
                            ) : (
                              <span className="cell-title mono" translate="no">
                                {s.name}
                              </span>
                            )}
                            {waitsFor.length > 0 && <span className="build-context">After {waitsFor.join(", ")}</span>}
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
                            {def?.build ? (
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
                          <Ports ports={s.ports} running={s.state === "running"} />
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
  const tab = params.get("tab") ?? "graph";

  if (apps.isPending) {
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
  const lamp: LampSpec = working ? { tone: "info", label: `${working.title.replace(` ${name}`, "")}…`, icon: LoaderCircle, spin: true } : appLamp(app);
  const created = app.services.some((s) => s.containerId);
  const allUp = created && app.running >= app.services.length;
  const web = firstWebPort(app.services);
  const p = project.data;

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
              {working?.step ? (
                <MetaItem>
                  <span className="app-step" aria-live="polite" translate="no">
                    {working.step}
                  </span>
                </MetaItem>
              ) : (
                <MetaItem>{pluralize(app.services.length, "service")}</MetaItem>
              )}
              {p && p.skipped.length > 0 && <MetaItem title={p.skipped.join(", ")}>{pluralize(p.skipped.length, "profile service")} skipped</MetaItem>}
            </>
          }
          actions={
            <>
              {created && <IconButton icon={Trash} label={`Remove ${name}`} tooltip="Remove app" isDisabled={!!working} onPress={() => void actions.remove(app)} />}
              <ButtonGroup label="App lifecycle">
                <Button icon={StopIcon} isDisabled={app.running === 0 || !!working} onPress={() => actions.run(app, "stop")}>
                  Stop
                </Button>
                <Button icon={RotateCw} isDisabled={!created || !!working} onPress={() => actions.run(app, "restart")}>
                  Restart
                </Button>
                {app.file && (
                  <Button icon={RefreshCw} isDisabled={!!working} onPress={() => actions.run(app, "up")}>
                    {created ? "Apply Changes" : "Start"}
                  </Button>
                )}
              </ButtonGroup>
              {allUp && web ? (
                <Button variant="primary" icon={ExternalLink} onPress={() => openPort(web)}>
                  Open in Browser
                </Button>
              ) : (
                <Button variant="primary" icon={PlayIcon} isDisabled={allUp || (!app.file && !created) || !!working} onPress={() => actions.run(app, app.file ? "up" : "start")}>
                  Start
                </Button>
              )}
            </>
          }
        />
        <Facts label={`About ${name}`}>
          {app.file && (
            <Fact icon={FileText} label="Compose file" wide action={<CopyButton value={app.file} label="Copy compose file path" />}>
              <span className="mono truncate fact-line" title={app.file} translate="no">
                {app.file}
              </span>
            </Fact>
          )}
          <Fact icon={Blocks} label="Services">
            {app.services.map((s) => s.name).join(", ")}
          </Fact>
          {p && (
            <Fact icon={NetworkIcon} label="Networks">
              <span className="mono truncate fact-line" translate="no">
                {p.networks.map((n) => n.name).join(", ") || "—"}
              </span>
            </Fact>
          )}
          {p && (
            <Fact icon={HardDrive} label="Volumes">
              <span className="mono truncate fact-line" translate="no">
                {p.volumes.map((v) => v.name).join(", ") || <span className="subtle">None</span>}
              </span>
            </Fact>
          )}
        </Facts>
      </Collapsible>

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
              Services ({app.services.length})
            </Tab>
            <Tab id="logs" className="tab">
              Logs
            </Tab>
            <Tab id="network" className="tab">
              Network
            </Tab>
            {p && (
              <Tab id="file" className="tab">
                Compose File
              </Tab>
            )}
          </TabList>
          <FocusToggle expanded={focus.expanded} onToggle={focus.toggle} />
        </div>
        <TabPanel id="graph" className="tab-panel">
          <ServiceGraph app={app} project={p} />
        </TabPanel>
        <TabPanel id="services" className="tab-panel">
          <ServicesTable app={app} project={p} />
        </TabPanel>
        <TabPanel id="logs" className="tab-panel">
          <AppLogs name={app.name} services={app.services} />
        </TabPanel>
        <TabPanel id="network" className="tab-panel">
          <AppNetworkPanel name={app.name} />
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
      </Tabs>
    </div>
  );
}
