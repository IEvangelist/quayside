import { useMutation, useQueryClient } from "@tanstack/react-query";
import {
  Archive,
  Calendar,
  Copy,
  Ellipsis,
  FileCode,
  Fingerprint,
  Globe,
  Hash,
  KeyRound,
  Network,
  Plug,
  Plus,
  RefreshCcw,
  RotateCw,
  ServerCog,
  Share2,
  Trash,
  TriangleExclamationPoint,
} from "lucide-react";
import { useMemo, useState } from "react";
import { Button as AriaButton, Breadcrumb, Breadcrumbs, Cell, Dialog, Heading, Link, Modal, ModalOverlay, Row, Tab, Table, TableBody, TableHeader, TabList, TabPanel, Tabs, type Key } from "react-aria-components";
import { useNavigate, useParams, useSearchParams } from "react-router";
import { ContainerArt } from "../components/art";
import { Collapsible, FocusToggle, useDetailFocus } from "../components/DetailFocus";
import { CopyButton, DetailHeader, Endpoints, Fact, Facts, MetaItem } from "../components/DetailLayout";
import { CodeView } from "../components/FilePreview";
import { ListStates } from "../components/ListStates";
import { Logs } from "../components/LogViewer";
import { PageHeading } from "../components/PageHeading";
import { Snippet } from "../components/Snippet";
import { containerLamp, IdCode, Lamp, Ports } from "../components/status";
import { ActionMenu, Banner, Button, ButtonGroup, EmptyState, IconButton, PlayIcon, SearchFilter, SkeletonRows, StopIcon, type MenuAction } from "../components/ui";
import { RefreshButton } from "../components/RefreshButton";
import { api, type Container, type EngineErrorPayload } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";
import { useActiveKind, useEngine } from "../lib/engine";
import { formatDateTime, formatRelative, pluralize } from "../lib/format";
import { matches, SortableColumn, sortBy, TableFrame, useListState } from "../lib/list";
import type { AlertTarget } from "../lib/logalerts";
import {
  keptOriginals,
  memberSummary,
  podLamp,
  podmanApi,
  podmanSupport,
  podPorts,
  quadletWhere,
  sameId,
  startsWhen,
  unitDetail,
  unitLamp,
  usePod,
  usePods,
  useQuadletStatus,
  useQuadletUnits,
  useSecrets,
  yours,
  type Pod,
  type PodAction,
  type PodStatus,
  type QuadletUnit,
  type UnitAction,
} from "../lib/podman";
import { openPodmanDialog } from "../lib/podmanOpen";
import { useContainers } from "../lib/queries";
import { useUi } from "../lib/ui";

/**
 * Podman's pods, secrets and systemd units (docs/specs/w2-podman-extras.md). The sidebar shows the
 * page while Podman is the active engine; a link to it on another engine says why there's nothing.
 */

type TabId = "pods" | "secrets" | "units";

const PAST: Record<PodAction, string> = { start: "Started", stop: "Stopped", restart: "Restarted", pause: "Paused", unpause: "Resumed", kill: "Killed" };
const STATUS_ORDER: Record<PodStatus, number> = { degraded: 0, error: 1, dead: 1, running: 2, paused: 3, created: 4, stopped: 5, exited: 5, unknown: 6 };
const live = (status: PodStatus) => status === "running" || status === "degraded" || status === "paused";

function usePodAction() {
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  return useMutation({
    mutationFn: ({ name, action }: { name: string; action: PodAction }) => podmanApi.podAction(engine, name, action),
    onSuccess: (_, v) => notify({ tone: "ok", title: `${PAST[v.action]} pod ${v.name}` }, "success"),
    onError: (e, v) => notify({ tone: "danger", title: `Couldn't ${v.action} pod ${v.name}`, description: e.message }, "failure"),
    onSettled: () => {
      for (const key of ["pods", "containers", "timeline"]) void queryClient.invalidateQueries({ queryKey: [engine, key] });
    },
  });
}

function useRemovePod() {
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const { confirm } = useUi();
  return async (pod: Pick<Pod, "name" | "status" | "members">, after?: () => void) => {
    const own = yours(pod);
    const running = live(pod.status);
    const ok = await confirm({
      title: `Remove pod ${pod.name}?`,
      body: `${own.length ? `Its ${pluralize(own.length, "container")} ${own.length === 1 ? "goes" : "go"} with it${running ? ", stopped first" : ""}.` : "It has no containers of its own."} Volumes and images are kept.`,
      confirmLabel: running ? "Stop and Remove" : "Remove Pod",
    });
    if (!ok) return;
    try {
      await podmanApi.podRemove(engine, pod.name, running);
      notify({ tone: "ok", title: `Removed pod ${pod.name}` }, "success");
      after?.();
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't remove pod ${pod.name}`, description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      for (const key of ["pods", "containers", "timeline"]) void queryClient.invalidateQueries({ queryKey: [engine, key] });
    }
  };
}

