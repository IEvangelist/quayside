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
import { ActionMenu, Banner, Button, DialogBody, EmptyState, IconButton, type MenuAction, PlayIcon, SearchFilter, SkeletonRows, StopIcon } from "../components/ui";
import { ButtonGroup } from "../components/pageControls";
import { RefreshButton } from "../components/RefreshButton";
import { api, type Container, type EngineErrorPayload } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";
import { useActiveKind, useEngine } from "../lib/engine";
import { formatDateTime, formatRelative } from "../lib/format";
import { T, useT, type Translate } from "../lib/i18n";
import { matches, SortableColumn, sortBy, TableFrame, useListState } from "../lib/list";
import { useLatestMethods } from "../lib/latestMethods";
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
import { DocsButton } from "../components/DocsButton";

/**
 * Podman's pods, secrets and systemd units (docs/specs/w2-podman-extras.md). The sidebar shows the
 * page while Podman is the active engine; a link to it on another engine says why there's nothing.
 */

type TabId = "pods" | "secrets" | "units";

const STATUS_ORDER: Record<PodStatus, number> = { degraded: 0, error: 1, dead: 1, running: 2, paused: 3, created: 4, stopped: 5, exited: 5, unknown: 6 };
const live = (status: PodStatus) => status === "running" || status === "degraded" || status === "paused";

function usePodAction() {
  const t = useT();
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  return useMutation({
    mutationFn: ({ name, action }: { name: string; action: PodAction }) => podmanApi.podAction(engine, name, action),
    onSuccess: (_, v) =>
      notify(
        {
          tone: "ok",
          title: t(
            "pods.page.action.done",
            {
              start: "Started pod {{name}}",
              stop: "Stopped pod {{name}}",
              restart: "Restarted pod {{name}}",
              pause: "Paused pod {{name}}",
              unpause: "Resumed pod {{name}}",
              other: "Killed pod {{name}}",
            },
            { select: v.action, name: v.name },
          ),
        },
        "success",
      ),
    onError: (e, v) =>
      notify(
        {
          tone: "danger",
          title: t(
            "pods.page.action.failed",
            {
              start: "Couldn't start pod {{name}}",
              stop: "Couldn't stop pod {{name}}",
              restart: "Couldn't restart pod {{name}}",
              pause: "Couldn't pause pod {{name}}",
              unpause: "Couldn't unpause pod {{name}}",
              other: "Couldn't kill pod {{name}}",
            },
            { select: v.action, name: v.name },
          ),
          description: e.message,
        },
        "failure",
      ),
    onSettled: () => {
      for (const key of ["pods", "containers", "timeline"]) void queryClient.invalidateQueries({ queryKey: [engine, key] });
    },
  });
}

