import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowLeft, Eye, FileText, Pencil, ShipWheel, Trash, TriangleExclamationPoint } from "lucide-react";
import { useMemo, useState } from "react";
import { Cell, Header, ListBox, ListBoxItem, ListBoxSection, Row, Tab, Table, TableBody, TableHeader, TabList, TabPanel, Tabs, TextArea, TextField, type Key } from "react-aria-components";
import { useSearchParams } from "react-router";
import { DiffView } from "../components/ai/DiffView";
import { CodeView } from "../components/FilePreview";
import { HelmReleases, HelmReleaseView } from "../components/HelmReleases";
import { KubeControls } from "../components/Kube";
import { KubeSetup, MetricsOff } from "../components/KubeCluster";
import { KubeUnreachable } from "../components/KubeUnreachable";
import { PageHeading } from "../components/PageHeading";
import { Lamp, type LampSpec } from "../components/status";
import { Banner, Button, EmptyState, SearchFilter, SkeletonRows } from "../components/ui";
import { Usage } from "../components/Usage";
import type { DiffLine } from "../lib/ai";
import type { KubeObjectRow, KubeResourceKind } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useT, type Translate } from "../lib/i18n";
import { KUBE_STATUS_KEY, kubeApi, since, useKubeSelect, useKubeStatus } from "../lib/kube";
import { QUAYSIDE_CONTEXT, reachOf } from "../lib/kubeRecovery";
import { formatCpu, formatMemory, useKubeMetrics, usageKey, usageSeries, useUsageVersion, type KubeMetrics, type MetricsScope } from "../lib/kubeMetrics";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";
import { matches, SortableColumn, TableFrame } from "../lib/list";
import { useUi } from "../lib/ui";
import { DocsButton } from "../components/DocsButton";

/** The cluster browser (docs/kubernetes.md#the-cluster-browser): every kind the API server serves, and each object's YAML, describe and events. */

const HELM = "helm-releases";
// i18n-ignore: the backend's category names, as keys; categoryLabels translates them
const CATEGORY_ORDER = ["Workloads", "Network", "Config", "Storage", "Access", "Cluster", "Custom resources"];

/** Each category's heading, by the name the backend sends. */
function categoryLabels(t: Translate): Record<string, string> {
  return {
    Workloads: t("kubeBrowser.categories.workloads", "Workloads"),
    Network: t("kubeBrowser.categories.network", "Network"),
    Config: t("kubeBrowser.categories.config", "Config"),
    Storage: t("kubeBrowser.categories.storage", "Storage"),
    Access: t("kubeBrowser.categories.access", "Access"),
    Cluster: t("kubeBrowser.categories.cluster", "Cluster"),
    "Custom resources": t("kubeBrowser.categories.custom", "Custom resources"),
  };
}

function rowLamp(r: Pick<KubeObjectRow, "status" | "healthy">, t: Translate): LampSpec {
  const label = r.status ?? t("kubeBrowser.status.none", "No status");
  if (r.healthy === true) return { tone: "ok", label, icon: ShipWheel, filled: false };
  if (r.healthy === false) return { tone: "warn", label, icon: TriangleExclamationPoint };
  return { tone: "idle", label, icon: ShipWheel, filled: false };
}

function Problem({ error }: { error: unknown }) {
  const message = (error as { message?: string } | null)?.message ?? String(error);
  return <Banner tone="danger" icon={TriangleExclamationPoint} title={message} />;
}

