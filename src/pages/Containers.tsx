import { NoResults } from "../components/NoResults";
import { Bug, ChevronRight, Ellipsis, Eraser, RotateCw, ScrollText, Sparkles, Trash, Zap, Pause, Copy, TriangleExclamationPoint } from "lucide-react";
import { containerTrouble, openAssist, TROUBLE_LABEL, useAiOn } from "../lib/ai";
import { useCallback, useMemo, useState } from "react";
import { Button as AriaButton, Cell, Link, Row, Table, TableBody, TableHeader } from "react-aria-components";
import { useNavigate } from "react-router";
import { ContainerArt } from "../components/art";
import { containerOpsMenu, runContainerOp } from "../components/ContainerOps";
import { containerLamp, IdCode, Lamp, Ports, statusText } from "../components/status";
import { ActionMenu, Banner, Button, EmptyState, IconButton, PlayIcon, SearchFilter, Segmented, SkeletonRows, StopIcon, type MenuAction } from "../components/ui";
import { RefreshButton } from "../components/RefreshButton";
import { api, engineCli, supportOf, type Container, type ContainerAction, type ContainerStats, type EngineErrorPayload } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind, useEngine } from "../lib/engine";
import { formatBytes, formatDateTime, formatPercent, formatRelative, pluralize } from "../lib/format";
import { matches, SelectCheckbox, SortableColumn, sortBy, TableFrame, useListState, useSelection } from "../lib/list";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";
import { readJson, writeJson } from "../lib/storage";
import { SelectionBar } from "../components/SelectionBar";
import { useQueryClient } from "@tanstack/react-query";
import { useContainerAction, useContainerPending, useContainers, usePrune, useRemove, useStats } from "../lib/queries";
import { useUi } from "../lib/ui";
import { PageHeading } from "../components/PageHeading";
import { InsightMark } from "../components/InsightMark";
import { topInsightFor, useInsights, type Insight } from "../lib/insights";
import { useContainersGpus, type ContainerGpus } from "../lib/gpus";
import { GpuChip } from "../components/GpuChip";
import { checkForContainer, hasUpdate, useImageUpdates, type UpdateCheck } from "../lib/imageUpdateResults";

type ColumnId = "select" | "state" | "name" | "image" | "ports" | "cpu" | "memory" | "created" | "actions";

const columnOrder: (ColumnSpec & { id: ColumnId; label: string; className: string; sortable: boolean })[] = [
  { id: "select", label: "Select", className: "col-select", sortable: false, fixed: true },
  { id: "state", label: "State", className: "col-state", sortable: true, min: 96, max: 180, keep: true },
  { id: "name", label: "Name", className: "col-name", sortable: true, min: 136, max: 320, grow: 1, keep: true },
  { id: "image", label: "Image", className: "col-image", sortable: true, min: 120, max: 340, grow: 1, hide: 1 },
  { id: "ports", label: "Ports", className: "col-ports", sortable: false, min: 96, max: 240, hide: 3, keep: true },
  { id: "cpu", label: "CPU", className: "col-cpu", sortable: true, min: 64, hide: 4, keep: true },
  { id: "memory", label: "Memory", className: "col-memory", sortable: true, min: 80, hide: 2, keep: true },
  { id: "created", label: "Created", className: "col-created", sortable: true, min: 96, hide: 5, keep: true },
  { id: "actions", label: "Actions", className: "col-actions", sortable: false, fixed: true },
];

const stateRank: Record<Container["state"], number> = { running: 0, restarting: 1, paused: 2, created: 3, removing: 4, exited: 5, dead: 6, unknown: 7 };
const isActive = (c: Container) => c.state === "running" || c.state === "restarting" || c.state === "paused";

const pendingLabels: Partial<Record<ContainerAction, string>> = {
  start: "Starting…",
  stop: "Stopping…",
  restart: "Restarting…",
  kill: "Killing…",
  pause: "Pausing…",
  unpause: "Resuming…",
};