function useRemovePod() {
  const t = useT();
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const { confirm } = useUi();
  return async (pod: Pick<Pod, "name" | "status" | "members">, after?: () => void) => {
    const own = yours(pod);
    const running = live(pod.status);
    const ok = await confirm({
      title: t("pods.page.remove.title", "Remove pod {{name}}?", { name: pod.name }),
      body: running
        ? t(
            "pods.page.remove.bodyRunning",
            {
              "=0": "It has no containers of its own. Volumes and images are kept.",
              one: "Its {{count}} container goes with it, stopped first. Volumes and images are kept.",
              other: "Its {{count}} containers go with it, stopped first. Volumes and images are kept.",
            },
            { count: own.length },
          )
        : t(
            "pods.page.remove.body",
            {
              "=0": "It has no containers of its own. Volumes and images are kept.",
              one: "Its {{count}} container goes with it. Volumes and images are kept.",
              other: "Its {{count}} containers go with it. Volumes and images are kept.",
            },
            { count: own.length },
          ),
      confirmLabel: running ? t("pods.page.remove.stopAndRemove", "Stop and Remove") : t("pods.page.remove.confirm", "Remove Pod"),
    });
    if (!ok) return;
    try {
      await podmanApi.podRemove(engine, pod.name, running);
      notify({ tone: "ok", title: t("pods.page.remove.done", "Removed pod {{name}}", { name: pod.name }) }, "success");
      after?.();
    } catch (e) {
      notify({ tone: "danger", title: t("pods.page.remove.failed", "Couldn't remove pod {{name}}", { name: pod.name }), description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      for (const key of ["pods", "containers", "timeline"]) void queryClient.invalidateQueries({ queryKey: [engine, key] });
    }
  };
}

/** Removes kept originals (`-before-pod`, `-before-quadlet`) once you're happy with what replaced them. */
function useRemoveKept() {
  const t = useT();
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const { confirm } = useUi();
  // `what` is a translated sentence of its own, which the body puts after the names.
  return async (kept: Container[], what: string) => {
    const names = kept.map((c) => c.name).join(", ");
    const ok = await confirm({
      title: t("pods.page.kept.remove.title", { one: "Remove {{count}} original?", other: "Remove {{count}} originals?" }, { count: kept.length }),
      body: t("pods.page.kept.remove.body", "{{names}}. {{what}} Their named volumes and images are kept.", { names, what }),
      confirmLabel: t("pods.page.kept.remove.confirm", { one: "Remove Original", other: "Remove Originals" }, { count: kept.length }),
    });
    if (!ok) return;
    const results = await Promise.allSettled(kept.map((c) => api.remove(engine, "container", c.id)));
    void queryClient.invalidateQueries({ queryKey: [engine, "containers"] });
    const failed = results.flatMap((r, i) => (r.status === "rejected" ? [`${kept[i].name}: ${(r.reason as EngineErrorPayload).message}`] : []));
    if (failed.length === 0)
      notify({ tone: "ok", title: t("pods.page.kept.remove.done", { one: "Removed {{count}} original", other: "Removed {{count}} originals" }, { count: kept.length }) }, "success");
    else
      notify(
        {
          tone: "danger",
          title: t(
            "pods.page.kept.remove.partial",
            { one: "Removed {{removed}} of {{count}} original", other: "Removed {{removed}} of {{count}} originals" },
            { removed: kept.length - failed.length, count: kept.length },
          ),
          description: failed.join("\n"),
        },
        "failure",
      );
  };
}

/** What a link to the Pods page shows on an engine without pods. */
function Unsupported({ reason }: { reason: string }) {
  const t = useT();
  const navigate = useNavigate();
  const { engines, select } = useEngine();
  const podman = engines.find((e) => e.kind === "podman" && e.state.kind === "ready");
  return (
    <div className="page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading icon="pods">{t("pods.page.title", "Pods")}</PageHeading>
        </div>
        <div className="header-actions">
          <DocsButton />
        </div>
      </header>
      <EmptyState
        art={<ContainerArt />}
        title={t("pods.page.unsupported.title", "Pods are Podman's")}
        actions={
          podman ? (
            <Button variant="primary" onPress={() => void select("podman")}>
              {t("pods.page.unsupported.switch", "Switch to Podman")}
            </Button>
          ) : (
            <Button onPress={() => navigate("/settings?section=engines")}>{t("pods.page.unsupported.chooseEngine", "Choose Another Engine")}</Button>
          )
        }
      >
        {reason}
      </EmptyState>
    </div>
  );
}

export function PodsPage() {
  const t = useT();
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
          <PageHeading icon="pods">{t("pods.page.title", "Pods")}</PageHeading>
          {count != null && <span className="page-meta">{t("pods.page.count", { one: "{{count}} pod", other: "{{count}} pods" }, { count })}</span>}
        </div>
        <div className="header-actions">
          <RefreshButton list="pods" />
          <DocsButton />
          <Button variant="quiet" icon={FileCode} onPress={() => openPodmanDialog({ kind: "play" })}>
            {t("pods.page.playYaml", "Play Kubernetes YAML…")}
          </Button>
          <Button variant="primary" icon={Plus} onPress={() => openPodmanDialog({ kind: "createPod" })}>
            {t("pods.page.createPod", "Create Pod…")}
          </Button>
        </div>
      </header>
      <Tabs className="tabs" selectedKey={tab} onSelectionChange={(k: Key) => setParams((p) => (k === "pods" ? p.delete("tab") : p.set("tab", String(k)), p), { replace: true })}>
        <div className="tabs-bar">
          <TabList className="tab-list" aria-label={t("pods.page.tabs.label", "Podman views")}>
            <Tab id="pods" className="tab">
              {t("pods.page.tabs.pods", "Pods")}
            </Tab>
            <Tab id="secrets" className="tab">
              {t("pods.page.tabs.secrets", "Secrets")}
            </Tab>
            <Tab id="units" className="tab">
              {t("pods.page.tabs.units", "systemd Units")}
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

function podColumns(t: Translate): (ColumnSpec & { id: PodColumn; label: string; className: string })[] {
  return [
    { id: "name", label: t("pods.page.list.columns.name", "Name"), className: "", min: 128, max: 300, grow: 1 },
    { id: "status", label: t("pods.page.list.columns.status", "Status"), className: "", min: 112, max: 180 },
    { id: "containers", label: t("pods.page.list.columns.containers", "Containers"), className: "", min: 160, max: 420, grow: 1, hide: 3 },
    { id: "ports", label: t("pods.page.list.columns.ports", "Ports"), className: "", min: 120, max: 260, hide: 2, keep: true },
    { id: "infra", label: t("pods.page.list.columns.infra", "Infra"), className: "col-id", min: 112, hide: 5 },
    { id: "created", label: t("pods.page.list.columns.created", "Created"), className: "col-created", min: 96, hide: 4, keep: true },
    { id: "actions", label: t("pods.page.list.columns.actions", "Actions"), className: "col-actions", fixed: true },
  ];
}

function podMenu(pod: Pod, t: Translate): MenuAction[] {
  const on = live(pod.status);
  return [
    on ? { id: "stop", label: t("pods.page.list.menu.stop", "Stop"), icon: StopIcon } : { id: "start", label: t("pods.page.list.menu.start", "Start"), icon: PlayIcon },
    { id: "restart", label: t("pods.page.list.menu.restart", "Restart"), icon: RotateCw, disabled: !on },
    { id: "kube", label: t("pods.page.list.menu.generateYaml", "Generate Kubernetes YAML…"), icon: FileCode, separatorBefore: true },
    { id: "copy", label: t("pods.page.list.menu.copyId", "Copy Pod ID"), icon: Copy },
    { id: "remove", label: t("pods.page.list.menu.remove", "Remove…"), icon: Trash, danger: true, separatorBefore: true },
  ];
}

function PodsTab({ pods }: { pods: ReturnType<typeof usePods> }) {
  const t = useT();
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
  const podColumnSpecs = useMemo(() => podColumns(t), [t]);
  const measured = useMemo(() => [visible, containers.data], [visible, containers.data]);
  const layout = useColumnLayout("pods", podColumnSpecs, measured);
  const columns = layout.columns;
  const items = useMemo(() => visible.map((p) => ({ ...p, id: p.name })), [visible]);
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
        void navigator.clipboard.writeText(pod.id).then(() => notify({ tone: "ok", title: t("pods.page.list.copied", "Copied pod ID") }, "info"));
        break;
      case "remove":
        void removePod(pod);
        break;
    }
  };
  // Rows React Aria keeps call the latest `run`.
  const rowActions = useLatestMethods({ run });
  return (
    <>
      {all.length > 0 && (
        <div className="toolbar" role="search">
          <SearchFilter
            label={t("pods.page.list.filter.label", "Filter pods")}
            value={list.query}
            onChange={list.setQuery}
            placeholder={t("pods.page.list.filter.placeholder", "Filter by pod or container…")}
          />
        </div>
      )}
      <div ref={layout.ref} style={{ minWidth: 0 }}>
        <ListStates
          what="pods"
          loading={t("pods.page.list.loading", "Loading pods")}
          failed={(engine) => t("pods.page.list.failed", { named: "Couldn't list pods from {{engine}}", other: "Couldn't list pods from the engine" }, { select: engine ? "named" : "other", engine: engine ?? "" })}
          fact={list.query.trim() ? <T id="pods.page.list.noResults.query" message="No pods match “{{query}}”." values={{ query: <span className="no-results-query">{list.query.trim()}</span> }} /> : t("pods.page.list.noResults.filters", "No pods match these filters.")}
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
              title={t("pods.page.list.empty.title", "No pods yet")}
              actions={
                <>
                  <Button variant="primary" icon={Plus} onPress={() => openPodmanDialog({ kind: "createPod" })}>
                    {t("pods.page.createPod", "Create Pod…")}
                  </Button>
                  <Button icon={FileCode} onPress={() => openPodmanDialog({ kind: "play" })}>
                    {t("pods.page.playYaml", "Play Kubernetes YAML…")}
                  </Button>
                </>
              }
            >
              {t(
                "pods.page.list.empty.body",
                "A pod runs containers that share one network, so they reach each other on localhost, and Podman starts and stops them together. Make one from containers you have, or play Kubernetes YAML.",
              )}
            </EmptyState>
          }
        >
          <TableFrame {...layout.containerProps} rows={items.length}>
            <Table
              aria-label={t("pods.page.list.table", "Pods")}
              className="table"
              sortDescriptor={list.sort}
              onSortChange={list.setSort}
              onRowAction={(key) => navigate(`/pods/${encodeURIComponent(String(key))}`)}
            >
              <TableHeader columns={columns} dependencies={[layout.columnProps, t]}>
                {(col) => (
                  <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className} allowsSorting={col.id !== "actions" && col.id !== "ports"} isRowHeader={col.id === "name"}>
                    {col.id === "actions" ? <span className="visually-hidden">{col.label}</span> : col.label}
                  </SortableColumn>
                )}
              </TableHeader>
              <TableBody items={items} dependencies={[columns, containers.data, action.isPending, t]}>
                {(p) => (
                  <Row id={p.name} columns={columns} dependencies={[containers.data, t]} className="react-aria-Row row-enter">
                    {(col) => {
                      switch (col.id) {
                        case "name":
                          return (
                            <Cell textValue={p.name}>
                              <Link
                                className="cell-title cell-link mono"
                                href={`/pods/${encodeURIComponent(p.name)}`}
                                translate="no"
                                aria-label={t("pods.page.list.row.view", "View details for {{name}}", { name: p.name })}
                              >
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
                          return <Cell textValue={p.infraId ?? ""}>{p.infraId ? <IdCode id={p.infraId} /> : <span className="subtle">{t("pods.page.list.row.noInfra", "None")}</span>}</Cell>;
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
                                  label={t("pods.page.list.row.actions", "Actions for {{name}}", { name: p.name })}
                                  actions={podMenu(p, t)}
                                  onAction={(id) => rowActions.run(p, id)}
                                  trigger={
                                    <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={t("pods.page.list.row.more", "More actions for {{name}}", { name: p.name })}>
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
  const t = useT();
  const own = yours(pod);
  if (own.length === 0) return <span className="subtle">{t("pods.page.list.members.none", "None yet")}</span>;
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
  const t = useT();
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
  const focus = useDetailFocus("containers");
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
        <SkeletonRows rows={3} label={t("pods.page.detail.loading", "Loading pod")} />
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
            title={t("pods.page.detail.gone.title", "This pod no longer exists")}
            actions={
              <Button variant="primary" onPress={() => navigate("/pods")}>
                {t("pods.page.detail.gone.back", "Back to Pods")}
              </Button>
            }
          >
            {t("pods.page.detail.gone.body", "It may have been removed from another window or the terminal.")}
          </EmptyState>
        ) : (
          <Banner
            tone="danger"
            icon={TriangleExclamationPoint}
            title={t("pods.page.detail.error.title", "Couldn't read pod {{name}}", { name })}
            actions={
              <Button size="sm" onPress={() => void pod.refetch()}>
                {t("pods.page.detail.error.retry", "Try Again")}
              </Button>
            }
          >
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
  // The catalog's scanner reads an `action` prop as code and doesn't extract a t() inside one, so this is translated here.
  const copyIdLabel = t("pods.page.detail.facts.copyId", "Copy pod ID");

  return (
    <div className="page page-detail" data-focus={focus.expanded || undefined}>
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/pods">{t("pods.page.detail.crumbs.pods", "Pods")}</Link>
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
              {detail.createdAt && (
                <MetaItem title={formatDateTime(detail.createdAt)}>{t("pods.page.detail.meta.created", "Created {{when}}", { when: formatRelative(detail.createdAt) })}</MetaItem>
              )}
            </>
          }
          actions={
            <>
              <IconButton
                icon={Trash}
                label={t("pods.page.detail.remove.label", "Remove pod {{name}}", { name: detail.name })}
                tooltip={t("pods.page.detail.remove.tooltip", "Remove pod")}
                onPress={() => void removePod(detail, () => navigate("/pods"))}
              />
              <ButtonGroup label={t("pods.page.detail.podActions", "Pod actions")}>
                <Button icon={FileCode} onPress={() => openPodmanDialog({ kind: "generate", names: [detail.name], title: detail.name })}>
                  {t("pods.page.detail.kubeYaml", "Kubernetes YAML…")}
                </Button>
              </ButtonGroup>
              {on ? (
                <ButtonGroup label={t("pods.page.detail.lifecycle.label", "Lifecycle")}>
                  <Button icon={StopIcon} isPending={pending && action.variables?.action === "stop"} onPress={() => lifecycle("stop")}>
                    {t("pods.page.detail.lifecycle.stop", "Stop")}
                  </Button>
                  <Button icon={RotateCw} isPending={pending && action.variables?.action === "restart"} onPress={() => lifecycle("restart")}>
                    {t("pods.page.detail.lifecycle.restart", "Restart")}
                  </Button>
                </ButtonGroup>
              ) : (
                <Button variant="primary" icon={PlayIcon} isPending={pending && action.variables?.action === "start"} onPress={() => lifecycle("start")}>
                  {t("pods.page.detail.lifecycle.start", "Start")}
                </Button>
              )}
            </>
          }
        />
        {kept.length > 0 && (
          <Banner
            tone="info"
            icon={Archive}
            title={t(
              "pods.page.detail.kept.title",
              { one: "Quayside kept the container this pod was made from", other: "Quayside kept the containers this pod was made from" },
              { count: kept.length },
            )}
            actions={
              <Button size="sm" icon={Trash} onPress={() => void removeKept(kept, t("pods.page.detail.kept.what", "They're stopped copies of what now runs in the pod."))}>
                {t("pods.page.kept.remove.label", { one: "Remove the Original", other: "Remove the Originals" }, { count: kept.length })}
              </Button>
            }
          >
            {t(
              "pods.page.detail.kept.body",
              {
                one: "{{names}}, stopped, in case the pod needs a change. Remove it once the pod works.",
                other: "{{names}}, stopped, in case the pod needs a change. Remove them once the pod works.",
              },
              { count: kept.length, names: kept.map((c) => c.name).join(", ") },
            )}
          </Banner>
        )}
        <Facts fold label={t("pods.page.detail.facts.label", "About {{name}}", { name: detail.name })}>
          <Fact icon={Plug} label={t("pods.page.detail.facts.endpoints", "Endpoints")} wide>
            <Endpoints ports={detail.ports} running={detail.status === "running" || detail.status === "degraded"} />
          </Fact>
          <Fact icon={Share2} label={t("pods.page.detail.facts.shared", "Shared")}>
            {detail.shared.length ? (
              <span className="pod-shared">
                {detail.shared.map((ns) => (
                  <span key={ns} className="tag mono">
                    {ns}
                  </span>
                ))}
              </span>
            ) : (
              <span className="subtle">{t("pods.page.detail.facts.sharedNothing", "Nothing")}</span>
            )}
          </Fact>
          <Fact icon={Hash} label={t("pods.page.detail.facts.podId", "Pod ID")} action={<CopyButton value={detail.id} label={copyIdLabel} />}>
            <IdCode id={detail.id} />
          </Fact>
          <Fact icon={Fingerprint} label={t("pods.page.detail.facts.infra", "Infra container")}>
            {detail.infraId ? (
              <span className="cell-primary">
                <IdCode id={detail.infraId} />
                <span className="cell-sub">
                  {infra
                    ? t("pods.page.detail.facts.infraHoldsAs", "Holds the pod's network and ports, as {{name}}", { name: infra.name })
                    : t("pods.page.detail.facts.infraHolds", "Holds the pod's network and ports")}
                </span>
              </span>
            ) : (
              <span className="subtle">{t("pods.page.detail.facts.noInfra", "None: each container keeps its own network")}</span>
            )}
          </Fact>
          {detail.networks.length > 0 && (
            <Fact icon={Network} label={t("pods.page.detail.facts.networks", "Networks")}>
              <span className="mono" translate="no">
                {detail.networks.join(", ")}
              </span>
            </Fact>
          )}
          {detail.hostname && (
            <Fact icon={Globe} label={t("pods.page.detail.facts.hostname", "Host name")}>
              <span className="mono" translate="no">
                {detail.hostname}
              </span>
            </Fact>
          )}
          {(detail.restartPolicy || detail.exitPolicy) && (
            <Fact icon={RefreshCcw} label={t("pods.page.detail.facts.exit", "When containers exit")}>
              {[
                detail.restartPolicy ? t("pods.page.detail.facts.restartPolicy", "Restart: {{policy}}", { policy: detail.restartPolicy }) : null,
                detail.exitPolicy ? t("pods.page.detail.facts.exitPolicy", { stop: "Pod: stops with the last one", other: "Pod: keeps running" }, { select: detail.exitPolicy }) : null,
              ]
                .filter(Boolean)
                .join(" · ")}
            </Fact>
          )}
          {detail.createdAt && (
            <Fact icon={Calendar} label={t("pods.page.detail.facts.created", "Created")}>
              <span title={formatDateTime(detail.createdAt)}>{formatRelative(detail.createdAt)}</span>
            </Fact>
          )}
        </Facts>
      </Collapsible>

      <Tabs className="tabs" selectedKey={tab} onSelectionChange={(k: Key) => setParams((p) => (p.set("tab", String(k)), p), { replace: true })}>
        <div className="tabs-bar">
          <TabList className="tab-list" aria-label={t("pods.page.detail.tabs.label", "Pod views")}>
            <Tab id="containers" className="tab">
              {t("pods.page.detail.tabs.containers", "Containers ({{count}})", { count: own.length })}
            </Tab>
            <Tab id="logs" className="tab">
              {t("pods.page.detail.tabs.logs", "Logs")}
            </Tab>
            <Tab id="details" className="tab">
              {t("pods.page.detail.tabs.details", "Details")}
            </Tab>
          </TabList>
          <FocusToggle expanded={focus.expanded} onToggle={focus.toggle} />
        </div>
        <TabPanel id="containers" className="tab-panel">
          {own.length === 0 ? (
            <EmptyState title={t("pods.page.detail.containers.empty.title", "No containers yet")}>
              {t("pods.page.detail.containers.empty.body", "Run one with {{command}}, or play Kubernetes YAML that names this pod.", { command: `--pod ${detail.name}` })}
            </EmptyState>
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
                      <span className="subtle">{t("pods.page.detail.containers.infra", "Infra: holds the pod's namespaces and ports")}</span>
                    </span>
                  </li>
                ))}
            </ul>
          )}
        </TabPanel>
        <TabPanel id="logs" className="tab-panel">
          {sources.length === 0 ? (
            <EmptyState title={t("pods.page.detail.logs.empty.title", "No logs yet")}>
              {t("pods.page.detail.logs.empty.body", "A pod's containers write the logs; this one has none of its own yet.")}
            </EmptyState>
          ) : (
            <Logs
              sources={sources}
              label={detail.name}
              initialTail={500}
              emptyText={t("pods.page.detail.logs.emptyText", "The pod's containers haven't written any logs yet.")}
              saved={logScope}
              alerts={logRules}
            />
          )}
        </TabPanel>
        <TabPanel id="details" className="tab-panel">
          <div className="pod-details">
            {detail.createCommand && (
              <section aria-labelledby="pod-command-title">
                <h2 id="pod-command-title" className="field-label">
                  {t("pods.page.detail.details.madeWith", "Made with")}
                </h2>
                <Snippet
                  text={detail.createCommand}
                  label={t("pods.page.detail.details.copyCommand", "Copy the command")}
                  lang="shellscript"
                  ariaLabel={t("pods.page.detail.details.command", "The command that made {{name}}", { name: detail.name })}
                />
              </section>
            )}
            <dl className="ops-kept-list">
              <div className="ops-kept-item">
                <dt>{t("pods.page.detail.details.dns", "DNS servers")}</dt>
                <dd className="mono">{detail.dns.length ? detail.dns.join(", ") : t("pods.page.detail.details.dnsDefault", "The network's")}</dd>
              </div>
              <div className="ops-kept-item">
                <dt>{t("pods.page.detail.details.hosts", "Extra hosts")}</dt>
                <dd className="mono">{detail.hosts.length ? detail.hosts.join(", ") : t("pods.page.detail.details.hostsNone", "None")}</dd>
              </div>
              {detail.cgroup && (
                <div className="ops-kept-item" data-wide="">
                  <dt>{t("pods.page.detail.details.cgroup", "Cgroup")}</dt>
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
  const t = useT();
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
      <Banner tone="info" icon={KeyRound} title={t("pods.page.secrets.unsupported", "Secrets aren't available here")}>
        {support.reason}
      </Banner>
    );
  }
  const remove = async (name: string) => {
    const ok = await confirm({
      title: t("pods.page.secrets.remove.title", "Remove secret {{name}}?", { name }),
      body: t("pods.page.secrets.remove.body", "Podman deletes its value. Containers that use it may not start again without it."),
      confirmLabel: t("pods.page.secrets.remove.confirm", "Remove Secret"),
    });
    if (!ok) return;
    try {
      await podmanApi.secretRemove(engine, name);
      notify({ tone: "ok", title: t("pods.page.secrets.remove.done", "Removed secret {{name}}", { name }) }, "success");
    } catch (e) {
      notify({ tone: "danger", title: t("pods.page.secrets.remove.failed", "Couldn't remove secret {{name}}", { name }), description: (e as EngineErrorPayload).message }, "failure");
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
            <SearchFilter
              label={t("pods.page.secrets.filter.label", "Filter secrets")}
              value={list.query}
              onChange={list.setQuery}
              placeholder={t("pods.page.secrets.filter.placeholder", "Filter by name…")}
            />
          </div>
        )}
        <span className="toolbar-spacer" />
        <Button variant={all.length ? "default" : "quiet"} icon={Plus} onPress={create}>
          {t("pods.page.secrets.new", "New Secret…")}
        </Button>
      </div>
      <ListStates
        what="secrets"
        loading={t("pods.page.secrets.loading", "Loading secrets")}
        failed={(engine) => t("pods.page.secrets.failed", { named: "Couldn't list secrets from {{engine}}", other: "Couldn't list secrets from the engine" }, { select: engine ? "named" : "other", engine: engine ?? "" })}
        fact={list.query.trim() ? <T id="pods.page.secrets.noResults.query" message="No secrets match “{{query}}”." values={{ query: <span className="no-results-query">{list.query.trim()}</span> }} /> : t("pods.page.secrets.noResults.filters", "No secrets match these filters.")}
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
            title={t("pods.page.secrets.empty.title", "No secrets yet")}
            actions={
              <Button variant="primary" icon={Plus} onPress={create}>
                {t("pods.page.secrets.new", "New Secret…")}
              </Button>
            }
          >
            {t(
              "pods.page.secrets.empty.body",
              "A secret keeps a password or key out of images, compose files and inspect output. A container gets it as a file in {{path}} or as an environment variable, from the Run dialog.",
              { path: "/run/secrets" },
            )}
          </EmptyState>
        }
      >
        <div className="table-frame">
          <Table aria-label={t("pods.page.secrets.table", "Secrets")} className="table" sortDescriptor={list.sort} onSortChange={list.setSort}>
            <TableHeader>
              <SortableColumn id="name" isRowHeader allowsSorting>
                {t("pods.page.secrets.columns.name", "Name")}
              </SortableColumn>
              <SortableColumn id="driver" allowsSorting className="col-driver">
                {t("pods.page.secrets.columns.driver", "Driver")}
              </SortableColumn>
              <SortableColumn id="created" allowsSorting className="col-created">
                {t("pods.page.secrets.columns.created", "Created")}
              </SortableColumn>
              <SortableColumn id="actions" className="col-actions">
                <span className="visually-hidden">{t("pods.page.secrets.columns.actions", "Actions")}</span>
              </SortableColumn>
            </TableHeader>
            <TableBody items={visible} dependencies={[t]}>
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
                      <IconButton size="sm" icon={Trash} label={t("pods.page.secrets.row.remove", "Remove secret {{name}}", { name: s.name })} onPress={() => void remove(s.name)} />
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

function UnitsTab() {
  const t = useT();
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
      notify(
        {
          tone: "ok",
          title: t("pods.page.units.action.done", { start: "Started {{service}}", stop: "Stopped {{service}}", other: "Restarted {{service}}" }, { select: action, service: unit.service }),
        },
        "success",
      );
    } catch (e) {
      notify(
        {
          tone: "danger",
          title: t(
            "pods.page.units.action.failed",
            { start: "Couldn't start {{service}}", stop: "Couldn't stop {{service}}", other: "Couldn't restart {{service}}" },
            { select: action, service: unit.service },
          ),
          description: (e as EngineErrorPayload).message,
        },
        "failure",
      );
    } finally {
      refresh();
      void queryClient.invalidateQueries({ queryKey: [engine, "containers"] });
    }
  };
  const remove = async (unit: QuadletUnit) => {
    const ok = await confirm({
      title: t("pods.page.units.remove.title", "Remove {{file}}?", { file: unit.file }),
      body: t(
        "pods.page.units.remove.body",
        {
          container: "systemd stops {{service}}, which removes the container it runs, and Quayside deletes the unit file. Volumes and images are kept.",
          other: "systemd stops {{service}}, and Quayside deletes the unit file. Volumes and images are kept.",
        },
        { select: unit.kind, service: unit.service },
      ),
      confirmLabel: t("pods.page.units.remove.confirm", "Remove Unit"),
    });
    if (!ok) return;
    try {
      await podmanApi.quadletRemove(engine, unit.file);
      notify({ tone: "ok", title: t("pods.page.units.remove.done", "Removed {{file}}", { file: unit.file }) }, "success");
    } catch (e) {
      notify({ tone: "danger", title: t("pods.page.units.remove.failed", "Couldn't remove {{file}}", { file: unit.file }), description: (e as EngineErrorPayload).message }, "failure");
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
      notify({ tone: "danger", title: t("pods.page.units.check.failed", "Couldn't check for systemd"), description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      setChecking(false);
    }
  };

  const items = useMemo(() => (units.data?.units ?? []).map((u) => ({ ...u, id: u.file })), [units.data]);
  // Rows React Aria keeps call the latest handlers.
  const rowActions = useLatestMethods({ act, remove });

  if (status.isPending) return <SkeletonRows rows={3} label={t("pods.page.units.check.loading", "Checking for systemd")} />;
  if (status.error) {
    return (
      <Banner
        tone="danger"
        icon={TriangleExclamationPoint}
        title={t("pods.page.units.check.failed", "Couldn't check for systemd")}
        actions={
          <Button size="sm" onPress={() => void status.refetch()}>
            {t("pods.page.units.check.retry", "Try Again")}
          </Button>
        }
      >
        {status.error.message}
      </Banner>
    );
  }
  if (status.data.support === "unsupported") {
    return (
      <EmptyState
        title={t("pods.page.units.unsupported.title", "systemd units aren't available here")}
        actions={
          <Button icon={RotateCw} isPending={checking} onPress={() => void checkAgain()}>
            {t("pods.page.units.unsupported.checkAgain", "Check Again")}
          </Button>
        }
      >
        {status.data.reason}
      </EmptyState>
    );
  }
  const when = startsWhen(status.data);
  const whenStarts = t("pods.page.units.row.starts", { machine: "When the machine starts", boot: "At boot", other: "At login" }, { select: when });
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
          {t("pods.page.units.refresh", "Refresh")}
        </Button>
        <Button icon={ServerCog} onPress={create}>
          {t("pods.page.units.new", "New Unit from a Container…")}
        </Button>
      </div>
      {kept.length > 0 && (
        <Banner
          tone="info"
          icon={Archive}
          title={t("pods.page.units.kept.title", { one: "Quayside kept the container a unit replaced", other: "Quayside kept the containers a unit replaced" }, { count: kept.length })}
          actions={
            <Button size="sm" icon={Trash} onPress={() => void removeKept(kept, t("pods.page.units.kept.what", "Their units run them now."))}>
              {t("pods.page.kept.remove.label", { one: "Remove the Original", other: "Remove the Originals" }, { count: kept.length })}
            </Button>
          }
        >
          {t(
            "pods.page.units.kept.body",
            { one: "{{names}}, stopped. Remove it once the service works.", other: "{{names}}, stopped. Remove them once the service works." },
            { count: kept.length, names: kept.map((c) => c.name).join(", ") },
          )}
        </Banner>
      )}
      <ListStates
        what="units"
        loading={t("pods.page.units.loading", "Loading units")}
        failed={(engine) => t("pods.page.units.failed", { named: "Couldn't list units from {{engine}}", other: "Couldn't list units from the engine" }, { select: engine ? "named" : "other", engine: engine ?? "" })}
        // Nothing filters the units, so every one is listed.
        fact={null}
        isPending={units.isPending}
        error={units.error}
        refetch={() => void units.refetch()}
        isRefetching={units.isRefetching}
        total={list.length}
        shown={list.length}
        onClearFilters={() => undefined}
        empty={
          <EmptyState
            title={t("pods.page.units.empty.title", "No units yet")}
            actions={
              <Button variant="primary" icon={ServerCog} onPress={create}>
                {t("pods.page.units.new", "New Unit from a Container…")}
              </Button>
            }
          >
            {t(
              "pods.page.units.empty.body",
              {
                machine: "Turn a container into a unit and systemd runs it from then on: it starts when the machine starts and restarts the way its restart policy says, whether Quayside is open or not.",
                boot: "Turn a container into a unit and systemd runs it from then on: it starts at boot and restarts the way its restart policy says, whether Quayside is open or not.",
                other: "Turn a container into a unit and systemd runs it from then on: it starts at login and restarts the way its restart policy says, whether Quayside is open or not.",
              },
              { select: when },
            )}
          </EmptyState>
        }
      >
        <div className="table-frame">
          <Table aria-label={t("pods.page.units.table", "systemd units")} className="table">
            <TableHeader>
              <SortableColumn id="unit" isRowHeader>
                {t("pods.page.units.columns.unit", "Unit")}
              </SortableColumn>
              <SortableColumn id="state">{t("pods.page.units.columns.state", "State")}</SortableColumn>
              <SortableColumn id="runs">{t("pods.page.units.columns.runs", "Runs")}</SortableColumn>
              <SortableColumn id="starts" className="col-created">
                {t("pods.page.units.columns.starts", "Starts")}
              </SortableColumn>
              <SortableColumn id="actions" className="col-actions">
                <span className="visually-hidden">{t("pods.page.units.columns.actions", "Actions")}</span>
              </SortableColumn>
            </TableHeader>
            <TableBody items={items} dependencies={[t, whenStarts]}>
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
                          {u.byQuayside ? ` · ${t("pods.page.units.row.byQuayside", "by Quayside")}` : ""}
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
                    <Cell>{u.atLogin ? <span>{whenStarts}</span> : <span className="subtle">{t("pods.page.units.row.byHand", "By hand")}</span>}</Cell>
                    <Cell>
                      <span className="cell-actions">
                        <ActionMenu
                          label={t("pods.page.units.row.actions", "Actions for {{file}}", { file: u.file })}
                          actions={[
                            active ? { id: "stop", label: t("pods.page.units.menu.stop", "Stop"), icon: StopIcon } : { id: "start", label: t("pods.page.units.menu.start", "Start"), icon: PlayIcon },
                            { id: "restart", label: t("pods.page.units.menu.restart", "Restart"), icon: RotateCw, disabled: !active },
                            { id: "view", label: t("pods.page.units.menu.viewFile", "View Unit File…"), icon: FileCode, separatorBefore: true },
                            { id: "remove", label: t("pods.page.units.menu.remove", "Remove…"), icon: Trash, danger: true, separatorBefore: true },
                          ]}
                          onAction={(id) => {
                            if (id === "view") setViewing(u);
                            else if (id === "remove") void rowActions.remove(u);
                            else void rowActions.act(u, id as UnitAction);
                          }}
                          trigger={
                            <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={t("pods.page.units.row.more", "More actions for {{file}}", { file: u.file })}>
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
                  <div className="dialog-header">
                  <Heading slot="title" className="dialog-title mono">
                    {viewing.file}
                  </Heading>
                  <p className="muted podman-sub">
                    <T
                      id="pods.page.units.view.runsAs"
                      message="systemd runs it as {{service}}, from {{dir}}."
                      values={{ service: <span className="mono">{viewing.service}</span>, dir: units.data?.dir ?? status.data.dir }}
                    />
                  </p>
                  </div>
                  <DialogBody>
                  <div className="podman-code" role="region" aria-label={t("pods.page.units.view.code", "{{file}} as it is", { file: viewing.file })} tabIndex={0}>
                    <CodeView text={viewing.text} lang="ini" />
                  </div>
                  </DialogBody>
                  <div className="dialog-actions">
                    <Button onPress={close}>{t("pods.page.units.view.close", "Close")}</Button>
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
