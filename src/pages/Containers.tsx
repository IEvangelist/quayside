import { NoResults } from "../components/NoResults";
import { Bug, ChevronRight, Ellipsis, Eraser, LayoutTemplate, RotateCw, ScrollText, Sparkles, Trash, Zap, Pause, Copy, TriangleExclamationPoint } from "lucide-react";
import { containerTrouble, openAssist, TROUBLE_LABEL, useAiOn } from "../lib/ai";
import { useCallback, useMemo, useState } from "react";
import { Button as AriaButton, Cell, Link, Row, Table, TableBody, TableHeader } from "react-aria-components";
import { useNavigate } from "react-router";
import { ContainerArt } from "../components/art";
import { containerOpsMenu, runContainerOp } from "../components/ContainerOps";
import { containerLamp, IdCode, Lamp, Ports, statusText } from "../components/status";
import { ActionMenu, Banner, Button, EmptyState, IconButton, PlayIcon, SearchFilter, Segmented, SkeletonRows, StopIcon, type MenuAction } from "../components/ui";
import { RefreshButton } from "../components/RefreshButton";
import { api, engineCli, supportOf, type Container, type ContainerAction, type EngineErrorPayload } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind, useEngine } from "../lib/engine";
import { formatBytes, formatDateTime, formatPercent, formatRelative } from "../lib/format";
import { T, useT, type Translate } from "../lib/i18n";
import { matches, SelectCheckbox, SortableColumn, sortBy, TableFrame, useListState, useSelection } from "../lib/list";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";
import { readJson, writeJson } from "../lib/storage";
import { SelectionBar } from "../components/SelectionBar";
import { useQueryClient } from "@tanstack/react-query";
import { latestStatsFor, useContainerAction, useContainerPending, useContainers, useLatestStats, useRemove, useStatsSampling, useStatsTick } from "../lib/queries";
import { useCleanup } from "../lib/cleanup";
import { MAIN_LIST } from "../lib/queryDefaults";
import { useUi } from "../lib/ui";
import { PageHeading } from "../components/PageHeading";
import { InsightMark } from "../components/InsightMark";
import { topInsightFor, useInsights, type Insight } from "../lib/insights";
import { useContainersGpus, type ContainerGpus } from "../lib/gpus";
import { GpuChip } from "../components/GpuChip";
import { checkForContainer, hasUpdate, useImageUpdates, type UpdateCheck } from "../lib/imageUpdateResults";
import { DocsButton } from "../components/DocsButton";

type ColumnId = "select" | "state" | "name" | "image" | "ports" | "cpu" | "memory" | "created" | "actions";

const columnOrder: (ColumnSpec & { id: ColumnId; className: string; sortable: boolean })[] = [
  { id: "select", className: "col-select", sortable: false, fixed: true },
  { id: "state", className: "col-state", sortable: true, min: 96, max: 180, keep: true },
  { id: "name", className: "col-name", sortable: true, min: 136, max: 320, grow: 1, keep: true },
  { id: "image", className: "col-image", sortable: true, min: 120, max: 340, grow: 1, hide: 1 },
  { id: "ports", className: "col-ports", sortable: false, min: 96, max: 240, hide: 3, keep: true },
  { id: "cpu", className: "col-cpu", sortable: true, min: 64, hide: 4, keep: true },
  { id: "memory", className: "col-memory", sortable: true, min: 80, hide: 2, keep: true },
  { id: "created", className: "col-created", sortable: true, min: 96, hide: 5, keep: true },
  { id: "actions", className: "col-actions", sortable: false, fixed: true },
];

/** Each column's header; the select column shows its checkbox instead. */
const columnLabels = (t: Translate): Record<Exclude<ColumnId, "select">, string> => ({
  state: t("containers.column.state", "State"),
  name: t("containers.column.name", "Name"),
  image: t("containers.column.image", "Image"),
  ports: t("containers.column.ports", "Ports"),
  cpu: t("containers.column.cpu", "CPU"),
  memory: t("containers.column.memory", "Memory"),
  created: t("containers.column.created", "Created"),
  actions: t("containers.column.actions", "Actions"),
});

const stateRank: Record<Container["state"], number> = { running: 0, restarting: 1, paused: 2, created: 3, removing: 4, exited: 5, dead: 6, unknown: 7 };
const isActive = (c: Container) => c.state === "running" || c.state === "restarting" || c.state === "paused";