/** Removes kept originals (`-before-pod`, `-before-quadlet`) once you're happy with what replaced them. */
function useRemoveKept() {
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const { confirm } = useUi();
  return async (kept: Container[], what: string) => {
    const names = kept.map((c) => c.name).join(", ");
    const ok = await confirm({
      title: `Remove ${pluralize(kept.length, "original")}?`,
      body: `${names}. ${what} Their named volumes and images are kept.`,
      confirmLabel: kept.length === 1 ? "Remove Original" : "Remove Originals",
    });
    if (!ok) return;
    const results = await Promise.allSettled(kept.map((c) => api.remove(engine, "container", c.id)));
    void queryClient.invalidateQueries({ queryKey: [engine, "containers"] });
    const failed = results.flatMap((r, i) => (r.status === "rejected" ? [`${kept[i].name}: ${(r.reason as EngineErrorPayload).message}`] : []));
    if (failed.length === 0) notify({ tone: "ok", title: `Removed ${pluralize(kept.length, "original")}` }, "success");
    else notify({ tone: "danger", title: `Removed ${kept.length - failed.length} of ${pluralize(kept.length, "original")}`, description: failed.join("\n") }, "failure");
  };
}

/** What a link to the Pods page shows on an engine without pods. */
function Unsupported({ reason }: { reason: string }) {
  const navigate = useNavigate();
  const { engines, select } = useEngine();
  const podman = engines.find((e) => e.kind === "podman" && e.state.kind === "ready");
  return (
    <div className="page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading>Pods</PageHeading>
        </div>
      </header>
      <EmptyState
        art={<ContainerArt />}
        title="Pods are Podman's"
        actions={
          podman ? (
            <Button variant="primary" onPress={() => void select("podman")}>
              Switch to Podman
            </Button>
          ) : (
            <Button onPress={() => navigate("/settings?section=engines")}>Choose Another Engine</Button>
          )
        }
      >
        {reason}
      </EmptyState>
    </div>
  );
}

export function PodsPage() {
  const { activeInfo } = useEngine();
  const [params, setParams] = useSearchParams();
  const raw = params.get("tab");
  const tab: TabId = raw === "secrets" || raw === "units" ? raw : "pods";
  const pods = usePods({ poll: tab === "pods" });
  const support = podmanSupport(activeInfo, "pods");
  if (!support.ok) return <Unsupported reason={support.reason} />;
  const count = pods.data?.length;
  return (
    <div className="page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading>Pods</PageHeading>
          {count != null && <span className="page-meta">{pluralize(count, "pod")}</span>}
        </div>
        <div className="header-actions">
          <RefreshButton list="pods" />
          <Button variant="quiet" icon={FileCode} onPress={() => openPodmanDialog({ kind: "play" })}>
            Play Kubernetes YAML…
          </Button>
          <Button variant="primary" icon={Plus} onPress={() => openPodmanDialog({ kind: "createPod" })}>
            Create Pod…
          </Button>
        </div>
      </header>
      <Tabs className="tabs" selectedKey={tab} onSelectionChange={(k: Key) => setParams((p) => (k === "pods" ? p.delete("tab") : p.set("tab", String(k)), p), { replace: true })}>
        <div className="tabs-bar">
          <TabList className="tab-list" aria-label="Podman views">
            <Tab id="pods" className="tab">
              Pods
            </Tab>
            <Tab id="secrets" className="tab">
              Secrets
            </Tab>
            <Tab id="units" className="tab">
              systemd Units
            </Tab>
          </TabList>
        </div>
        <TabPanel id="pods" className="tab-panel">
          <PodsTab pods={pods} />
        </TabPanel>
        <TabPanel id="secrets" className="tab-panel">
          <SecretsTab />
        </TabPanel>
        <TabPanel id="units" className="tab-panel">
          <UnitsTab />
        </TabPanel>
      </Tabs>
    </div>
  );
}

// ───────────── Pods ─────────────

type PodColumn = "name" | "status" | "containers" | "ports" | "infra" | "created" | "actions";

const POD_COLUMNS: (ColumnSpec & { id: PodColumn; label: string; className: string })[] = [
  { id: "name", label: "Name", className: "", min: 128, max: 300, grow: 1 },
  { id: "status", label: "Status", className: "", min: 112, max: 180 },
  { id: "containers", label: "Containers", className: "", min: 160, max: 420, grow: 1, hide: 3 },
  { id: "ports", label: "Ports", className: "", min: 120, max: 260, hide: 2, keep: true },
  { id: "infra", label: "Infra", className: "col-id", min: 112, hide: 5 },
  { id: "created", label: "Created", className: "col-created", min: 96, hide: 4, keep: true },
  { id: "actions", label: "Actions", className: "col-actions", fixed: true },
];

