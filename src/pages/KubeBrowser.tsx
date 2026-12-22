import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowLeft, Eye, FileText, Pencil, ShipWheel, Trash, TriangleExclamationPoint } from "lucide-react";
import { useMemo, useState } from "react";
import { Cell, Header, ListBox, ListBoxItem, ListBoxSection, Row, Tab, Table, TableBody, TableHeader, TabList, TabPanel, Tabs, TextArea, TextField, type Key } from "react-aria-components";
import { useSearchParams } from "react-router";
import { DiffView } from "../components/ai/DiffView";
import { CodeView } from "../components/FilePreview";
import { KubeControls } from "../components/Kube";
import { KubeSetup } from "../components/KubeCluster";
import { PageHeading } from "../components/PageHeading";
import { Lamp, type LampSpec } from "../components/status";
import { Banner, Button, EmptyState, SearchFilter, SkeletonRows } from "../components/ui";
import type { DiffLine } from "../lib/ai";
import type { HelmRelease, KubeObjectRow, KubeResourceKind } from "../lib/api";
import { useActivity } from "../lib/activity";
import { pluralize } from "../lib/format";
import { KUBE_STATUS_KEY, kubeApi, since, useKubeSelect, useKubeStatus } from "../lib/kube";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";
import { matches, SortableColumn, TableFrame } from "../lib/list";
import { useUi } from "../lib/ui";

/** The cluster browser (docs/kubernetes.md#the-cluster-browser): every kind the API server serves, and each object's YAML, describe and events. */

const HELM = "helm-releases";
const CATEGORY_ORDER = ["Workloads", "Network", "Config", "Storage", "Access", "Cluster", "Custom resources"];

function rowLamp(r: Pick<KubeObjectRow, "status" | "healthy">): LampSpec {
  const label = r.status ?? "No status";
  if (r.healthy === true) return { tone: "ok", label, icon: ShipWheel, filled: false };
  if (r.healthy === false) return { tone: "warn", label, icon: TriangleExclamationPoint };
  return { tone: "idle", label, icon: ShipWheel, filled: false };
}

function Problem({ error }: { error: unknown }) {
  const message = (error as { message?: string } | null)?.message ?? String(error);
  return <Banner tone="danger" icon={TriangleExclamationPoint} title={message} />;
}