const pendingLabels = (t: Translate): Partial<Record<ContainerAction, string>> => ({
  start: t("containers.pending.start", "Starting…"),
  stop: t("containers.pending.stop", "Stopping…"),
  restart: t("containers.pending.restart", "Restarting…"),
  kill: t("containers.pending.kill", "Killing…"),
  pause: t("containers.pending.pause", "Pausing…"),
  unpause: t("containers.pending.unpause", "Resuming…"),
});

type Bulk = "start" | "stop" | "restart" | "remove";

/** What a bulk action did: "Started 3 containers", or "Started 2 of 3 containers" when some failed. */
function bulkResult(t: Translate, verb: Bulk, count: number, done: number): string {
  const some = done < count;
  switch (verb) {
    case "start":
      return some
        ? t("containers.bulk.startedSome", { one: "Started {{done}} of {{count}} container", other: "Started {{done}} of {{count}} containers" }, { count, done })
        : t("containers.bulk.started", { one: "Started {{count}} container", other: "Started {{count}} containers" }, { count });
    case "stop":
      return some
        ? t("containers.bulk.stoppedSome", { one: "Stopped {{done}} of {{count}} container", other: "Stopped {{done}} of {{count}} containers" }, { count, done })
        : t("containers.bulk.stopped", { one: "Stopped {{count}} container", other: "Stopped {{count}} containers" }, { count });
    case "restart":
      return some
        ? t("containers.bulk.restartedSome", { one: "Restarted {{done}} of {{count}} container", other: "Restarted {{done}} of {{count}} containers" }, { count, done })
        : t("containers.bulk.restarted", { one: "Restarted {{count}} container", other: "Restarted {{count}} containers" }, { count });
    case "remove":
      return some
        ? t("containers.bulk.removedSome", { one: "Removed {{done}} of {{count}} container", other: "Removed {{done}} of {{count}} containers" }, { count, done })
        : t("containers.bulk.removed", { one: "Removed {{count}} container", other: "Removed {{count}} containers" }, { count });
  }
}

function useContainerCommands() {
  const t = useT();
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
    { id: "logs", label: t("containers.containerCommands.viewLogs", "View Logs"), icon: ScrollText },
    { id: "debug", label: t("containers.containerCommands.debugShell", "Debug Shell"), icon: Bug, disabled: c.state !== "running" },
    ...(trouble ? [{ id: "explain", label: TROUBLE_LABEL[trouble], icon: Sparkles }] : []),
    { id: "restart", label: t("containers.containerCommands.restart", "Restart"), icon: RotateCw, disabled: !isActive(c) },
    ...(c.state === "paused"
      ? [{ id: "unpause", label: t("containers.containerCommands.resume", "Resume"), icon: PlayIcon }]
      : [
          {
            id: "pause",
            label: t("containers.containerCommands.pause", "Pause"),
            icon: Pause,
            disabled: c.state !== "running" || pause?.support === "unsupported",
            hint: pause?.support === "unsupported" ? t("containers.containerCommands.notOn", "Not on {{engine}}", { engine: activeInfo?.displayName ?? "" }) : undefined,
          },
        ]),
    { id: "kill", label: t("containers.containerCommands.kill", "Kill"), icon: Zap, disabled: !isActive(c) },
    ...containerOpsMenu(activeInfo),
    { id: "copy", label: t("containers.containerCommands.copyId", "Copy ID"), icon: Copy, separatorBefore: true },
    { id: "remove", label: t("containers.containerCommands.remove", "Remove…"), icon: Trash, danger: true, separatorBefore: true },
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
          title: t("containers.containerCommands.removeTitle", "Remove {{name}}?", { name: c.name }),
          body: running
            ? t("containers.containerCommands.runningQuaysideStopsDeletes", "It's running. Quayside stops it, then deletes the container and its writable layer. Named volumes and the image are kept.")
            : t("containers.containerCommands.containerWritableLayerDeleted", "The container and its writable layer are deleted. Named volumes and the image are kept."),
          confirmLabel: running ? t("containers.containerCommands.stopRemove", "Stop and Remove") : t("containers.containerCommands.removeContainer", "Remove Container"),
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
    return what === "remove" ? t("containers.containerCommands.removing", "Removing…") : (pendingLabels(t)[what] ?? null);
  };

  const commands = { menuFor, run, pendingFor, toggle: (c: Container) => action.mutate({ id: c.id, name: c.name, action: isActive(c) ? "stop" : "start" }) };
  // Table rows keep their cells until the commands change, so they change only when what they read does.
  // eslint-disable-next-line react-hooks/exhaustive-deps -- `mutate` never changes, and the map is new each render.
  return useMemo(() => commands, [action.mutate, remove.mutate, confirm, activeInfo, navigate, aiOn, [...pending].join(), t]);
}