function useContainerCommands() {
  const action = useContainerAction();
  const remove = useRemove("container");
  const { confirm } = useUi();
  const { activeInfo } = useEngine();
  const navigate = useNavigate();
  const pause = supportOf(activeInfo, "containers.pause");
  const aiOn = useAiOn();

  const menuFor = (c: Container): MenuAction[] => {
    const trouble = aiOn ? containerTrouble(c) : null;
    return [
    { id: "logs", label: "View Logs", icon: ScrollText },
    { id: "debug", label: "Debug Shell", icon: Bug, disabled: c.state !== "running" },
    ...(trouble ? [{ id: "explain", label: TROUBLE_LABEL[trouble], icon: Sparkles }] : []),
    { id: "restart", label: "Restart", icon: RotateCw, disabled: !isActive(c) },
    ...(c.state === "paused"
      ? [{ id: "unpause", label: "Resume", icon: PlayIcon }]
      : [
          {
            id: "pause",
            label: "Pause",
            icon: Pause,
            disabled: c.state !== "running" || pause?.support === "unsupported",
            hint: pause?.support === "unsupported" ? `Not on ${activeInfo?.displayName}` : undefined,
          },
        ]),
    { id: "kill", label: "Kill", icon: Zap, disabled: !isActive(c) },
    ...containerOpsMenu(activeInfo),
    { id: "copy", label: "Copy ID", icon: Copy, separatorBefore: true },
    { id: "remove", label: "Remove…", icon: Trash, danger: true, separatorBefore: true },
    ];
  };

  const run = async (c: Container, id: string) => {
    if (runContainerOp(c, id)) return;
    switch (id) {
      case "explain": {
        const trouble = containerTrouble(c) ?? "stopped";
        const engine = activeInfo?.kind;
        if (engine) openAssist({ label: TROUBLE_LABEL[trouble], subject: c.name, input: () => ({ assist: "container", engine, id: c.id, trouble }) });
        return;
      }
      case "logs":
        navigate(`/containers/${encodeURIComponent(c.id)}?tab=logs`);
        return;
      case "debug":
        navigate(`/containers/${encodeURIComponent(c.id)}?tab=terminal&debug=1`);
        return;
      case "copy":
        await navigator.clipboard.writeText(c.id);
        return;
      case "remove": {
        const running = isActive(c);
        const ok = await confirm({
          title: `Remove ${c.name}?`,
          body: running
            ? "It's running. Quayside stops it, then deletes the container and its writable layer. Named volumes and the image are kept."
            : "The container and its writable layer are deleted. Named volumes and the image are kept.",
          confirmLabel: running ? "Stop and Remove" : "Remove Container",
        });
        if (ok) remove.mutate({ id: c.id, name: c.name, force: running });
        return;
      }
      default:
        action.mutate({ id: c.id, name: c.name, action: id as ContainerAction });
    }
  };

  const pending = useContainerPending();
  const pendingFor = (c: Container): string | null => {
    const what = pending.get(c.id);
    if (!what) return null;
    return what === "remove" ? "Removing…" : (pendingLabels[what] ?? null);
  };

  const commands = { menuFor, run, pendingFor, toggle: (c: Container) => action.mutate({ id: c.id, name: c.name, action: isActive(c) ? "stop" : "start" }) };
  // Table rows keep their cells until the commands change, so they change only when what they read does.
  // eslint-disable-next-line react-hooks/exhaustive-deps -- `mutate` never changes, and the map is new each render.
  return useMemo(() => commands, [action.mutate, remove.mutate, confirm, activeInfo, navigate, aiOn, [...pending].join()]);
}