function KindList({ kinds, selected, onSelect }: { kinds: KubeResourceKind[]; selected: string | null; onSelect: (resource: string) => void }) {
  const t = useT();
  const [query, setQuery] = useState("");
  const shown = kinds.filter((k) => matches(query, k.kind, k.resource, ...k.shortNames));
  const groups = CATEGORY_ORDER.map((c) => ({ category: c, kinds: shown.filter((k) => k.category === c) })).filter((g) => g.kinds.length > 0);
  const labels = categoryLabels(t);
  return (
    <div className="kube-kinds">
      <SearchFilter label={t("kubeBrowser.kinds.filter", "Filter kinds")} value={query} onChange={setQuery} placeholder={t("kubeBrowser.kinds.filterPlaceholder", "Filter kinds…")} />
      <ListBox
        aria-label={t("kubeBrowser.kinds.label", "Kinds")}
        className="kube-kind-list"
        selectionMode="single"
        disallowEmptySelection
        selectedKeys={selected ? [selected] : []}
        onSelectionChange={(keys) => {
          const key = [...(keys as Set<Key>)][0];
          if (key) onSelect(String(key));
        }}
      >
        <ListBoxSection className="kube-kind-group">
          {/* i18n-ignore: a product name */}
          <Header className="kube-kind-heading">Helm</Header>
          <ListBoxItem id={HELM} className="kube-kind" textValue={t("kubeBrowser.kinds.helmReleases", "Helm releases")}>
            {t("kubeBrowser.kinds.releases", "Releases")}
          </ListBoxItem>
        </ListBoxSection>
        {groups.map((g) => (
          <ListBoxSection key={g.category} className="kube-kind-group">
            <Header className="kube-kind-heading">{labels[g.category] ?? g.category}</Header>
            {g.kinds.map((k) => (
              <ListBoxItem key={k.resource} id={k.resource} className="kube-kind" textValue={k.kind}>
                <span translate="no">{k.kind}</span>
                {g.category === "Custom resources" && (
                  <span className="subtle mono kube-kind-group-name" translate="no">
                    {k.apiVersion.split("/")[0]}
                  </span>
                )}
              </ListBoxItem>
            ))}
          </ListBoxSection>
        ))}
      </ListBox>
    </div>
  );
}

type Col = ColumnSpec & { id: string; label: string; className: string };

function objectColumns(t: Translate): Col[] {
  return [
    { id: "name", label: t("kubeBrowser.columns.name", "Name"), className: "", min: 160, max: 420, grow: 1 },
    { id: "namespace", label: t("kubeBrowser.columns.namespace", "Namespace"), className: "", min: 96, max: 200, hide: 2 },
    { id: "status", label: t("kubeBrowser.columns.status", "Status"), className: "col-status", min: 110, max: 220, keep: true },
    { id: "detail", label: t("kubeBrowser.columns.detail", "Detail"), className: "", min: 120, max: 360, grow: 1, hide: 1 },
    { id: "age", label: t("kubeBrowser.columns.age", "Age"), className: "", min: 72, max: 110, hide: 3 },
  ];
}

/** CPU and memory beside the status, for the kinds the metrics API reads; they hide after the detail. */
function usageColumns(t: Translate): Col[] {
  return [
    { id: "cpu", label: t("kubeBrowser.columns.cpu", "CPU"), className: "col-usage", min: 132, max: 180, keep: true, hide: 0.5 },
    { id: "memory", label: t("kubeBrowser.columns.memory", "Memory"), className: "col-usage", min: 148, max: 200, keep: true, hide: 0.6 },
  ];
}

const USAGE_SCOPE: Partial<Record<string, MetricsScope>> = { nodes: "nodes", pods: "pods" };

interface RowUsage {
  cpu: number;
  memory: number;
  cpuOf: number | null;
  memoryOf: number | null;
  key: string;
}

function rowUsage(context: string, metrics: KubeMetrics, scope: MetricsScope, r: KubeObjectRow): RowUsage | null {
  if (scope === "nodes") {
    const n = metrics.nodes.find((x) => x.name === r.name);
    return n ? { cpu: n.cpuMillis, memory: n.memoryBytes, cpuOf: n.cpuAllocatableMillis, memoryOf: n.memoryAllocatableBytes, key: usageKey(context, "node", null, n.name) } : null;
  }
  const p = metrics.pods.find((x) => x.name === r.name && x.namespace === r.namespace);
  return p ? { cpu: p.cpuMillis, memory: p.memoryBytes, cpuOf: null, memoryOf: null, key: usageKey(context, "pod", p.namespace, p.name) } : null;
}