/** Characters a live reading keeps room for: "100.0%" and "99.9 MB" with some to spare (`.live-num`). */
const LIVE_CHARS = 7;

/** A running container's CPU, following each stats sample in this cell alone. */
function LiveCpu({ id }: { id: string }) {
  const cpu = useLatestStats(id, (s) => (s ? formatPercent(s.cpuPercent) : null));
  return (
    <span className={cpu ? "live-num" : "live-num subtle"} data-live={LIVE_CHARS}>
      {cpu ?? "—"}
    </span>
  );
}

/** A running container's memory, and its limit on hover, following each stats sample in this cell alone. */
function LiveMemory({ id }: { id: string }) {
  const t = useT();
  const reading = useLatestStats(id, (s) => (s ? `${formatBytes(s.memoryUsedBytes)}\n${formatBytes(s.memoryLimitBytes)}` : null));
  if (!reading)
    return (
      <span className="live-num subtle" data-live={LIVE_CHARS}>
        —
      </span>
    );
  const [used, limit] = reading.split("\n");
  return (
    <span className="live-num" data-live={LIVE_CHARS} title={t("containers.containerTable.memoryOfLimit", "{{used}} of {{limit}}", { used, limit })}>
      {used}
    </span>
  );
}

function ContainerTable({
  label,
  containers,
  layout,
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
  const t = useT();
  const labels = useMemo(() => columnLabels(t), [t]);
  const [now] = useState(() => Date.now());
  const navigate = useNavigate();
  const engine = useActiveKind();
  const columns = layout.columns;
  return (
    <TableFrame {...layout.containerProps} rows={containers.length}>
      <Table
        aria-label={label}
        className="table"
        sortDescriptor={sort}
        onSortChange={onSortChange}
        {...selection.tableProps(containers.map((c) => c.id))}
        onRowAction={(key) => navigate(`/containers/${encodeURIComponent(String(key))}`)}
      >
        <TableHeader columns={columns} dependencies={[layout.columnProps, labels]}>
          {(col) =>
            col.id === "select" ? (
              <SortableColumn id={col.id} className={col.className} {...layout.columnProps(col.id)}>
                <SelectCheckbox label={t("containers.containerTable.selectAll", "Select all in {{label}}", { label })} />
              </SortableColumn>
            ) : col.id === "actions" ? (
              <SortableColumn id={col.id} className={col.className} {...layout.columnProps(col.id)}>
                <span className="visually-hidden">{labels.actions}</span>
              </SortableColumn>
            ) : (
              <SortableColumn id={col.id} className={col.className} allowsSorting={col.sortable} isRowHeader={col.id === "name"} {...layout.columnProps(col.id)}>
                {labels[col.id]}
              </SortableColumn>
            )
          }
        </TableHeader>
        <TableBody items={containers} dependencies={[columns, commands, markFor, gpusOf, updateFor, t]}>
          {(c) => {
            const pending = commands.pendingFor(c);
            const lamp = pending ? { tone: "warn" as const, label: pending, icon: RotateCw, spin: true } : containerLamp(c);
            const running = c.state === "running";
            const active = isActive(c);
            const gpus = gpusOf(c.id);
            const mark = markFor(c.id);
            const update = updateFor(c);
            return (
              // React Aria keeps a row's cells until its container or one of these changes, so list everything they show.
              // CPU and memory follow each stats sample in their own cells, so a sample renders no row.
              <Row id={c.id} columns={columns} className="react-aria-Row row-enter" dependencies={[pending, mark, gpus, engine, commands, update, t]}>
                {(col) => {
                  switch (col.id) {
                    case "select":
                      return (
                        <Cell>
                          <SelectCheckbox label={t("containers.containerTable.select", "Select {{name}}", { name: c.name })} />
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
                        <Cell textValue={update ? t("containers.containerTable.updateAvailable", "{{image}}, update available", { image: c.image }) : c.image}>
                          <span className="image-cell">
                            <span className="mono truncate" title={c.image} translate="no">
                              {c.image}
                            </span>
                            {update && (
                              <Link
                                className="update-chip stencil"
                                href={`/images/${encodeURIComponent(update.reference)}?tab=updates`}
                                aria-label={t("containers.containerTable.updateAvailableReview", "Update available for {{reference}}, review it", { reference: update.reference })}
                              >
                                {t("containers.containerTable.update", "Update")}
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
                      return <Cell className="react-aria-Cell num">{running ? <LiveCpu id={c.id} /> : <span className="subtle">—</span>}</Cell>;
                    case "memory":
                      return <Cell className="react-aria-Cell num">{running ? <LiveMemory id={c.id} /> : <span className="subtle">—</span>}</Cell>;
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
                              label={active ? t("containers.containerTable.toggle.stop", "Stop {{name}}", { name: c.name }) : t("containers.containerTable.toggle.start", "Start {{name}}", { name: c.name })}
                              tooltip={active ? t("containers.containerTable.stop", "Stop") : t("containers.containerTable.start", "Start")}
                              icon={active ? StopIcon : PlayIcon}
                              isDisabled={!!pending}
                              onPress={() => commands.toggle(c)}
                            />
                            <ActionMenu
                              label={t("containers.containerTable.actions", "Actions for {{name}}", { name: c.name })}
                              actions={commands.menuFor(c)}
                              onAction={(id) => void commands.run(c, id)}
                              trigger={
                                <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={t("containers.containerTable.moreActions", "More actions for {{name}}", { name: c.name })} isDisabled={!!pending}>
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
  const t = useT();
  const { data, isPending, error, refetch, isRefetching } = useContainers(MAIN_LIST);
  const anyRunning = (data ?? []).some((c) => c.state === "running");
  // Sampling renders nothing here: the CPU and memory cells follow each sample themselves.
  const stats = useStatsSampling(anyRunning);
  const commands = useContainerCommands();
  const action = useContainerAction();
  const pending = useContainerPending();
  const removeStopped = useCleanup("containers");
  const { openRun, confirm } = useUi();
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
  // Sorted by CPU or memory, the list sorts again with each sample; otherwise samples leave it alone.
  const liveSort = list.sort.column === "cpu" || list.sort.column === "memory";
  const sample = useStatsTick(liveSort);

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
      cpu: (c) => latestStatsFor(engine, c.id)?.cpuPercent ?? -1,
      memory: (c) => latestStatsFor(engine, c.id)?.memoryUsedBytes ?? -1,
      created: (c) => c.createdAt,
    });
    // `sample` is how a sort by a reading hears of a new one.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [all, list.filter, list.query, list.sort, engine, sample]);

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
    if (targets.length > 0)
      notify(
        {
          tone: "info",
          title:
            verb === "stop"
              ? t("containers.group.stopping", { one: "Stopping {{count}} container in {{project}}", other: "Stopping {{count}} containers in {{project}}" }, { count: targets.length, project })
              : t("containers.group.starting", { one: "Starting {{count}} container in {{project}}", other: "Starting {{count}} containers in {{project}}" }, { count: targets.length, project }),
        },
        "info",
      );
  };

  // Which rows show, in any order: a list sorted by CPU reorders with each sample without its columns narrowing.
  const layout = useColumnLayout("containers", columnOrder, visible, visible.map((c) => c.id).sort().join(","));
  const insights = useInsights().shown;
  const markFor = useCallback((id: string) => topInsightFor(insights, { container: id }), [insights]);
  const updates = useImageUpdates();
  const updateFor = useCallback((c: Container) => {
    const found = checkForContainer(updates.data, c.image);
    return hasUpdate(found) ? found : null;
  }, [updates.data]);
  const tableProps = { layout, commands, sort: list.sort, onSortChange: list.setSort, selection, markFor, gpusOf, updateFor };

  const bulk = async (verb: Bulk) => {
    const chosen = all.filter((c) => selection.selected.has(c.id));
    const targets = chosen.filter((c) => (verb === "start" ? !isActive(c) : verb === "remove" ? true : isActive(c)));
    if (targets.length === 0) {
      notify({ tone: "info", title: verb === "start" ? t("containers.bulk.allRunning", "They're all running already") : t("containers.bulk.noneRunning", "None of them are running") }, "info");
      return;
    }
    if (verb === "remove") {
      const ok = await confirm({
        title: t("containers.bulk.removeTitle", { one: "Remove {{count}} container?", other: "Remove {{count}} containers?" }, { count: targets.length }),
        body: t("containers.bulk.removeLead", "Running ones are stopped first. Each container's writable layer is deleted; named volumes and images are kept."),
        items: targets.map((c) => ({ name: c.name, detail: c.image })),
        itemsLabel: t("containers.bulk.removeItems", "Containers"),
        confirmLabel: t("containers.bulk.removeConfirm", { one: "Remove {{count}} Container", other: "Remove {{count}} Containers" }, { count: targets.length }),
      });
      if (!ok) return;
    }
    setBulkPending(verb);
    const results = await Promise.allSettled(
      targets.map((c) => (verb === "remove" ? api.remove(engine, "container", c.id, isActive(c)) : api.containerAction(engine, c.id, verb))),
    );
    setBulkPending(null);
    for (const key of verb === "remove" ? ["containers", "apps", "images", "volumes"] : ["containers"]) void queryClient.invalidateQueries({ queryKey: [engine, key] });
    const failed = results.flatMap((r, i) => (r.status === "rejected" ? [`${targets[i].name}: ${(r.reason as EngineErrorPayload).message}`] : []));
    if (failed.length === 0) notify({ tone: "ok", title: bulkResult(t, verb, targets.length, targets.length) }, "success");
    else
      notify(
        { tone: "danger", title: bulkResult(t, verb, targets.length, targets.length - failed.length), description: failed.join("\n") },
        "failure",
      );
    if (verb === "remove" && failed.length === 0) selection.clear();
  };

  return (
    <div className="page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading icon="containers">{t("containers.title", "Containers")}</PageHeading>
          {data && (
            <span className="page-meta" aria-live="polite">
              {t("containers.summary", { one: "{{running}} running · {{count}} container", other: "{{running}} running · {{count}} containers" }, { running, count: all.length })}
            </span>
          )}
        </div>
        <div className="header-actions">
          <RefreshButton list="containers" />
          <DocsButton />
          <Button icon={Eraser} variant="quiet" unavailable={stopped === 0 && t("containers.noneStopped", "No stopped containers")} isPending={removeStopped.isPending} onPress={() => void removeStopped.start()}>
            {t("containers.removeStopped", "Remove Stopped")}
          </Button>
          <Button variant="primary" icon={PlayIcon} onPress={() => openRun()}>
            {t("containers.run", "Run…")}
          </Button>
        </div>
      </header>

      {all.length > 0 && (
        <div className="toolbar" role="search">
          <SearchFilter label={t("containers.filterContainers", "Filter containers")} value={list.query} onChange={list.setQuery} placeholder={t("containers.filterNameImageProject", "Filter by name, image or project…")} />
          <Segmented
            label={t("containers.show", "Show")}
            value={list.filter as "all" | "running" | "stopped"}
            onChange={list.setFilter}
            options={[
              { id: "all", label: t("containers.filter.all", "All") },
              { id: "running", label: t("containers.filter.running", "Running") },
              { id: "stopped", label: t("containers.filter.stopped", "Stopped") },
            ]}
          />
          <span className="toolbar-spacer" />
          {stats.isError && (
            <span className="subtle" role="status">
              {t("containers.liveUsageUnavailableRight", "Live usage is unavailable right now.")}
            </span>
          )}
        </div>
      )}

      <div ref={layout.ref} style={{ display: "grid", gap: "var(--s5)", minWidth: 0 }}>
        {isPending ? (
          <SkeletonRows label={t("containers.loadingContainers", "Loading containers")} header />
        ) : error ? (
          <Banner
            tone="danger"
            icon={TriangleExclamationPoint}
            title={activeInfo ? t("containers.listFailed", "Couldn't list containers from {{engine}}", { engine: activeInfo.displayName }) : t("containers.listFailedNoEngine", "Couldn't list containers from the engine")}
            actions={
              <Button size="sm" isPending={isRefetching} onPress={() => void refetch()}>
                {t("containers.tryAgain", "Try Again")}
              </Button>
            }
          >
            {error.message}
          </Banner>
        ) : all.length === 0 ? (
          <EmptyState
            art={<ContainerArt />}
            title={t("containers.noContainersYet", "No containers yet")}
            actions={
              <>
                <Link className="btn" href="/templates">
                  <LayoutTemplate size={16} aria-hidden="true" />
                  <span className="btn-label">{t("containers.empty.templates", "Templates")}</span>
                </Link>
                <Button variant="primary" icon={PlayIcon} onPress={() => openRun()}>
                  {t("containers.run", "Run…")}
                </Button>
              </>
            }
          >
            <T
              id="containers.empty.run"
              message="Run one from an image here or on a registry, or start an app from Templates. Containers you run with {{command}} or Compose appear here too."
              values={{
                // i18n-ignore: a command
                command: <span className="mono">{engineCli[activeInfo?.kind ?? "wslc"]} run</span>,
              }}
            />
          </EmptyState>
        ) : visible.length === 0 ? (
          <NoResults
            what="containers"
            fact={list.query.trim() ? <T id="containers.noResults.query" message="No containers match “{{query}}”." values={{ query: <span className="no-results-query">{list.query.trim()}</span> }} /> : t("containers.noResults.filters", "No containers match these filters.")}
            query={list.query}
            onClear={list.clear}
            clearLabel={t("containers.clearFilters", "Clear Filters")}
          />
        ) : (
          <>
            {groups.projects.map(([project, members]) => {
              const isOpen = !collapsed.has(project);
              const up = members.filter(isActive).length;
              const groupBusy = members.some((c) => pending.has(c.id));
              const panelId = `compose-${project}`;
              return (
                <section key={project} className="group bay" data-open={isOpen || undefined} aria-label={t("containers.composeProject", "Compose project {{project}}", { project })}>
                  <div className="group-head">
                    <AriaButton className="group-toggle" aria-expanded={isOpen} aria-controls={panelId} onPress={() => toggle(project)}>
                      <ChevronRight className="group-chevron" size={14} aria-hidden="true" />
                      <span className="stencil" translate="no">
                        {project}
                      </span>
                    </AriaButton>
                    <span className="group-meta">
                      {t("containers.group.running", { one: "{{up}} of {{count}} container running", other: "{{up}} of {{count}} containers running" }, { up, count: members.length })}
                    </span>
                    <span className="toolbar-spacer" />
                    <Button size="sm" variant="quiet" icon={PlayIcon} isDisabled={up === members.length || groupBusy} onPress={() => groupAction(project, members, "start")}>
                      {t("containers.startAll", "Start All")}
                    </Button>
                    <Button size="sm" variant="quiet" icon={StopIcon} isDisabled={up === 0 || groupBusy} onPress={() => groupAction(project, members, "stop")}>
                      {t("containers.stopAll", "Stop All")}
                    </Button>
                    <Link className="btn btn-sm btn-quiet" href={`/apps/${encodeURIComponent(project)}`}>
                      {t("containers.viewApp", "View App")}
                    </Link>
                  </div>
                  <div id={panelId} hidden={!isOpen}>
                    {isOpen && <ContainerTable label={t("containers.projectTable", "{{project}} containers", { project })} containers={members} {...tableProps} />}
                  </div>
                </section>
              );
            })}
            {groups.standalone.length > 0 && (
              <section className={groups.projects.length > 0 ? "group bay" : "group"} data-open aria-label={t("containers.standaloneContainers", "Standalone containers")}>
                {groups.projects.length > 0 && (
                  <div className="group-head">
                    <span className="stencil" style={{ paddingLeft: "var(--s2)" }}>
                      {t("containers.standalone", "Standalone")}
                    </span>
                    <span className="group-meta">{t("containers.standaloneCount", { one: "{{count}} container", other: "{{count}} containers" }, { count: groups.standalone.length })}</span>
                  </div>
                )}
                <ContainerTable label={t("containers.standaloneTable", "Containers")} containers={groups.standalone} {...tableProps} />
              </section>
            )}
          </>
        )}
      </div>
      <SelectionBar count={selection.count} noun="container" onClear={selection.clear}>
        <Button size="sm" icon={PlayIcon} isPending={bulkPending === "start"} isDisabled={!!bulkPending} onPress={() => void bulk("start")}>
          {t("containers.selection.start", "Start")}
        </Button>
        <Button size="sm" icon={StopIcon} isPending={bulkPending === "stop"} isDisabled={!!bulkPending} onPress={() => void bulk("stop")}>
          {t("containers.selection.stop", "Stop")}
        </Button>
        <Button size="sm" icon={RotateCw} isPending={bulkPending === "restart"} isDisabled={!!bulkPending} onPress={() => void bulk("restart")}>
          {t("containers.selection.restart", "Restart")}
        </Button>
        <Button size="sm" icon={Trash} isPending={bulkPending === "remove"} isDisabled={!!bulkPending} onPress={() => void bulk("remove")}>
          {t("containers.selection.remove", "Remove…")}
        </Button>
      </SelectionBar>
    </div>
  );
}