function ContainerTable({
  label,
  containers,
  layout,
  stats,
  commands,
  sort,
  onSortChange,
  selection,
  markFor,
  gpusOf,
  updateFor,
}: {
  label: string;
  containers: Container[];
  layout: ReturnType<typeof useColumnLayout<(typeof columnOrder)[number]>>;
  stats: (id: string) => ContainerStats | undefined;
  commands: ReturnType<typeof useContainerCommands>;
  sort: ReturnType<typeof useListState>["sort"];
  onSortChange: ReturnType<typeof useListState>["setSort"];
  selection: ReturnType<typeof useSelection>;
  /** The insight worth marking on a row, if any. */
  markFor: (id: string) => Insight | null;
  /** The GPUs a container has, if any. */
  gpusOf: (id: string) => ContainerGpus | undefined;
  /** The update published for the container's image, if there's one. */
  updateFor: (c: Container) => UpdateCheck | null;
}) {
  const [now] = useState(() => Date.now());
  const navigate = useNavigate();
  const engine = useActiveKind();
  const columns = layout.columns;
  return (
    <TableFrame {...layout.containerProps}>
      <Table
        aria-label={label}
        className="table"
        sortDescriptor={sort}
        onSortChange={onSortChange}
        {...selection.tableProps(containers.map((c) => c.id))}
        onRowAction={(key) => navigate(`/containers/${encodeURIComponent(String(key))}`)}
      >
        <TableHeader columns={columns} dependencies={[layout.columnProps]}>
          {(col) =>
            col.id === "select" ? (
              <SortableColumn id={col.id} className={col.className} {...layout.columnProps(col.id)}>
                <SelectCheckbox label={`Select all in ${label}`} />
              </SortableColumn>
            ) : col.id === "actions" ? (
              <SortableColumn id={col.id} className={col.className} {...layout.columnProps(col.id)}>
                <span className="visually-hidden">{col.label}</span>
              </SortableColumn>
            ) : (
              <SortableColumn id={col.id} className={col.className} allowsSorting={col.sortable} isRowHeader={col.id === "name"} {...layout.columnProps(col.id)}>
                {col.label}
              </SortableColumn>
            )
          }
        </TableHeader>
        <TableBody items={containers} dependencies={[columns, stats, commands, markFor, gpusOf, updateFor]}>
          {(c) => {
            const pending = commands.pendingFor(c);
            const lamp = pending ? { tone: "warn" as const, label: pending, icon: RotateCw, spin: true } : containerLamp(c);
            const s = c.state === "running" ? stats(c.id) : undefined;
            const active = isActive(c);
            const gpus = gpusOf(c.id);
            const mark = markFor(c.id);
            const update = updateFor(c);
            return (
              // React Aria keeps a row's cells until its container or one of these changes, so list everything they show.
              <Row id={c.id} columns={columns} className="react-aria-Row row-enter" dependencies={[s, pending, mark, gpus, engine, commands, update]}>
                {(col) => {
                  switch (col.id) {
                    case "select":
                      return (
                        <Cell>
                          <SelectCheckbox label={`Select ${c.name}`} />
                        </Cell>
                      );
                    case "state":
                      return (
                        <Cell>
                          <span className="cell-primary">
                            <Lamp spec={lamp} />
                            <span className="cell-sub">{statusText(c.status)}</span>
                          </span>
                        </Cell>
                      );
                    case "name":
                      return (
                        <Cell textValue={c.name}>
                          <span className="cell-primary">
                            {/* The mark sits beside the name rather than under it, so the two links don't crowd each other's target. */}
                            <span className="cell-title-line">
                              <Link className="cell-title" href={`/containers/${encodeURIComponent(c.id)}`} style={{ color: "var(--ink)", textDecoration: "none" }}>
                                <span title={c.name}>{c.name}</span>
                              </Link>
                              <InsightMark insight={mark} />
                            </span>
                            <span className="cell-sub">
                              {c.composeService ? `${c.composeService} · ` : ""}
                              <IdCode id={c.id} length={8} />
                              <GpuChip gpus={gpus} engine={engine} />
                            </span>
                          </span>
                        </Cell>
                      );
                    case "image":
                      return (
                        <Cell textValue={update ? `${c.image}, update available` : c.image}>
                          <span className="image-cell">
                            <span className="mono truncate" title={c.image} translate="no">
                              {c.image}
                            </span>
                            {update && (
                              <Link
                                className="update-chip stencil"
                                href={`/images/${encodeURIComponent(update.reference)}?tab=updates`}
                                aria-label={`Update available for ${update.reference}, review it`}
                              >
                                Update
                              </Link>
                            )}
                          </span>
                        </Cell>
                      );
                    case "ports":
                      return (
                        <Cell>
                          <Ports ports={c.ports} max={2} running={c.state === "running"} />
                        </Cell>
                      );
                    case "cpu":
                      return <Cell className="react-aria-Cell num">{s ? formatPercent(s.cpuPercent) : <span className="subtle">—</span>}</Cell>;
                    case "memory":
                      return (
                        <Cell className="react-aria-Cell num" textValue={s ? formatBytes(s.memoryUsedBytes) : "—"}>
                          {s ? <span title={`${formatBytes(s.memoryUsedBytes)} of ${formatBytes(s.memoryLimitBytes)}`}>{formatBytes(s.memoryUsedBytes)}</span> : <span className="subtle">—</span>}
                        </Cell>
                      );
                    case "created":
                      return (
                        <Cell textValue={formatDateTime(c.createdAt)}>
                          <span className="muted num" title={formatDateTime(c.createdAt)}>
                            {formatRelative(c.createdAt, now)}
                          </span>
                        </Cell>
                      );
                    default:
                      return (
                        <Cell>
                          <span className="cell-actions">
                            <IconButton
                              size="sm"
                              label={active ? `Stop ${c.name}` : `Start ${c.name}`}
                              tooltip={active ? "Stop" : "Start"}
                              icon={active ? StopIcon : PlayIcon}
                              isDisabled={!!pending}
                              onPress={() => commands.toggle(c)}
                            />
                            <ActionMenu
                              label={`Actions for ${c.name}`}
                              actions={commands.menuFor(c)}
                              onAction={(id) => void commands.run(c, id)}
                              trigger={
                                <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={`More actions for ${c.name}`} isDisabled={!!pending}>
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

const EXPANDED_KEY = "quayside.composeCollapsed.v1";

function useCollapsed() {
  const [collapsed, setCollapsed] = useState<Set<string>>(
    () => new Set(readJson<unknown[]>(EXPANDED_KEY, []).filter((p): p is string => typeof p === "string")),
  );
  const toggle = (project: string) =>
    setCollapsed((prev) => {
      const next = new Set(prev);
      if (next.has(project)) next.delete(project);
      else next.add(project);
      writeJson(EXPANDED_KEY, [...next]);
      return next;
    });
  return { collapsed, toggle };
}

export function ContainersPage() {
  const { data, isPending, error, refetch, isRefetching } = useContainers();
  const anyRunning = (data ?? []).some((c) => c.state === "running");
  const stats = useStats(anyRunning);
  const commands = useContainerCommands();
  const action = useContainerAction();
  const pending = useContainerPending();
  const prune = usePrune("containers");
  const { openPull, confirm } = useUi();
  const { activeInfo } = useEngine();
  const { notify } = useActivity();
  const list = useListState<ColumnId>({ sort: "state" });
  const { collapsed, toggle } = useCollapsed();
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const selection = useSelection((data ?? []).map((c) => c.id));
  const ids = useMemo(() => (data ?? []).map((c) => c.id), [data]);
  const gpusOf = useContainersGpus(ids);
  const [bulkPending, setBulkPending] = useState<string | null>(null);

  const all = data ?? [];
  const running = all.filter((c) => c.state === "running").length;
  const stopped = all.filter((c) => !isActive(c)).length;

  const visible = useMemo(() => {
    const filtered = all.filter(
      (c) =>
        (list.filter === "all" || (list.filter === "running" ? isActive(c) : !isActive(c))) &&
        matches(list.query, c.name, c.image, c.id, c.composeProject, c.composeService),
    );
    return sortBy(filtered, list.sort, {
      state: (c) => `${stateRank[c.state]}-${c.name}`,
      name: (c) => c.name,
      image: (c) => c.image,
      cpu: (c) => stats.find(c.id)?.cpuPercent ?? -1,
      memory: (c) => stats.find(c.id)?.memoryUsedBytes ?? -1,
      created: (c) => c.createdAt,
    });
  }, [all, list.filter, list.query, list.sort, stats.find]);

  const groups = useMemo(() => {
    const map = new Map<string, Container[]>();
    const standalone: Container[] = [];
    for (const c of visible) {
      if (c.composeProject) map.set(c.composeProject, [...(map.get(c.composeProject) ?? []), c]);
      else standalone.push(c);
    }
    return { projects: [...map.entries()].sort(([a], [b]) => a.localeCompare(b)), standalone };
  }, [visible]);

  const groupAction = (project: string, members: Container[], verb: "start" | "stop") => {
    const targets = members.filter((c) => !pending.has(c.id) && (verb === "stop" ? isActive(c) : !isActive(c)));
    for (const c of targets) action.mutate({ id: c.id, name: c.name, action: verb });
    if (targets.length > 0) notify({ tone: "info", title: `${verb === "stop" ? "Stopping" : "Starting"} ${pluralize(targets.length, "container")} in ${project}` }, "info");
  };

  const cleanUp = async () => {
    const ok = await confirm({
      title: `Remove ${pluralize(stopped, "stopped container")}?`,
      body: "Every container that isn't running is deleted, along with its writable layer. Named volumes and images are kept.",
      confirmLabel: "Remove Stopped Containers",
    });
    if (ok) prune.mutate();
  };

  const measured = useMemo(() => [visible, stats.find], [visible, stats.find]);
  const layout = useColumnLayout("containers", columnOrder, measured, visible.map((c) => c.id).join(","));
  const insights = useInsights().shown;
  const markFor = useCallback((id: string) => topInsightFor(insights, { container: id }), [insights]);
  const updates = useImageUpdates();
  const updateFor = useCallback((c: Container) => {
    const found = checkForContainer(updates.data, c.image);
    return hasUpdate(found) ? found : null;
  }, [updates.data]);
  const tableProps = { layout, stats: stats.find, commands, sort: list.sort, onSortChange: list.setSort, selection, markFor, gpusOf, updateFor };

  const bulk = async (verb: "start" | "stop" | "restart" | "remove") => {
    const chosen = all.filter((c) => selection.selected.has(c.id));
    const targets = chosen.filter((c) => (verb === "start" ? !isActive(c) : verb === "remove" ? true : isActive(c)));
    if (targets.length === 0) {
      notify({ tone: "info", title: verb === "start" ? "They're all running already" : "None of them are running" }, "info");
      return;
    }
    if (verb === "remove") {
      const names = targets.slice(0, 4).map((c) => c.name).join(", ") + (targets.length > 4 ? `, and ${targets.length - 4} more` : "");
      const ok = await confirm({
        title: `Remove ${pluralize(targets.length, "container")}?`,
        body: `${names}. Running ones are stopped first. Each container's writable layer is deleted; named volumes and images are kept.`,
        confirmLabel: `Remove ${pluralize(targets.length, "Container")}`,
      });
      if (!ok) return;
    }
    setBulkPending(verb);
    const results = await Promise.allSettled(
      targets.map((c) => (verb === "remove" ? api.remove(engine, "container", c.id, isActive(c)) : api.containerAction(engine, c.id, verb))),
    );
    setBulkPending(null);
    for (const key of verb === "remove" ? ["containers", "apps", "images", "volumes"] : ["containers"]) void queryClient.invalidateQueries({ queryKey: [engine, key] });
    const past = { start: "Started", stop: "Stopped", restart: "Restarted", remove: "Removed" }[verb];
    const failed = results.flatMap((r, i) => (r.status === "rejected" ? [`${targets[i].name}: ${(r.reason as EngineErrorPayload).message}`] : []));
    if (failed.length === 0) notify({ tone: "ok", title: `${past} ${pluralize(targets.length, "container")}` }, "success");
    else
      notify(
        { tone: "danger", title: `${past} ${targets.length - failed.length} of ${pluralize(targets.length, "container")}`, description: failed.join("\n") },
        "failure",
      );
    if (verb === "remove" && failed.length === 0) selection.clear();
  };

  return (
    <div className="page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading>Containers</PageHeading>
          {data && (
            <span className="page-meta" aria-live="polite">
              {running} running · {pluralize(all.length, "container")}
            </span>
          )}
        </div>
        <div className="header-actions">
          <RefreshButton list="containers" />
          <Button icon={Eraser} variant="quiet" isDisabled={stopped === 0 || prune.isPending} isPending={prune.isPending} onPress={cleanUp}>
            Remove Stopped
          </Button>
        </div>
      </header>

      {all.length > 0 && (
        <div className="toolbar" role="search">
          <SearchFilter label="Filter containers" value={list.query} onChange={list.setQuery} placeholder="Filter by name, image or project…" />
          <Segmented
            label="Show"
            value={list.filter as "all" | "running" | "stopped"}
            onChange={list.setFilter}
            options={[
              { id: "all", label: "All" },
              { id: "running", label: "Running" },
              { id: "stopped", label: "Stopped" },
            ]}
          />
          <span className="toolbar-spacer" />
          {stats.isError && (
            <span className="subtle" role="status">
              Live usage is unavailable right now.
            </span>
          )}
        </div>
      )}

      <div ref={layout.ref} style={{ display: "grid", gap: "var(--s5)", minWidth: 0 }}>
        {isPending ? (
          <SkeletonRows label="Loading containers" header />
        ) : error ? (
          <Banner
            tone="danger"
            icon={TriangleExclamationPoint}
            title={`Couldn't list containers from ${activeInfo?.displayName ?? "the engine"}`}
            actions={
              <Button size="sm" isPending={isRefetching} onPress={() => void refetch()}>
                Try Again
              </Button>
            }
          >
            {error.message}
          </Banner>
        ) : all.length === 0 ? (
          <EmptyState
            art={<ContainerArt />}
            title="No containers yet"
            actions={
              <Button variant="primary" onPress={() => openPull()}>
                Pull an Image
              </Button>
            }
          >
            Containers you run with <span className="mono">{engineCli[activeInfo?.kind ?? "wslc"]} run</span> or Compose appear here with their state, ports and live usage.
          </EmptyState>
        ) : visible.length === 0 ? (
          <NoResults what="containers" query={list.query} onClear={list.clear} clearLabel="Clear Filters" />
        ) : (
          <>
            {groups.projects.map(([project, members]) => {
              const isOpen = !collapsed.has(project);
              const up = members.filter(isActive).length;
              const groupBusy = members.some((c) => pending.has(c.id));
              const panelId = `compose-${project}`;
              return (
                <section key={project} className="group bay" data-open={isOpen || undefined} aria-label={`Compose project ${project}`}>
                  <div className="group-head">
                    <AriaButton className="group-toggle" aria-expanded={isOpen} aria-controls={panelId} onPress={() => toggle(project)}>
                      <ChevronRight className="group-chevron" size={14} aria-hidden="true" />
                      <span className="stencil" translate="no">
                        {project}
                      </span>
                    </AriaButton>
                    <span className="group-meta">
                      {up} of {pluralize(members.length, "container")} running
                    </span>
                    <span className="toolbar-spacer" />
                    <Button size="sm" variant="quiet" icon={PlayIcon} isDisabled={up === members.length || groupBusy} onPress={() => groupAction(project, members, "start")}>
                      Start All
                    </Button>
                    <Button size="sm" variant="quiet" icon={StopIcon} isDisabled={up === 0 || groupBusy} onPress={() => groupAction(project, members, "stop")}>
                      Stop All
                    </Button>
                    <Link className="btn btn-sm btn-quiet" href={`/apps/${encodeURIComponent(project)}`}>
                      View App
                    </Link>
                  </div>
                  <div id={panelId} hidden={!isOpen}>
                    {isOpen && <ContainerTable label={`${project} containers`} containers={members} {...tableProps} />}
                  </div>
                </section>
              );
            })}
            {groups.standalone.length > 0 && (
              <section className={groups.projects.length > 0 ? "group bay" : "group"} data-open aria-label="Standalone containers">
                {groups.projects.length > 0 && (
                  <div className="group-head">
                    <span className="stencil" style={{ paddingLeft: "var(--s2)" }}>
                      Standalone
                    </span>
                    <span className="group-meta">{pluralize(groups.standalone.length, "container")}</span>
                  </div>
                )}
                <ContainerTable label="Containers" containers={groups.standalone} {...tableProps} />
              </section>
            )}
          </>
        )}
      </div>
      <SelectionBar count={selection.count} noun="container" onClear={selection.clear}>
        <Button size="sm" icon={PlayIcon} isPending={bulkPending === "start"} isDisabled={!!bulkPending} onPress={() => void bulk("start")}>
          Start
        </Button>
        <Button size="sm" icon={StopIcon} isPending={bulkPending === "stop"} isDisabled={!!bulkPending} onPress={() => void bulk("stop")}>
          Stop
        </Button>
        <Button size="sm" icon={RotateCw} isPending={bulkPending === "restart"} isDisabled={!!bulkPending} onPress={() => void bulk("restart")}>
          Restart
        </Button>
        <Button size="sm" icon={Trash} isPending={bulkPending === "remove"} isDisabled={!!bulkPending} onPress={() => void bulk("remove")}>
          Remove…
        </Button>
      </SelectionBar>
    </div>
  );
}