function ObjectTable({ context, kind, namespace, onOpen }: { context: string; kind: KubeResourceKind; namespace: string | null; onOpen: (row: KubeObjectRow) => void }) {
  const t = useT();
  const [query, setQuery] = useState("");
  const list = useQuery({
    queryKey: ["kube", "objects", context, kind.resource, kind.namespaced ? namespace : null],
    queryFn: () => kubeApi.objects(context, kind.resource, kind.namespaced ? namespace : null),
    refetchInterval: 15_000,
    retry: false,
  });
  const scope = USAGE_SCOPE[kind.resource];
  const metrics = useKubeMetrics(context, kind.namespaced ? namespace : null, scope ?? "nodes", !!scope);
  const usageVersion = useUsageVersion();
  const usage = scope && metrics.data?.available ? metrics.data : null;
  const rows = useMemo(() => (list.data?.rows ?? []).filter((r) => matches(query, r.name, r.namespace ?? "", r.status ?? "", r.detail ?? "")), [list.data, query]);
  // The same objects from render to render, so React Aria keeps the rows it has (docs/performance.md).
  const items = useMemo(() => rows.map((r) => ({ ...r, id: `${r.namespace ?? ""}/${r.name}` })), [rows]);
  const allColumns = useMemo(() => ({ object: objectColumns(t), usage: usageColumns(t) }), [t]);
  const specs = useMemo(() => {
    const base = allColumns.object.filter((c) => c.id !== "namespace" || kind.namespaced);
    if (!usage) return base;
    const at = base.findIndex((c) => c.id === "status") + 1;
    return [...base.slice(0, at), ...allColumns.usage, ...base.slice(at)];
  }, [kind.namespaced, usage, allColumns]);
  const layout = useColumnLayout("kube-objects", specs, rows);
  const columns = layout.columns;
  return (
    <section className="kube-objects" aria-label={kind.kind}>
      <div className="toolbar" role="search">
        <SearchFilter
          label={t("kubeBrowser.objects.filter", "Filter {{kind}}", { kind: kind.kind })}
          value={query}
          onChange={setQuery}
          placeholder={t("kubeBrowser.objects.filterPlaceholder", "Filter {{kind}}…", { kind: kind.kind })}
        />
        {list.data && <span className="subtle">{t("kubeBrowser.objects.count", { one: "{{count}} object", other: "{{count}} objects" }, { count: rows.length })}</span>}
        {usage && <span className="subtle kube-usage-note">{t("kubeBrowser.objects.usageNote", "CPU and memory every 15 seconds")}</span>}
      </div>
      {scope && metrics.data && !metrics.data.available && <MetricsOff context={context} reason={metrics.data.reason} />}
      {list.data?.warnings.map((w) => (
        <Banner key={w} tone="warn" icon={TriangleExclamationPoint} title={t("kubeBrowser.objects.warning", "Some objects aren't listed")}>
          {w}
        </Banner>
      ))}
      {list.isPending ? (
        <SkeletonRows rows={4} label={t("kubeBrowser.objects.loading", "Loading {{kind}}", { kind: kind.kind })} />
      ) : list.error && reachOf(list.error) ? (
        <KubeUnreachable context={context} error={list.error} onRetry={() => void list.refetch()} retrying={list.isFetching} />
      ) : list.error ? (
        <Problem error={list.error} />
      ) : rows.length === 0 ? (
        <EmptyState title={t("kubeBrowser.objects.empty.title", "No {{kind}} objects", { kind: kind.kind })}>
          {namespace && kind.namespaced ? t("kubeBrowser.objects.empty.namespace", "There are none in {{namespace}}.", { namespace }) : t("kubeBrowser.objects.empty.cluster", "The cluster has none.")}
        </EmptyState>
      ) : (
        <TableFrame ref={layout.ref} {...layout.containerProps} rows={items.length}>
          <Table
            aria-label={t("kubeBrowser.objects.table", "{{kind}} objects", { kind: kind.kind })}
            className="table"
            onRowAction={(key) => onOpen(rows.find((r) => `${r.namespace ?? ""}/${r.name}` === key)!)}
          >
            <TableHeader columns={columns} dependencies={[layout.columnProps]}>
              {(col) => (
                <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className} allowsSorting={false} isRowHeader={col.id === "name"}>
                  {col.label}
                </SortableColumn>
              )}
            </TableHeader>
            <TableBody items={items} dependencies={[columns, usage, usageVersion, list.dataUpdatedAt, t]}>
              {(r) => (
                // Ages (`since`) come up to date with each read of the list.
                <Row id={r.id} columns={columns} className="react-aria-Row" dependencies={[usage, usageVersion, list.dataUpdatedAt, t]}>
                  {(col) => {
                    switch (col.id) {
                      case "name":
                        return (
                          <Cell textValue={r.name}>
                            <span className="cell-title mono truncate" translate="no" title={r.name}>
                              {r.name}
                            </span>
                          </Cell>
                        );
                      case "namespace":
                        return (
                          <Cell textValue={r.namespace ?? ""}>
                            <span className="mono subtle truncate" translate="no">
                              {r.namespace}
                            </span>
                          </Cell>
                        );
                      case "status":
                        return <Cell textValue={r.status ?? ""}>{r.status ? <Lamp spec={rowLamp(r, t)} /> : <span className="subtle">—</span>}</Cell>;
                      case "cpu":
                      case "memory": {
                        const u = usage && scope ? rowUsage(context, usage, scope, r) : null;
                        if (!u) return <Cell textValue="">{<span className="subtle">—</span>}</Cell>;
                        const cpu = col.id === "cpu";
                        const format = cpu ? formatCpu : formatMemory;
                        const value = cpu ? u.cpu : u.memory;
                        return (
                          <Cell textValue={format(value)}>
                            <Usage
                              value={value}
                              of={cpu ? u.cpuOf : u.memoryOf}
                              series={usageSeries(u.key)?.[cpu ? "cpu" : "memory"] ?? []}
                              label={cpu ? t("kubeBrowser.objects.cpuOf", "CPU of {{name}}", { name: r.name }) : t("kubeBrowser.objects.memoryOf", "Memory of {{name}}", { name: r.name })}
                              format={format}
                            />
                          </Cell>
                        );
                      }
                      case "detail":
                        return (
                          <Cell textValue={r.detail ?? ""}>
                            <span className="subtle truncate" title={r.detail ?? undefined}>
                              {r.detail}
                            </span>
                          </Cell>
                        );
                      default:
                        return (
                          <Cell>
                            <span className="subtle num">{r.created ? since(r.created) : ""}</span>
                          </Cell>
                        );
                    }
                  }}
                </Row>
              )}
            </TableBody>
          </Table>
        </TableFrame>
      )}
    </section>
  );
}