function podMenu(pod: Pod): MenuAction[] {
  const on = live(pod.status);
  return [
    on ? { id: "stop", label: "Stop", icon: StopIcon } : { id: "start", label: "Start", icon: PlayIcon },
    { id: "restart", label: "Restart", icon: RotateCw, disabled: !on },
    { id: "kube", label: "Generate Kubernetes YAML…", icon: FileCode, separatorBefore: true },
    { id: "copy", label: "Copy Pod ID", icon: Copy },
    { id: "remove", label: "Remove…", icon: Trash, danger: true, separatorBefore: true },
  ];
}

function PodsTab({ pods }: { pods: ReturnType<typeof usePods> }) {
  const navigate = useNavigate();
  const containers = useContainers();
  const action = usePodAction();
  const removePod = useRemovePod();
  const { notify } = useActivity();
  const list = useListState<PodColumn>({ sort: "name" });
  const all = useMemo(() => pods.data ?? [], [pods.data]);
  const visible = useMemo(
    () =>
      sortBy(
        all.filter((p) => matches(list.query, p.name, ...p.members.map((m) => m.name))),
        list.sort,
        { name: (p) => p.name, status: (p) => STATUS_ORDER[p.status], containers: (p) => yours(p).length, created: (p) => p.createdAt, infra: (p) => p.infraId },
      ),
    [all, list.query, list.sort],
  );
  const layout = useColumnLayout("pods", POD_COLUMNS, [visible, containers.data]);
  const columns = layout.columns;
  const run = (pod: Pod, id: string) => {
    switch (id) {
      case "start":
      case "stop":
      case "restart":
        action.mutate({ name: pod.name, action: id });
        break;
      case "kube":
        openPodmanDialog({ kind: "generate", names: [pod.name], title: pod.name });
        break;
      case "copy":
        void navigator.clipboard.writeText(pod.id).then(() => notify({ tone: "ok", title: "Copied pod ID" }, "info"));
        break;
      case "remove":
        void removePod(pod);
        break;
    }
  };
  return (
    <>
      {all.length > 0 && (
        <div className="toolbar" role="search">
          <SearchFilter label="Filter pods" value={list.query} onChange={list.setQuery} placeholder="Filter by pod or container…" />
        </div>
      )}
      <div ref={layout.ref} style={{ minWidth: 0 }}>
        <ListStates
          noun="pods"
          isPending={pods.isPending}
          error={pods.error}
          refetch={() => void pods.refetch()}
          isRefetching={pods.isRefetching}
          total={all.length}
          shown={visible.length}
          onClearFilters={list.clear}
          query={list.query}
          empty={
            <EmptyState
              art={<ContainerArt />}
              title="No pods yet"
              actions={
                <>
                  <Button variant="primary" icon={Plus} onPress={() => openPodmanDialog({ kind: "createPod" })}>
                    Create Pod…
                  </Button>
                  <Button icon={FileCode} onPress={() => openPodmanDialog({ kind: "play" })}>
                    Play Kubernetes YAML…
                  </Button>
                </>
              }
            >
              A pod runs containers that share one network, so they reach each other on localhost, and Podman starts and stops them together. Make one from containers you have, or play Kubernetes YAML.
            </EmptyState>
          }
        >
          <TableFrame {...layout.containerProps}>
            <Table aria-label="Pods" className="table" sortDescriptor={list.sort} onSortChange={list.setSort} onRowAction={(key) => navigate(`/pods/${encodeURIComponent(String(key))}`)}>
              <TableHeader columns={columns} dependencies={[layout.columnProps]}>
                {(col) => (
                  <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className} allowsSorting={col.id !== "actions" && col.id !== "ports"} isRowHeader={col.id === "name"}>
                    {col.id === "actions" ? <span className="visually-hidden">{col.label}</span> : col.label}
                  </SortableColumn>
                )}
              </TableHeader>
              <TableBody items={visible.map((p) => ({ ...p, id: p.name }))} dependencies={[columns, containers.data, action.isPending]}>
                {(p) => (
                  <Row id={p.name} columns={columns} className="react-aria-Row row-enter">
                    {(col) => {
                      switch (col.id) {
                        case "name":
                          return (
                            <Cell textValue={p.name}>
                              <Link className="cell-title cell-link mono" href={`/pods/${encodeURIComponent(p.name)}`} translate="no" aria-label={`View details for ${p.name}`}>
                                <span title={p.name}>{p.name}</span>
                              </Link>
                            </Cell>
                          );
                        case "status":
                          return (
                            <Cell textValue={podLamp(p.status).label}>
                              <span className="cell-primary">
                                <Lamp spec={podLamp(p.status)} />
                                <span className="cell-sub">{memberSummary(p)}</span>
                              </span>
                            </Cell>
                          );
                        case "containers":
                          return (
                            <Cell textValue={yours(p).map((m) => m.name).join(", ")}>
                              <PodMembers pod={p} />
                            </Cell>
                          );
                        case "ports":
                          return (
                            <Cell>
                              <Ports ports={podPorts(p, containers.data)} running={p.status === "running" || p.status === "degraded"} />
                            </Cell>
                          );
                        case "infra":
                          return <Cell textValue={p.infraId ?? ""}>{p.infraId ? <IdCode id={p.infraId} /> : <span className="subtle">None</span>}</Cell>;
                        case "created":
                          return (
                            <Cell textValue={formatDateTime(p.createdAt)}>
                              <span className="muted num">{formatRelative(p.createdAt)}</span>
                            </Cell>
                          );
                        default:
                          return (
                            <Cell>
                              <span className="cell-actions">
                                <ActionMenu
                                  label={`Actions for ${p.name}`}
                                  actions={podMenu(p)}
                                  onAction={(id) => run(p, id)}
                                  trigger={
                                    <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={`More actions for ${p.name}`}>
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
                )}
              </TableBody>
            </Table>
          </TableFrame>
        </ListStates>
      </div>
    </>
  );
}

/** A pod's own containers as small lamps with names, three at most. */
function PodMembers({ pod }: { pod: Pod }) {
  const own = yours(pod);
  if (own.length === 0) return <span className="subtle">None yet</span>;
  const shown = own.slice(0, 3);
  return (
    <span className="pod-members">
      {shown.map((m) => (
        <span key={m.id} className="pod-member">
          <Lamp spec={containerLamp({ state: m.state, health: null })} hideLabel size={10} />
          <span className="mono truncate" translate="no" title={m.name}>
            {m.name}
          </span>
        </span>
      ))}
      {own.length > shown.length && <span className="subtle">+{own.length - shown.length}</span>}
    </span>
  );
}

// ───────────── One pod ─────────────

export function PodDetailPage() {
  const { name: raw = "" } = useParams();
  const name = decodeURIComponent(raw);
  const navigate = useNavigate();
  const [params, setParams] = useSearchParams();
  const { activeInfo } = useEngine();
  const support = podmanSupport(activeInfo, "pods");
  const pod = usePod(support.ok ? name : "");
  const containers = useContainers();
  const action = usePodAction();
  const removePod = useRemovePod();
  const removeKept = useRemoveKept();
  const focus = useDetailFocus();
  const tab = params.get("tab") ?? "containers";
  const detail = pod.data;
  const sources = useMemo(
    () => (detail ? yours(detail).map((m, i) => ({ id: m.id, name: m.name, state: m.state, color: i % 8 })) : []),
    [detail],
  );
  // A pod's saved queries are its own, apart from a Compose app's with the same name.
  const logScope = useMemo(() => ({ kind: "app" as const, name: `pod:${name}` }), [name]);
  const logRules = useMemo<AlertTarget>(() => ({ kind: "pod", name }), [name]);

  if (!support.ok) return <Unsupported reason={support.reason} />;
  if (pod.isPending) {
    return (
      <div className="page">
        <SkeletonRows rows={3} label="Loading pod" />
      </div>
    );
  }
  if (!detail) {
    const gone = /no such pod|no pod with name|not found/i.test(`${pod.error?.message ?? ""} ${pod.error?.detail ?? ""}`);
    return (
      <div className="page">
        {gone ? (
          <EmptyState
            art={<ContainerArt />}
            title="This pod no longer exists"
            actions={
              <Button variant="primary" onPress={() => navigate("/pods")}>
                Back to Pods
              </Button>
            }
          >
            It may have been removed from another window or the terminal.
          </EmptyState>
        ) : (
          <Banner tone="danger" icon={TriangleExclamationPoint} title={`Couldn't read pod ${name}`} actions={<Button size="sm" onPress={() => void pod.refetch()}>Try Again</Button>}>
            {pod.error?.message}
          </Banner>
        )}
      </div>
    );
  }

  const own = yours(detail);
  const on = live(detail.status);
  const pending = action.isPending && action.variables?.name === detail.name;
  const kept = keptOriginals(detail, containers.data);
  const infra = detail.infraId ? containers.data?.find((c) => sameId(c.id, detail.infraId!)) : undefined;
  const lifecycle = (verb: PodAction) => action.mutate({ name: detail.name, action: verb });

  return (
    <div className="page page-detail" data-focus={focus.expanded || undefined}>
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/pods">Pods</Link>
          </Breadcrumb>
          <Breadcrumb>
            <Link aria-current="page">{detail.name}</Link>
          </Breadcrumb>
        </Breadcrumbs>
      </div>

      <Collapsible collapsed={focus.expanded}>
        <DetailHeader
          title={detail.name}
          status={
            <>
              <Lamp spec={podLamp(detail.status)} />
              <MetaItem>{memberSummary(detail)}</MetaItem>
              {detail.createdAt && <MetaItem title={formatDateTime(detail.createdAt)}>Created {formatRelative(detail.createdAt)}</MetaItem>}
            </>
          }
          actions={
            <>
              <IconButton icon={Trash} label={`Remove pod ${detail.name}`} tooltip="Remove pod" onPress={() => void removePod(detail, () => navigate("/pods"))} />
              <ButtonGroup label="Pod actions">
                <Button icon={FileCode} onPress={() => openPodmanDialog({ kind: "generate", names: [detail.name], title: detail.name })}>
                  Kubernetes YAML…
                </Button>
              </ButtonGroup>
              {on ? (
                <ButtonGroup label="Lifecycle">
                  <Button icon={StopIcon} isPending={pending && action.variables?.action === "stop"} onPress={() => lifecycle("stop")}>
                    Stop
                  </Button>
                  <Button icon={RotateCw} isPending={pending && action.variables?.action === "restart"} onPress={() => lifecycle("restart")}>
                    Restart
                  </Button>
                </ButtonGroup>
              ) : (
                <Button variant="primary" icon={PlayIcon} isPending={pending && action.variables?.action === "start"} onPress={() => lifecycle("start")}>
                  Start
                </Button>
              )}
            </>
          }
        />
        {kept.length > 0 && (
          <Banner
            tone="info"
            icon={Archive}
            title={`Quayside kept the ${kept.length === 1 ? "container" : "containers"} this pod was made from`}
            actions={
              <Button size="sm" icon={Trash} onPress={() => void removeKept(kept, "They're stopped copies of what now runs in the pod.")}>
                {kept.length === 1 ? "Remove the Original" : "Remove the Originals"}
              </Button>
            }
          >
            {kept.map((c) => c.name).join(", ")}, stopped, in case the pod needs a change. Remove {kept.length === 1 ? "it" : "them"} once the pod works.
          </Banner>
        )}
        <Facts label={`About ${detail.name}`}>
          <Fact icon={Plug} label="Endpoints" wide>
            <Endpoints ports={detail.ports} running={detail.status === "running" || detail.status === "degraded"} />
          </Fact>
          <Fact icon={Share2} label="Shared">
            {detail.shared.length ? (
              <span className="pod-shared">
                {detail.shared.map((ns) => (
                  <span key={ns} className="tag mono">
                    {ns}
                  </span>
                ))}
              </span>
            ) : (
              <span className="subtle">Nothing</span>
            )}
          </Fact>
          <Fact icon={Hash} label="Pod ID" action={<CopyButton value={detail.id} label="Copy pod ID" />}>
            <IdCode id={detail.id} />
          </Fact>
          <Fact icon={Fingerprint} label="Infra container">
            {detail.infraId ? (
              <span className="cell-primary">
                <IdCode id={detail.infraId} />
                <span className="cell-sub">Holds the pod's network and ports{infra ? `, as ${infra.name}` : ""}</span>
              </span>
            ) : (
              <span className="subtle">None: each container keeps its own network</span>
            )}
          </Fact>
          {detail.networks.length > 0 && (
            <Fact icon={Network} label="Networks">
              <span className="mono" translate="no">
                {detail.networks.join(", ")}
              </span>
            </Fact>
          )}
          {detail.hostname && (
            <Fact icon={Globe} label="Host name">
              <span className="mono" translate="no">
                {detail.hostname}
              </span>
            </Fact>
          )}
          {(detail.restartPolicy || detail.exitPolicy) && (
            <Fact icon={RefreshCcw} label="When containers exit">
              {[detail.restartPolicy ? `Restart: ${detail.restartPolicy}` : null, detail.exitPolicy ? `Pod: ${detail.exitPolicy === "stop" ? "stops with the last one" : "keeps running"}` : null].filter(Boolean).join(" · ")}
            </Fact>
          )}
          {detail.createdAt && (
            <Fact icon={Calendar} label="Created">
              <span title={formatDateTime(detail.createdAt)}>{formatRelative(detail.createdAt)}</span>
            </Fact>
          )}
        </Facts>
      </Collapsible>

      <Tabs className="tabs" selectedKey={tab} onSelectionChange={(k: Key) => setParams((p) => (p.set("tab", String(k)), p), { replace: true })}>
        <div className="tabs-bar">
          <TabList className="tab-list" aria-label="Pod views">
            <Tab id="containers" className="tab">
              Containers ({own.length})
            </Tab>
            <Tab id="logs" className="tab">
              Logs
            </Tab>
            <Tab id="details" className="tab">
              Details
            </Tab>
          </TabList>
          <FocusToggle expanded={focus.expanded} onToggle={focus.toggle} />
        </div>
        <TabPanel id="containers" className="tab-panel">
          {own.length === 0 ? (
            <EmptyState title="No containers yet">Run one with --pod {detail.name}, or play Kubernetes YAML that names this pod.</EmptyState>
          ) : (
            <ul className="usedby">
              {own.map((m) => {
                const c = containers.data?.find((x) => sameId(x.id, m.id));
                return (
                  <li key={m.id}>
                    <Link className="usedby-row" href={`/containers/${encodeURIComponent(m.id)}`}>
                      <Lamp spec={containerLamp({ state: c?.state ?? m.state, health: c?.health ?? null })} hideLabel size={14} />
                      <span className="usedby-name">{m.name}</span>
                      {c && (
                        <span className="mono subtle truncate" translate="no">
                          {c.image}
                        </span>
                      )}
                      {c && <span className="subtle">{c.status}</span>}
                    </Link>
                  </li>
                );
              })}
              {detail.members
                .filter((m) => m.infra)
                .map((m) => (
                  <li key={m.id} className="pod-infra-row">
                    <span className="usedby-row" data-muted="">
                      <Lamp spec={containerLamp({ state: m.state, health: null })} hideLabel size={14} />
                      <span className="usedby-name">{m.name}</span>
                      <span className="subtle">Infra: holds the pod's namespaces and ports</span>
                    </span>
                  </li>
                ))}
            </ul>
          )}
        </TabPanel>
        <TabPanel id="logs" className="tab-panel">
          {sources.length === 0 ? (
            <EmptyState title="No logs yet">A pod's containers write the logs; this one has none of its own yet.</EmptyState>
          ) : (
            <Logs sources={sources} label={detail.name} initialTail={500} emptyText="The pod's containers haven't written any logs yet." saved={logScope} alerts={logRules} />
          )}
        </TabPanel>
        <TabPanel id="details" className="tab-panel">
          <div className="pod-details">
            {detail.createCommand && (
              <section aria-labelledby="pod-command-title">
                <h2 id="pod-command-title" className="field-label">
                  Made with
                </h2>
                <Snippet text={detail.createCommand} label="Copy the command" lang="shellscript" ariaLabel={`The command that made ${detail.name}`} />
              </section>
            )}
            <dl className="ops-kept-list">
              <div className="ops-kept-item">
                <dt>DNS servers</dt>
                <dd className="mono">{detail.dns.length ? detail.dns.join(", ") : "The network's"}</dd>
              </div>
              <div className="ops-kept-item">
                <dt>Extra hosts</dt>
                <dd className="mono">{detail.hosts.length ? detail.hosts.join(", ") : "None"}</dd>
              </div>
              {detail.cgroup && (
                <div className="ops-kept-item" data-wide="">
                  <dt>Cgroup</dt>
                  <dd className="mono truncate" title={detail.cgroup}>
                    {detail.cgroup}
                  </dd>
                </div>
              )}
            </dl>
          </div>
        </TabPanel>
      </Tabs>
    </div>
  );
}

// ───────────── Secrets ─────────────

function SecretsTab() {
  const engine = useActiveKind();
  const { activeInfo } = useEngine();
  const queryClient = useQueryClient();
  const { confirm } = useUi();
  const { notify } = useActivity();
  const support = podmanSupport(activeInfo, "secrets");
  const secrets = useSecrets();
  const list = useListState<"name" | "driver" | "created">({ sort: "name" });
  const all = useMemo(() => secrets.data ?? [], [secrets.data]);
  const visible = useMemo(
    () => sortBy(all.filter((s) => matches(list.query, s.name, s.driver)), list.sort, { name: (s) => s.name, driver: (s) => s.driver, created: (s) => s.createdAt }),
    [all, list.query, list.sort],
  );
  if (!support.ok) {
    return (
      <Banner tone="info" icon={KeyRound} title="Secrets aren't available here">
        {support.reason}
      </Banner>
    );
  }
  const remove = async (name: string) => {
    const ok = await confirm({
      title: `Remove secret ${name}?`,
      body: "Podman deletes its value. Containers that use it may not start again without it.",
      confirmLabel: "Remove Secret",
    });
    if (!ok) return;
    try {
      await podmanApi.secretRemove(engine, name);
      notify({ tone: "ok", title: `Removed secret ${name}` }, "success");
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't remove secret ${name}`, description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      void queryClient.invalidateQueries({ queryKey: [engine, "secrets"] });
    }
  };
  const create = () => openPodmanDialog({ kind: "secret" });
  return (
    <>
      <div className="toolbar">
        {all.length > 0 && (
          <div role="search">
            <SearchFilter label="Filter secrets" value={list.query} onChange={list.setQuery} placeholder="Filter by name…" />
          </div>
        )}
        <span className="toolbar-spacer" />
        <Button variant={all.length ? "default" : "quiet"} icon={Plus} onPress={create}>
          New Secret…
        </Button>
      </div>
      <ListStates
        noun="secrets"
        isPending={secrets.isPending}
        error={secrets.error}
        refetch={() => void secrets.refetch()}
        isRefetching={secrets.isRefetching}
        total={all.length}
        shown={visible.length}
        onClearFilters={list.clear}
        query={list.query}
        empty={
          <EmptyState
            title="No secrets yet"
            actions={
              <Button variant="primary" icon={Plus} onPress={create}>
                New Secret…
              </Button>
            }
          >
            A secret keeps a password or key out of images, compose files and inspect output. A container gets it as a file in /run/secrets or as an environment variable, from the Run dialog.
          </EmptyState>
        }
      >
        <div className="table-frame">
          <Table aria-label="Secrets" className="table" sortDescriptor={list.sort} onSortChange={list.setSort}>
            <TableHeader>
              <SortableColumn id="name" isRowHeader allowsSorting>
                Name
              </SortableColumn>
              <SortableColumn id="driver" allowsSorting className="col-driver">
                Driver
              </SortableColumn>
              <SortableColumn id="created" allowsSorting className="col-created">
                Created
              </SortableColumn>
              <SortableColumn id="actions" className="col-actions">
                <span className="visually-hidden">Actions</span>
              </SortableColumn>
            </TableHeader>
            <TableBody items={visible}>
              {(s) => (
                <Row id={s.id || s.name} className="react-aria-Row row-enter">
                  <Cell textValue={s.name}>
                    <span className="cell-title mono" translate="no">
                      <KeyRound size={14} aria-hidden="true" className="subtle" /> {s.name}
                    </span>
                  </Cell>
                  <Cell>{s.driver}</Cell>
                  <Cell textValue={formatDateTime(s.createdAt)}>
                    <span className="muted num">{formatRelative(s.createdAt)}</span>
                  </Cell>
                  <Cell>
                    <span className="cell-actions">
                      <IconButton size="sm" icon={Trash} label={`Remove secret ${s.name}`} onPress={() => void remove(s.name)} />
                    </span>
                  </Cell>
                </Row>
              )}
            </TableBody>
          </Table>
        </div>
      </ListStates>
    </>
  );
}

// ───────────── systemd units ─────────────

const UNIT_PAST: Record<UnitAction, string> = { start: "Started", stop: "Stopped", restart: "Restarted" };

function UnitsTab() {
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { confirm } = useUi();
  const { notify } = useActivity();
  const status = useQuadletStatus();
  const supported = status.data?.support === "available";
  const units = useQuadletUnits(supported);
  const containers = useContainers();
  const removeKept = useRemoveKept();
  const [viewing, setViewing] = useState<QuadletUnit | null>(null);
  const [checking, setChecking] = useState(false);
  const kept = (containers.data ?? []).filter((c) => /-before-quadlet(-\d+)?$/.test(c.name) && c.state !== "running");
  const refresh = () => void queryClient.invalidateQueries({ queryKey: [engine, "quadlet"] });

  const act = async (unit: QuadletUnit, action: UnitAction) => {
    try {
      await podmanApi.quadletAction(engine, unit.file, action);
      notify({ tone: "ok", title: `${UNIT_PAST[action]} ${unit.service}` }, "success");
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't ${action} ${unit.service}`, description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      refresh();
      void queryClient.invalidateQueries({ queryKey: [engine, "containers"] });
    }
  };
  const remove = async (unit: QuadletUnit) => {
    const ok = await confirm({
      title: `Remove ${unit.file}?`,
      body: `systemd stops ${unit.service}${unit.kind === "container" ? ", which removes the container it runs" : ""}, and Quayside deletes the unit file. Volumes and images are kept.`,
      confirmLabel: "Remove Unit",
    });
    if (!ok) return;
    try {
      await podmanApi.quadletRemove(engine, unit.file);
      notify({ tone: "ok", title: `Removed ${unit.file}` }, "success");
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't remove ${unit.file}`, description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      refresh();
      void queryClient.invalidateQueries({ queryKey: [engine, "containers"] });
    }
  };
  const checkAgain = async () => {
    setChecking(true);
    try {
      queryClient.setQueryData([engine, "quadlet", "status"], await podmanApi.quadletStatus(engine, true));
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't check for systemd", description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      setChecking(false);
    }
  };

  if (status.isPending) return <SkeletonRows rows={3} label="Checking for systemd" />;
  if (status.error) {
    return (
      <Banner tone="danger" icon={TriangleExclamationPoint} title="Couldn't check for systemd" actions={<Button size="sm" onPress={() => void status.refetch()}>Try Again</Button>}>
        {status.error.message}
      </Banner>
    );
  }
  if (status.data.support === "unsupported") {
    return (
      <EmptyState
        title="systemd units aren't available here"
        actions={
          <Button icon={RotateCw} isPending={checking} onPress={() => void checkAgain()}>
            Check Again
          </Button>
        }
      >
        {status.data.reason}
      </EmptyState>
    );
  }
  const when = startsWhen(status.data);
  const create = () => openPodmanDialog({ kind: "quadlet" });
  const list = units.data?.units ?? [];
  return (
    <>
      <div className="toolbar">
        <p className="muted truncate podman-where" title={quadletWhere(status.data)}>
          {quadletWhere(status.data)}
        </p>
        <span className="toolbar-spacer" />
        <Button variant="quiet" icon={RotateCw} isPending={units.isRefetching} onPress={refresh}>
          Refresh
        </Button>
        <Button icon={ServerCog} onPress={create}>
          New Unit from a Container…
        </Button>
      </div>
      {kept.length > 0 && (
        <Banner
          tone="info"
          icon={Archive}
          title={`Quayside kept the ${kept.length === 1 ? "container" : "containers"} a unit replaced`}
          actions={
            <Button size="sm" icon={Trash} onPress={() => void removeKept(kept, "Their units run them now.")}>
              {kept.length === 1 ? "Remove the Original" : "Remove the Originals"}
            </Button>
          }
        >
          {kept.map((c) => c.name).join(", ")}, stopped. Remove {kept.length === 1 ? "it" : "them"} once the service works.
        </Banner>
      )}
      <ListStates
        noun="units"
        isPending={units.isPending}
        error={units.error}
        refetch={() => void units.refetch()}
        isRefetching={units.isRefetching}
        total={list.length}
        shown={list.length}
        onClearFilters={() => undefined}
        empty={
          <EmptyState
            title="No units yet"
            actions={
              <Button variant="primary" icon={ServerCog} onPress={create}>
                New Unit from a Container…
              </Button>
            }
          >
            Turn a container into a unit and systemd runs it from then on: it starts {when} and restarts the way its restart policy says, whether Quayside is open or not.
          </EmptyState>
        }
      >
        <div className="table-frame">
          <Table aria-label="systemd units" className="table">
            <TableHeader>
              <SortableColumn id="unit" isRowHeader>
                Unit
              </SortableColumn>
              <SortableColumn id="state">State</SortableColumn>
              <SortableColumn id="runs">Runs</SortableColumn>
              <SortableColumn id="starts" className="col-created">
                Starts
              </SortableColumn>
              <SortableColumn id="actions" className="col-actions">
                <span className="visually-hidden">Actions</span>
              </SortableColumn>
            </TableHeader>
            <TableBody items={list.map((u) => ({ ...u, id: u.file }))}>
              {(u) => {
                const lamp = unitLamp(u.state);
                const detail = unitDetail(u.state);
                const active = u.state.active === "active" || u.state.active === "activating";
                return (
                  <Row id={u.file} className="react-aria-Row row-enter">
                    <Cell textValue={u.file}>
                      <span className="cell-primary">
                        <span className="cell-title mono" translate="no" title={u.file}>
                          {u.file}
                        </span>
                        <span className="cell-sub">
                          <span className="mono" translate="no">
                            {u.service}
                          </span>
                          {u.byQuayside ? " · by Quayside" : ""}
                        </span>
                      </span>
                    </Cell>
                    <Cell textValue={lamp.label}>
                      <span className="cell-primary">
                        <Lamp spec={lamp} />
                        {detail && <span className="cell-sub truncate" title={detail}>{detail}</span>}
                      </span>
                    </Cell>
                    <Cell textValue={u.container ?? u.image ?? ""}>
                      <span className="cell-primary">
                        <span className="mono truncate" translate="no" title={u.container ?? undefined}>
                          {u.container ?? u.pod ?? "—"}
                        </span>
                        {u.image && (
                          <span className="cell-sub mono truncate" translate="no" title={u.image}>
                            {u.image}
                          </span>
                        )}
                      </span>
                    </Cell>
                    <Cell>{u.atLogin ? <span>{when.replace(/^when /, "When ").replace(/^at /, "At ")}</span> : <span className="subtle">By hand</span>}</Cell>
                    <Cell>
                      <span className="cell-actions">
                        <ActionMenu
                          label={`Actions for ${u.file}`}
                          actions={[
                            active ? { id: "stop", label: "Stop", icon: StopIcon } : { id: "start", label: "Start", icon: PlayIcon },
                            { id: "restart", label: "Restart", icon: RotateCw, disabled: !active },
                            { id: "view", label: "View Unit File…", icon: FileCode, separatorBefore: true },
                            { id: "remove", label: "Remove…", icon: Trash, danger: true, separatorBefore: true },
                          ]}
                          onAction={(id) => {
                            if (id === "view") setViewing(u);
                            else if (id === "remove") void remove(u);
                            else void act(u, id as UnitAction);
                          }}
                          trigger={
                            <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={`More actions for ${u.file}`}>
                              <Ellipsis size={16} aria-hidden="true" />
                            </AriaButton>
                          }
                        />
                      </span>
                    </Cell>
                  </Row>
                );
              }}
            </TableBody>
          </Table>
        </div>
      </ListStates>
      <ModalOverlay className="modal-overlay" isOpen={viewing !== null} onOpenChange={(open) => !open && setViewing(null)} isDismissable>
        <Modal className="modal modal-wide">
          <Dialog className="dialog">
            {({ close }) =>
              viewing && (
                <>
                  <Heading slot="title" className="dialog-title mono">
                    {viewing.file}
                  </Heading>
                  <p className="muted podman-sub">
                    systemd runs it as <span className="mono">{viewing.service}</span>, from {units.data?.dir ?? status.data.dir}.
                  </p>
                  <div className="podman-code" role="region" aria-label={`${viewing.file} as it is`} tabIndex={0}>
                    <CodeView text={viewing.text} lang="ini" />
                  </div>
                  <div className="dialog-actions">
                    <Button onPress={close}>Close</Button>
                  </div>
                </>
              )
            }
          </Dialog>
        </Modal>
      </ModalOverlay>
    </>
  );
}