function KindList({ kinds, selected, onSelect }: { kinds: KubeResourceKind[]; selected: string | null; onSelect: (resource: string) => void }) {
  const [query, setQuery] = useState("");
  const shown = kinds.filter((k) => matches(query, k.kind, k.resource, ...k.shortNames));
  const groups = CATEGORY_ORDER.map((c) => ({ category: c, kinds: shown.filter((k) => k.category === c) })).filter((g) => g.kinds.length > 0);
  return (
    <div className="kube-kinds">
      <SearchFilter label="Filter kinds" value={query} onChange={setQuery} placeholder="Filter kinds…" />
      <ListBox
        aria-label="Kinds"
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
          <Header className="kube-kind-heading">Helm</Header>
          <ListBoxItem id={HELM} className="kube-kind" textValue="Helm releases">
            Releases
          </ListBoxItem>
        </ListBoxSection>
        {groups.map((g) => (
          <ListBoxSection key={g.category} className="kube-kind-group">
            <Header className="kube-kind-heading">{g.category}</Header>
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

const OBJECT_COLUMNS: Col[] = [
  { id: "name", label: "Name", className: "", min: 160, max: 420, grow: 1 },
  { id: "namespace", label: "Namespace", className: "", min: 96, max: 200, hide: 2 },
  { id: "status", label: "Status", className: "col-status", min: 110, max: 220, keep: true },
  { id: "detail", label: "Detail", className: "", min: 120, max: 360, grow: 1, hide: 1 },
  { id: "age", label: "Age", className: "", min: 72, max: 110, hide: 3 },
];

const HELM_COLUMNS: Col[] = [
  { id: "name", label: "Release", className: "", min: 140, max: 320, grow: 1 },
  { id: "namespace", label: "Namespace", className: "", min: 96, max: 200, hide: 3 },
  { id: "chart", label: "Chart", className: "", min: 140, max: 320, grow: 1, hide: 1 },
  { id: "app", label: "App version", className: "", min: 96, max: 160, hide: 2 },
  { id: "revision", label: "Revision", className: "", min: 80, max: 100, hide: 4 },
  { id: "status", label: "Status", className: "col-status", min: 110, max: 200, keep: true },
  { id: "updated", label: "Updated", className: "", min: 80, max: 120, hide: 5 },
];

function ObjectTable({ context, kind, namespace, onOpen }: { context: string; kind: KubeResourceKind; namespace: string | null; onOpen: (row: KubeObjectRow) => void }) {
  const [query, setQuery] = useState("");
  const list = useQuery({
    queryKey: ["kube", "objects", context, kind.resource, kind.namespaced ? namespace : null],
    queryFn: () => kubeApi.objects(context, kind.resource, kind.namespaced ? namespace : null),
    refetchInterval: 15_000,
    retry: false,
  });
  const rows = (list.data?.rows ?? []).filter((r) => matches(query, r.name, r.namespace ?? "", r.status ?? "", r.detail ?? ""));
  const specs = useMemo(() => OBJECT_COLUMNS.filter((c) => c.id !== "namespace" || kind.namespaced), [kind.namespaced]);
  const layout = useColumnLayout("kube-objects", specs, rows);
  const columns = layout.columns;
  return (
    <section className="kube-objects" aria-label={kind.kind}>
      <div className="toolbar" role="search">
        <SearchFilter label={`Filter ${kind.kind}`} value={query} onChange={setQuery} placeholder={`Filter ${kind.kind}…`} />
        {list.data && <span className="subtle">{pluralize(rows.length, "object")}</span>}
      </div>
      {list.data?.warnings.map((w) => (
        <Banner key={w} tone="warn" icon={TriangleExclamationPoint} title="Some objects aren't listed">
          {w}
        </Banner>
      ))}
      {list.isPending ? (
        <SkeletonRows rows={4} label={`Loading ${kind.kind}`} />
      ) : list.error ? (
        <Problem error={list.error} />
      ) : rows.length === 0 ? (
        <EmptyState title={`No ${kind.kind} objects`}>{namespace && kind.namespaced ? `There are none in ${namespace}.` : "The cluster has none."}</EmptyState>
      ) : (
        <TableFrame ref={layout.ref} {...layout.containerProps}>
          <Table aria-label={`${kind.kind} objects`} className="table" onRowAction={(key) => onOpen(rows.find((r) => `${r.namespace ?? ""}/${r.name}` === key)!)}>
            <TableHeader columns={columns} dependencies={[layout.columnProps]}>
              {(col) => (
                <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className} allowsSorting={false} isRowHeader={col.id === "name"}>
                  {col.label}
                </SortableColumn>
              )}
            </TableHeader>
            <TableBody items={rows.map((r) => ({ ...r, id: `${r.namespace ?? ""}/${r.name}` }))} dependencies={[columns]}>
              {(r) => (
                <Row id={r.id} columns={columns} className="react-aria-Row">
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
                        return <Cell textValue={r.status ?? ""}>{r.status ? <Lamp spec={rowLamp(r)} /> : <span className="subtle">—</span>}</Cell>;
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

function HelmTable({ context, namespace }: { context: string; namespace: string | null }) {
  const list = useQuery({ queryKey: ["kube", "helm", context, namespace], queryFn: () => kubeApi.helmReleases(context, namespace), retry: false });
  const releases: HelmRelease[] = list.data ?? [];
  const layout = useColumnLayout("kube-helm", HELM_COLUMNS, releases);
  const columns = layout.columns;
  if (list.isPending) return <SkeletonRows rows={3} label="Loading Helm releases" />;
  if (list.error) return <Problem error={list.error} />;
  if (releases.length === 0) return <EmptyState title="No Helm releases">Charts installed with Helm 3 show here, read from the Secrets Helm keeps for each release.</EmptyState>;
  return (
    <TableFrame ref={layout.ref} {...layout.containerProps}>
      <Table aria-label="Helm releases" className="table">
        <TableHeader columns={columns} dependencies={[layout.columnProps]}>
          {(col) => (
            <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className} allowsSorting={false} isRowHeader={col.id === "name"}>
              {col.label}
            </SortableColumn>
          )}
        </TableHeader>
        <TableBody items={releases.map((r) => ({ ...r, id: `${r.namespace}/${r.name}` }))} dependencies={[columns]}>
          {(r) => (
            <Row id={r.id} columns={columns} className="react-aria-Row">
              {(col) => {
                switch (col.id) {
                  case "name":
                    return (
                      <Cell textValue={r.name}>
                        <span className="cell-title mono truncate" translate="no">
                          {r.name}
                        </span>
                      </Cell>
                    );
                  case "namespace":
                    return (
                      <Cell textValue={r.namespace}>
                        <span className="mono subtle truncate">{r.namespace}</span>
                      </Cell>
                    );
                  case "chart":
                    return (
                      <Cell textValue={r.chart ?? ""}>
                        <span className="mono truncate" translate="no">
                          {r.chart ? `${r.chart} ${r.chartVersion ?? ""}` : "—"}
                        </span>
                      </Cell>
                    );
                  case "app":
                    return <Cell>{r.appVersion ?? "—"}</Cell>;
                  case "revision":
                    return (
                      <Cell>
                        <span className="num">{r.revision}</span>
                      </Cell>
                    );
                  case "status":
                    return (
                      <Cell textValue={r.status}>
                        <Lamp spec={rowLamp({ status: r.status, healthy: r.status === "deployed" ? true : r.status === "failed" ? false : null })} />
                      </Cell>
                    );
                  default:
                    return (
                      <Cell>
                        <span className="subtle">{r.updated ? since(r.updated) : ""}</span>
                      </Cell>
                    );
                }
              }}
            </Row>
          )}
        </TableBody>
      </Table>
    </TableFrame>
  );
}

function YamlPanel({ context, kind, row }: { context: string; kind: KubeResourceKind; row: KubeObjectRow }) {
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
      notify({ tone: "danger", title: "The cluster wouldn't take that change", description: (e as { message: string }).message }, "failure");
    } finally {
      setBusy(false);
    }
  };
  const apply = async () => {
    setBusy(true);
    try {
      const out = await kubeApi.objectReplace(context, draft ?? "");
      notify({ tone: "ok", title: `Changed ${row.name}`, description: out }, "success");
      setDraft(null);
      setPreview(null);
      void queryClient.invalidateQueries({ queryKey: ["kube"] });
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't change ${row.name}`, description: (e as { message: string }).message }, "failure");
    } finally {
      setBusy(false);
    }
  };

  if (yaml.isPending) return <SkeletonRows rows={6} label="Loading YAML" />;
  if (yaml.error) return <Problem error={yaml.error} />;
  return (
    <div className="kube-yaml">
      <div className="toolbar">
        {secret && !reveal && (
          <Button size="sm" icon={Eye} onPress={() => setReveal(true)}>
            Show Values
          </Button>
        )}
        {draft === null ? (
          kind.canUpdate && (
            <Button size="sm" icon={Pencil} isDisabled={!editable} onPress={() => setDraft(yaml.data ?? "")}>
              Edit
            </Button>
          )
        ) : (
          <>
            <Button size="sm" variant="primary" isPending={busy} onPress={() => void (preview ? apply() : review())}>
              {preview ? "Apply" : "Review Changes"}
            </Button>
            <Button
              size="sm"
              variant="quiet"
              onPress={() => {
                setDraft(null);
                setPreview(null);
              }}
            >
              Cancel
            </Button>
          </>
        )}
        {secret && !reveal && <span className="subtle">Values are hidden. Show them to edit this Secret.</span>}
      </div>
      {preview ? (
        preview.length === 0 ? (
          <Banner tone="info" icon={FileText} title="Nothing changes">The cluster would store the same object.</Banner>
        ) : (
          <DiffView file={`${row.name}.yaml`} diff={preview} />
        )
      ) : draft !== null ? (
        <TextField className="field kube-yaml-edit" value={draft} onChange={setDraft} aria-label={`YAML of ${row.name}`}>
          <TextArea className="input mono" spellCheck={false} rows={24} />
        </TextField>
      ) : (
        <CodeView text={yaml.data ?? ""} lang="yaml" />
      )}
    </div>
  );
}

function ObjectDetail({ context, kind, row, onBack }: { context: string; kind: KubeResourceKind; row: KubeObjectRow; onBack: () => void }) {
  const { confirm } = useUi();
  const { notify } = useActivity();
  const queryClient = useQueryClient();
  const describe = useQuery({ queryKey: ["kube", "describe", context, kind.resource, row.namespace, row.name], queryFn: () => kubeApi.objectDescribe(context, kind.resource, row.namespace, row.name), retry: false });
  const events = useQuery({ queryKey: ["kube", "events", context, kind.kind, row.namespace, row.name], queryFn: () => kubeApi.objectEvents(context, row.namespace, kind.kind, row.name), retry: false });
  const remove = async () => {
    const ok = await confirm({
      title: `Delete ${kind.kind} ${row.name}?`,
      body: `Quayside runs kubectl delete on ${kind.kind} ${row.name}${row.namespace ? ` in ${row.namespace}` : ""}, on context ${context}. What owns it, like a Deployment for a pod, may create it again.`,
      confirmLabel: "Delete",
      tone: "danger",
    });
    if (!ok) return;
    try {
      const out = await kubeApi.objectDelete(context, kind.resource, row.namespace, row.name);
      notify({ tone: "ok", title: out || `Deleted ${row.name}` }, "success");
      void queryClient.invalidateQueries({ queryKey: ["kube", "objects"] });
      onBack();
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't delete ${row.name}`, description: (e as { message: string }).message }, "failure");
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
        {row.status && <Lamp spec={rowLamp(row)} />}
        <span className="toolbar-spacer" />
        {kind.canDelete && (
          <Button size="sm" variant="quiet" icon={Trash} onPress={() => void remove()}>
            Delete…
          </Button>
        )}
      </header>
      <Tabs className="tabs">
        <TabList aria-label="Object views" className="tab-list">
          <Tab id="yaml" className="tab">
            YAML
          </Tab>
          <Tab id="describe" className="tab">
            Describe
          </Tab>
          <Tab id="events" className="tab">
            Events{events.data?.length ? ` (${events.data.length})` : ""}
          </Tab>
        </TabList>
        <TabPanel id="yaml" className="tab-panel">
          <YamlPanel context={context} kind={kind} row={row} />
        </TabPanel>
        <TabPanel id="describe" className="tab-panel">
          {describe.isPending ? (
            <SkeletonRows rows={6} label="Loading" />
          ) : describe.error ? (
            <Problem error={describe.error} />
          ) : (
            <pre className="kube-describe mono" tabIndex={0} aria-label={`kubectl describe ${row.name}`}>
              {describe.data}
            </pre>
          )}
        </TabPanel>
        <TabPanel id="events" className="tab-panel">
          {events.isPending ? (
            <SkeletonRows rows={4} label="Loading" />
          ) : events.error ? (
            <Problem error={events.error} />
          ) : (events.data ?? []).length === 0 ? (
            <EmptyState title="No events">Kubernetes hasn't reported anything about it lately. Events are kept for an hour by default.</EmptyState>
          ) : (
            <ul className="kube-events" aria-label="Events, newest first">
              {events.data!.map((e) => (
                <li key={`${e.reason}/${e.message}/${e.lastSeen}`} className="kube-event">
                  {e.warning ? <TriangleExclamationPoint size={14} className="kube-event-icon" aria-label="Warning" /> : <FileText size={14} className="kube-event-icon" aria-label="Normal" />}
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
  const status = useKubeStatus();
  const queryClient = useQueryClient();
  const select = useKubeSelect();
  const s = status.data;
  if (!s) return <SkeletonRows rows={4} label="Checking Kubernetes" />;
  if (s.problem) {
    return (
      <section className="kube-setup kube-setup-page" aria-labelledby="kube-setup-title">
        <h2 id="kube-setup-title" className="kube-title">
          Set up Kubernetes
        </h2>
        <KubeSetup status={s} checking={status.isFetching} onRecheck={() => void queryClient.invalidateQueries({ queryKey: KUBE_STATUS_KEY })} />
      </section>
    );
  }
  const shown = s.contexts.slice(0, 6);
  return (
    <EmptyState
      title="Choose a cluster"
      art={<ShipWheel size={40} aria-hidden="true" />}
      actions={shown.map((c) => (
        <Button key={c.name} size="sm" icon={ShipWheel} onPress={() => void select(c.name, c.namespace ?? "default")}>
          <span translate="no">{c.name}</span>
        </Button>
      ))}
    >
      {s.contexts.length > shown.length ? "Pick one here, or any context with the Kubernetes button above." : "Pick the context to browse. The Kubernetes button above changes it later."}
    </EmptyState>
  );
}

export function KubeBrowserPage() {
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
          <PageHeading>Kubernetes</PageHeading>
        </div>
        <div className="header-actions">
          <KubeControls />
        </div>
      </header>
      {!context ? (
        <NoCluster />
      ) : kinds.error ? (
        <Problem error={kinds.error} />
      ) : (
        <div className="kube-browser-body">
          {kinds.data ? <KindList kinds={kinds.data} selected={selected} onSelect={(resource) => set({ kind: resource, name: null, ns: null })} /> : <SkeletonRows rows={8} label="Loading kinds" />}
          <div className="kube-browser-main">
            {selected === HELM ? (
              <HelmTable context={context} namespace={namespace} />
            ) : !kind ? (
              kinds.data && <EmptyState title="That kind isn't on this cluster">Choose another kind.</EmptyState>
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