function YamlPanel({ context, kind, row }: { context: string; kind: KubeResourceKind; row: KubeObjectRow }) {
  const t = useT();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const [reveal, setReveal] = useState(false);
  const [draft, setDraft] = useState<string | null>(null);
  const [preview, setPreview] = useState<DiffLine[] | null>(null);
  const [busy, setBusy] = useState(false);
  const secret = kind.kind === "Secret";
  const key = ["kube", "yaml", context, kind.resource, row.namespace, row.name, reveal];
  const yaml = useQuery({ queryKey: key, queryFn: () => kubeApi.objectYaml(context, kind.resource, row.namespace, row.name, reveal), retry: false });
  const editable = kind.canUpdate && (!secret || reveal);

  const review = async () => {
    setBusy(true);
    try {
      setPreview(await kubeApi.objectPreview(context, draft ?? ""));
    } catch (e) {
      notify({ tone: "danger", title: t("kubeBrowser.yaml.reviewFailed", "The cluster wouldn't take that change"), description: (e as { message: string }).message }, "failure");
    } finally {
      setBusy(false);
    }
  };
  const apply = async () => {
    setBusy(true);
    try {
      const out = await kubeApi.objectReplace(context, draft ?? "");
      notify({ tone: "ok", title: t("kubeBrowser.yaml.changed", "Changed {{name}}", { name: row.name }), description: out }, "success");
      setDraft(null);
      setPreview(null);
      void queryClient.invalidateQueries({ queryKey: ["kube"] });
    } catch (e) {
      notify({ tone: "danger", title: t("kubeBrowser.yaml.changeFailed", "Couldn't change {{name}}", { name: row.name }), description: (e as { message: string }).message }, "failure");
    } finally {
      setBusy(false);
    }
  };

  if (yaml.isPending) return <SkeletonRows rows={6} label={t("kubeBrowser.yaml.loading", "Loading YAML")} />;
  if (yaml.error) return <Problem error={yaml.error} />;
  return (
    <div className="kube-yaml">
      <div className="toolbar">
        {secret && !reveal && (
          <Button size="sm" icon={Eye} onPress={() => setReveal(true)}>
            {t("kubeBrowser.yaml.showValues", "Show Values")}
          </Button>
        )}
        {draft === null ? (
          kind.canUpdate && (
            <Button size="sm" icon={Pencil} isDisabled={!editable} onPress={() => setDraft(yaml.data ?? "")}>
              {t("kubeBrowser.yaml.edit", "Edit")}
            </Button>
          )
        ) : (
          <>
            <Button size="sm" variant="primary" isPending={busy} onPress={() => void (preview ? apply() : review())}>
              {preview ? t("kubeBrowser.yaml.apply", "Apply") : t("kubeBrowser.yaml.review", "Review Changes")}
            </Button>
            <Button
              size="sm"
              variant="quiet"
              onPress={() => {
                setDraft(null);
                setPreview(null);
              }}
            >
              {t("kubeBrowser.yaml.cancel", "Cancel")}
            </Button>
          </>
        )}
        {secret && !reveal && <span className="subtle">{t("kubeBrowser.yaml.hidden", "Values are hidden. Show them to edit this Secret.")}</span>}
      </div>
      {preview ? (
        preview.length === 0 ? (
          <Banner tone="info" icon={FileText} title={t("kubeBrowser.yaml.unchanged.title", "Nothing changes")}>
            {t("kubeBrowser.yaml.unchanged.body", "The cluster would store the same object.")}
          </Banner>
        ) : (
          <DiffView file={`${row.name}.yaml`} diff={preview} />
        )
      ) : draft !== null ? (
        <TextField className="field kube-yaml-edit" value={draft} onChange={setDraft} aria-label={t("kubeBrowser.yaml.editor", "YAML of {{name}}", { name: row.name })}>
          <TextArea className="input mono" spellCheck={false} rows={24} />
        </TextField>
      ) : (
        <CodeView text={yaml.data ?? ""} lang="yaml" />
      )}
    </div>
  );
}

