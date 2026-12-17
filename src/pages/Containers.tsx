import { ChevronRight, Ellipsis, Eraser, RotateCw, ScrollText, Trash, Zap, Pause, Copy, TriangleExclamationPoint } from "lucide-react";
import { useMemo, useState } from "react";
import { Button as AriaButton, Cell, Link, Row, Table, TableBody, TableHeader } from "react-aria-components";
import { useNavigate } from "react-router";
import { ContainerArt } from "../components/art";
import { containerLamp, IdCode, Lamp, Ports, statusText } from "../components/status";
import { ActionMenu, Banner, Button, EmptyState, IconButton, PlayIcon, SearchFilter, Segmented, SkeletonRows, StopIcon, type MenuAction } from "../components/ui";
import { engineCli, supportOf, type Container, type ContainerAction, type ContainerStats } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useEngine } from "../lib/engine";
import { formatBytes, formatDateTime, formatPercent, formatRelative, pluralize } from "../lib/format";
import { matches, SortableColumn, sortBy, useListState, useWidth } from "../lib/list";
import { useContainerAction, useContainers, usePrune, useRemove, useStats } from "../lib/queries";
import { useUi } from "../lib/ui";

type ColumnId = "state" | "name" | "image" | "ports" | "cpu" | "memory" | "created" | "actions";