function ObjectDetail({ context, kind, row, onBack }: { context: string; kind: KubeResourceKind; row: KubeObjectRow; onBack: () => void }) {
  const t = useT();
  const { confirm } = useUi();
  const { notify } = useActivity();
  const queryClient = useQueryClient();
  const describe = useQuery({ queryKey: ["kube", "describe", context, kind.resource, row.namespace, row.name], queryFn: () => kubeApi.objectDescribe(context, kind.resource, row.namespace, row.name), retry: false });
  const events = useQuery({ queryKey: ["kube", "events", context, kind.kind, row.namespace, row.name], queryFn: () => kubeApi.objectEvents(context, row.namespace, kind.kind, row.name), retry: false });
  const remove = async () => {
    const ok = await confirm({
      title: t("kubeBrowser.delete.title", "Delete {{kind}} {{name}}?", { kind: kind.kind, name: row.name }),
      body: row.namespace
        ? t(
            "kubeBrowser.delete.bodyNamespace",
            "Quayside runs kubectl delete on {{kind}} {{name}} in {{namespace}}, on context {{context}}. What owns it, like a Deployment for a pod, may create it again.",
            { kind: kind.kind, name: row.name, namespace: row.namespace, context },
          )
        : t(
            "kubeBrowser.delete.body",
            "Quayside runs kubectl delete on {{kind}} {{name}}, on context {{context}}. What owns it, like a Deployment for a pod, may create it again.",
            { kind: kind.kind, name: row.name, context },
          ),
      confirmLabel: t("kubeBrowser.delete.confirm", "Delete"),
      tone: "danger",
    });
    if (!ok) return;
    try {
      const out = await kubeApi.objectDelete(context, kind.resource, row.namespace, row.name);
      notify({ tone: "ok", title: out || t("kubeBrowser.delete.done", "Deleted {{name}}", { name: row.name }) }, "success");
      void queryClient.invalidateQueries({ queryKey: ["kube", "objects"] });
      onBack();
    } catch (e) {
      notify({ tone: "danger", title: t("kubeBrowser.delete.failed", "Couldn't delete {{name}}", { name: row.name }), description: (e as { message: string }).message }, "failure");
    }
  };
  return (
    <section className="kube-object" aria-label={`${kind.kind} ${row.name}`}>
      <header className="kube-object-head">
        <Button size="sm" variant="quiet" icon={ArrowLeft} onPress={onBack}>
          {kind.kind}
        </Button>
        <h2 className="kube-object-name mono" translate="no">
          {row.name}
        </h2>
        {row.namespace && <span className="subtle mono">{row.namespace}</span>}
        {row.status && <Lamp spec={rowLamp(row, t)} />}
        <span className="toolbar-spacer" />
        {kind.canDelete && (
          <Button size="sm" variant="quiet" icon={Trash} onPress={() => void remove()}>
            {t("kubeBrowser.delete.label", "Delete…")}
          </Button>
        )}
      </header>
      <Tabs className="tabs">
        <TabList aria-label={t("kubeBrowser.detail.views", "Object views")} className="tab-list">
          <Tab id="yaml" className="tab">
            {/* i18n-ignore: a format's name */}
            YAML
          </Tab>
          <Tab id="describe" className="tab">
            {t("kubeBrowser.detail.describe", "Describe")}
          </Tab>
          <Tab id="events" className="tab">
            {events.data?.length ? t("kubeBrowser.detail.eventsCount", "Events ({{count}})", { count: events.data.length }) : t("kubeBrowser.detail.events", "Events")}
          </Tab>
        </TabList>
        <TabPanel id="yaml" className="tab-panel">
          <YamlPanel context={context} kind={kind} row={row} />
        </TabPanel>
        <TabPanel id="describe" className="tab-panel">
          {describe.isPending ? (
            <SkeletonRows rows={6} label={t("kubeBrowser.detail.loading", "Loading")} />
          ) : describe.error ? (
            <Problem error={describe.error} />
          ) : (
            // i18n-ignore: the command whose output this is
            <pre className="kube-describe mono" tabIndex={0} aria-label={`kubectl describe ${row.name}`}>
              {describe.data}
            </pre>
          )}
        </TabPanel>
        <TabPanel id="events" className="tab-panel">
          {events.isPending ? (
            <SkeletonRows rows={4} label={t("kubeBrowser.detail.loading", "Loading")} />
          ) : events.error ? (
            <Problem error={events.error} />
          ) : (events.data ?? []).length === 0 ? (
            <EmptyState title={t("kubeBrowser.events.empty.title", "No events")}>
              {t("kubeBrowser.events.empty.body", "Kubernetes hasn't reported anything about it lately. Events are kept for an hour by default.")}
            </EmptyState>
          ) : (
            <ul className="kube-events" aria-label={t("kubeBrowser.events.label", "Events, newest first")}>
              {events.data!.map((e) => (
                <li key={`${e.reason}/${e.message}/${e.lastSeen}`} className="kube-event">
                  {e.warning ? (
                    <TriangleExclamationPoint size={14} className="kube-event-icon" aria-label={t("kubeBrowser.events.warning", "Warning")} />
                  ) : (
                    <FileText size={14} className="kube-event-icon" aria-label={t("kubeBrowser.events.normal", "Normal")} />
                  )}
                  <span className="kube-event-head">
                    <strong>{e.reason}</strong>
                    {e.count > 1 && <span className="subtle">×{e.count}</span>}
                    {e.lastSeen && <span className="subtle">{since(e.lastSeen)}</span>}
                  </span>
                  <span className="kube-event-message">{e.message}</span>
                </li>
              ))}
            </ul>
          )}
        </TabPanel>
      </Tabs>
    </section>
  );
}

/** Before there's a context to browse: the set-up steps, or the contexts to pick from. */
function NoCluster() {
  const t = useT();
  const status = useKubeStatus();
  const queryClient = useQueryClient();
  const select = useKubeSelect();
  const s = status.data;
  if (!s) return <SkeletonRows rows={4} label={t("kubeBrowser.setup.checking", "Checking Kubernetes")} />;
  if (s.problem) {
    return (
      <section className="kube-setup kube-setup-page" aria-labelledby="kube-setup-title">
        <h2 id="kube-setup-title" className="kube-title">
          {t("kubeBrowser.setup.title", "Set up Kubernetes")}
        </h2>
        <KubeSetup status={s} checking={status.isFetching} onRecheck={() => void queryClient.invalidateQueries({ queryKey: KUBE_STATUS_KEY })} />
      </section>
    );
  }
  const shown = s.contexts.slice(0, 6);
  return (
    <EmptyState
      title={t("kubeBrowser.choose.title", "Choose a cluster")}
      art={<ShipWheel size={40} aria-hidden="true" />}
      actions={shown.map((c) => (
        <Button key={c.name} size="sm" icon={ShipWheel} onPress={() => void select(c.name, c.namespace ?? "default")}>
          <span translate="no">{c.name}</span>
        </Button>
      ))}
    >
      {s.contexts.length > shown.length
        ? t("kubeBrowser.choose.more", "Pick one here, or any context with the Kubernetes button above.")
        : t("kubeBrowser.choose.body", "Pick the context to browse. The Kubernetes button above changes it later.")}
    </EmptyState>
  );
}