const columnOrder: { id: ColumnId; label: string; minWidth: number; className: string; sortable: boolean }[] = [
  { id: "state", label: "State", minWidth: 0, className: "col-state", sortable: true },
  { id: "name", label: "Name", minWidth: 0, className: "col-name", sortable: true },
  { id: "image", label: "Image", minWidth: 500, className: "col-image", sortable: true },
  { id: "ports", label: "Ports", minWidth: 700, className: "col-ports", sortable: false },
  { id: "cpu", label: "CPU", minWidth: 780, className: "col-cpu", sortable: true },
  { id: "memory", label: "Memory", minWidth: 560, className: "col-memory", sortable: true },
  { id: "created", label: "Created", minWidth: 1000, className: "col-created", sortable: true },
  { id: "actions", label: "Actions", minWidth: 0, className: "col-actions", sortable: false },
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

  const menuFor = (c: Container): MenuAction[] => [
    { id: "logs", label: "View Logs", icon: ScrollText },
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
    { id: "copy", label: "Copy ID", icon: Copy, separatorBefore: true },
    { id: "remove", label: "Remove…", icon: Trash, danger: true, separatorBefore: true },
  ];

  const run = async (c: Container, id: string) => {
    switch (id) {
      case "logs":
        navigate(`/containers/${encodeURIComponent(c.id)}?tab=logs`);
        return;
      case "copy":
        await navigator.clipboard.writeText(c.id);
        return;
      case "remove": {
        const running = isActive(c);
        const ok = await confirm({
          title: `Remove ${c.name}?`,
          body: running
            ? "It's running. Berth stops it, then deletes the container and its writable layer. Named volumes and the image are kept."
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

  const pendingFor = (c: Container): string | null => {
    if (remove.isPending && remove.variables?.id === c.id) return "Removing…";
    if (action.isPending && action.variables?.id === c.id) return pendingLabels[action.variables.action] ?? null;
    return null;
  };

  return { menuFor, run, pendingFor, toggle: (c: Container) => action.mutate({ id: c.id, name: c.name, action: isActive(c) ? "stop" : "start" }) };
}

function ContainerTable({
  label,
  containers,
  columns,
  stats,
  commands,
  sort,
  onSortChange,
}: {
  label: string;
  containers: Container[];
  columns: typeof columnOrder;
  stats: (id: string) => ContainerStats | undefined;
  commands: ReturnType<typeof useContainerCommands>;
  sort: ReturnType<typeof useListState>["sort"];
  onSortChange: ReturnType<typeof useListState>["setSort"];
}) {
  const [now] = useState(() => Date.now());
  return (
    <div className="table-frame">
      <Table aria-label={label} className="table" sortDescriptor={sort} onSortChange={onSortChange}>
        <TableHeader columns={columns}>
          {(col) =>
            col.id === "actions" ? (
              <SortableColumn id={col.id} className={col.className}>
                <span className="visually-hidden">{col.label}</span>
              </SortableColumn>
            ) : (
              <SortableColumn id={col.id} className={col.className} allowsSorting={col.sortable} isRowHeader={col.id === "name"}>
                {col.label}
              </SortableColumn>
            )
          }
        </TableHeader>
        <TableBody items={containers} dependencies={[columns, stats, commands]}>
          {(c) => {
            const pending = commands.pendingFor(c);
            const lamp = pending ? { tone: "warn" as const, label: pending, icon: RotateCw, spin: true } : containerLamp(c);
            const s = c.state === "running" ? stats(c.id) : undefined;
            const active = isActive(c);
            return (
              <Row id={c.id} columns={columns} className="react-aria-Row row-enter">
                {(col) => {
                  switch (col.id) {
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
                            <Link className="cell-title" href={`/containers/${encodeURIComponent(c.id)}`} style={{ color: "var(--ink)", textDecoration: "none" }}>
                              {c.name}
                            </Link>
                            <span className="cell-sub">
                              {c.composeService ? `${c.composeService} · ` : ""}
                              <IdCode id={c.id} length={8} />
                            </span>
                          </span>
                        </Cell>
                      );
                    case "image":
                      return (
                        <Cell textValue={c.image}>
                          <span className="mono" title={c.image} translate="no">
                            {c.image}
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
    </div>
  );
}

const EXPANDED_KEY = "berth.composeCollapsed.v1";

function useCollapsed() {
  const [collapsed, setCollapsed] = useState<Set<string>>(() => {
    try {
      return new Set(JSON.parse(localStorage.getItem(EXPANDED_KEY) ?? "[]") as string[]);
    } catch {
      return new Set();
    }
  });
  const toggle = (project: string) =>
    setCollapsed((prev) => {
      const next = new Set(prev);
      if (next.has(project)) next.delete(project);
      else next.add(project);
      localStorage.setItem(EXPANDED_KEY, JSON.stringify([...next]));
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
  const prune = usePrune("containers");
  const { openPull, confirm } = useUi();
  const { activeInfo } = useEngine();
  const { notify } = useActivity();
  const list = useListState<ColumnId>({ sort: "state" });
  const { collapsed, toggle } = useCollapsed();
  const [frameRef, width] = useWidth<HTMLDivElement>();

  const columns = useMemo(() => columnOrder.filter((c) => width >= c.minWidth), [width]);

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
  }, [all, list.filter, list.query, list.sort, stats]);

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
    const targets = members.filter((c) => (verb === "stop" ? isActive(c) : !isActive(c)));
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

  const tableProps = { columns, stats: stats.find, commands, sort: list.sort, onSortChange: list.setSort };

  return (
    <div className="page">
      <header className="page-header">
        <div className="page-title">
          <h1>Containers</h1>
          {data && (
            <span className="page-meta" aria-live="polite">
              {running} running · {pluralize(all.length, "container")}
            </span>
          )}
        </div>
        <Button icon={Eraser} variant="quiet" isDisabled={stopped === 0 || prune.isPending} isPending={prune.isPending} onPress={cleanUp}>
          Remove Stopped
        </Button>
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

      <div ref={frameRef} style={{ display: "grid", gap: "var(--s5)", minWidth: 0 }}>
        {isPending ? (
          <SkeletonRows label="Loading containers" />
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
          <EmptyState title="No containers match">
            <p>
              Nothing matches your filter.{" "}
              <Button size="sm" variant="quiet" onPress={list.clear}>
                Clear Filters
              </Button>
            </p>
          </EmptyState>
        ) : (
          <>
            {groups.projects.map(([project, members]) => {
              const isOpen = !collapsed.has(project);
              const up = members.filter(isActive).length;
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
                    <Button size="sm" variant="quiet" icon={PlayIcon} isDisabled={up === members.length} onPress={() => groupAction(project, members, "start")}>
                      Start All
                    </Button>
                    <Button size="sm" variant="quiet" icon={StopIcon} isDisabled={up === 0} onPress={() => groupAction(project, members, "stop")}>
                      Stop All
                    </Button>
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
    </div>
  );
}