export function KubeBrowserPage() {
  const t = useT();
  const status = useKubeStatus();
  const [params, setParams] = useSearchParams();
  const context = status.data?.context ?? null;
  const namespace = status.data?.namespace ?? null;
  const kinds = useQuery({ queryKey: ["kube", "kinds", context], queryFn: () => kubeApi.kinds(context!), enabled: !!context, staleTime: 5 * 60_000, retry: false });
  const selected = params.get("kind") ?? "deployments.apps";
  const kind = useMemo(() => kinds.data?.find((k) => k.resource === selected) ?? null, [kinds.data, selected]);
  const objectName = params.get("name");
  const objectNamespace = params.get("ns");
  const set = (next: Record<string, string | null>) =>
    setParams((p) => {
      for (const [k, v] of Object.entries(next)) {
        if (v === null) p.delete(k);
        else p.set(k, v);
      }
      return p;
    });
  const open: KubeObjectRow | null = objectName ? { name: objectName, namespace: objectNamespace, created: null, status: null, healthy: null, detail: null } : null;

  return (
    <div className="page kube-browser">
      <header className="page-header">
        <div className="page-title">
          {/* i18n-ignore: a product name */}
          <PageHeading icon="kubernetes">Kubernetes</PageHeading>
        </div>
        <div className="header-actions">
          <DocsButton />
          <KubeControls />
        </div>
      </header>
      {!context ? (
        <NoCluster />
      ) : kinds.error && (reachOf(kinds.error) || context === QUAYSIDE_CONTEXT) ? (
        <KubeUnreachable context={context} error={kinds.error} onRetry={() => void kinds.refetch()} retrying={kinds.isFetching} />
      ) : kinds.error ? (
        <Problem error={kinds.error} />
      ) : (
        <div className="kube-browser-body">
          {kinds.data ? (
            <KindList kinds={kinds.data} selected={selected} onSelect={(resource) => set({ kind: resource, name: null, ns: null })} />
          ) : (
            <SkeletonRows rows={8} label={t("kubeBrowser.kinds.loading", "Loading kinds")} />
          )}
          <div className="kube-browser-main">
            {selected === HELM ? (
              objectName && objectNamespace ? (
                <HelmReleaseView key={`${context}/${objectNamespace}/${objectName}`} context={context} namespace={objectNamespace} name={objectName} onBack={() => set({ name: null, ns: null })} />
              ) : (
                <HelmReleases context={context} namespace={namespace} onOpen={(r) => set({ name: r.name, ns: r.namespace })} />
              )
            ) : !kind ? (
              kinds.data && <EmptyState title={t("kubeBrowser.kinds.missing.title", "That kind isn't on this cluster")}>{t("kubeBrowser.kinds.missing.body", "Choose another kind.")}</EmptyState>
            ) : open ? (
              <ObjectDetail
                key={`${context}/${kind.resource}/${open.namespace ?? ""}/${open.name}`}
                context={context}
                kind={kind}
                row={open}
                onBack={() => set({ name: null, ns: null })}
              />
            ) : (
              <ObjectTable context={context} kind={kind} namespace={namespace} onOpen={(r) => set({ name: r.name, ns: r.namespace })} />
            )}
          </div>
        </div>
      )}
    </div>
  );
}
