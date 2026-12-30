import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowLeft, ArrowUpCircle, Download, FolderGit2, History, PackagePlus, RotateCcw, Trash, TriangleExclamationPoint } from "lucide-react";
import { useMemo, useState } from "react";
import { Cell, Row, Tab, Table, TableBody, TableHeader, TabList, TabPanel, Tabs } from "react-aria-components";
import type { HelmRelease } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";
import { helmApi, useHelmRelease, useHelmStatus, type HelmReleaseDetail } from "../lib/helm";
import { T, useT, type Translate } from "../lib/i18n";
import { kubeApi, since } from "../lib/kube";
import { matches, SortableColumn, TableFrame } from "../lib/list";
import { useLatestMethods } from "../lib/latestMethods";
import { useActiveKind } from "../lib/engine";
import { formatLocale } from "../lib/locale";
import { useUi } from "../lib/ui";
import { CodeView } from "./FilePreview";
import { chartText, HelmInstallDialog, HelmReposDialog, HelmRollbackDialog, HelmUpgradeDialog, helmLamp } from "./HelmDialogs";
import { HelmActions } from "./KubeCluster";
import { NoResults } from "./NoResults";
import { Lamp } from "./status";
import { Banner, Button, EmptyState, IconButton, SearchFilter, Segmented, SkeletonRows } from "./ui";

/** Helm releases in the cluster browser (docs/kubernetes.md#helm): the list, and each release's history, values and manifest. */

type Col = ColumnSpec & { id: string; label: string; className: string };

const releaseColumns = (t: Translate): Col[] => [
  { id: "name", label: t("helmReleases.column.release", "Release"), className: "", min: 140, max: 320, grow: 1 },
  { id: "namespace", label: t("helmReleases.column.namespace", "Namespace"), className: "", min: 96, max: 200, hide: 3 },
  { id: "chart", label: t("helmReleases.column.chart", "Chart"), className: "", min: 140, max: 320, grow: 1, hide: 1 },
  { id: "app", label: t("helmReleases.column.app", "App version"), className: "", min: 96, max: 160, hide: 2 },
  { id: "revision", label: t("helmReleases.column.revision", "Revision"), className: "", min: 80, max: 100, hide: 4 },
  { id: "status", label: t("helmReleases.column.status", "Status"), className: "col-status", min: 110, max: 200, keep: true },
  { id: "updated", label: t("helmReleases.column.updated", "Updated"), className: "", min: 80, max: 120, hide: 5 },
];

const historyColumns = (t: Translate): Col[] => [
  { id: "revision", label: t("helmReleases.column.revision", "Revision"), className: "", min: 80, max: 130, keep: true },
  { id: "status", label: t("helmReleases.column.status", "Status"), className: "col-status", min: 110, max: 180, keep: true },
  { id: "chart", label: t("helmReleases.column.chart", "Chart"), className: "", min: 120, max: 240, grow: 1, hide: 1 },
  { id: "app", label: t("helmReleases.column.app", "App version"), className: "", min: 96, max: 140, hide: 4 },
  { id: "updated", label: t("helmReleases.column.updated", "Updated"), className: "", min: 80, max: 120, hide: 3 },
  { id: "description", label: t("helmReleases.column.description", "Description"), className: "", min: 140, max: 400, grow: 1, hide: 2 },
  { id: "actions", label: t("helmReleases.column.actions", "Actions"), className: "col-actions", fixed: true },
];

/** Where Helm is missing or too old: reading works without it, changing needs it. */
function GetHelm() {
  const t = useT();
  const helm = useHelmStatus().data;
  if (!helm || helm.path) return null;
  return (
    <Banner tone="info" icon={Download} title={t("helmReleases.getHelm.title", "Quayside changes releases with Helm")} actions={<HelmActions />}>
      {helm.problem ?? t("helmReleases.getHelm.missing", "Helm isn't on your {{path}}.", { path: "PATH" })}{" "}
      {t("helmReleases.getHelm.body", "Releases show here without it. Get Helm {{version}}, checked against a pinned checksum, to upgrade, roll back, install and uninstall them.", { version: helm.pinned })}
    </Banner>
  );
}

/** The releases in a context, in one namespace or all, with Install Chart… and the repositories. */
export function HelmReleases({ context, namespace, onOpen }: { context: string; namespace: string | null; onOpen: (r: Pick<HelmRelease, "name" | "namespace">) => void }) {
  const t = useT();
  const [query, setQuery] = useState("");
  const [dialog, setDialog] = useState<"install" | "repos" | null>(null);
  const helm = useHelmStatus().data;
  const list = useQuery({ queryKey: ["kube", "helm", context, namespace], queryFn: () => kubeApi.helmReleases(context, namespace), refetchInterval: 15_000, retry: false });
  const all = list.data ?? [];
  const releases = useMemo(() => (list.data ?? []).filter((r) => matches(query, r.name, r.namespace, r.chart ?? "", r.status)), [list.data, query]);
  // The same objects from render to render, so React Aria keeps the rows it has (docs/performance.md).
  const items = useMemo(() => releases.map((r) => ({ ...r, id: `${r.namespace}/${r.name}` })), [releases]);
  const specs = useMemo(() => releaseColumns(t), [t]);
  const layout = useColumnLayout("kube-helm", specs, releases);
  const columns = layout.columns;
  const canChange = !!helm?.path;
  const title = t("helmReleases.title", "Helm releases");
  return (
    <section className="kube-objects" aria-label={title}>
      <div className="toolbar" role="search">
        <SearchFilter label={t("helmReleases.filter.label", "Filter releases")} value={query} onChange={setQuery} placeholder={t("helmReleases.filter.placeholder", "Filter releases…")} />
        {list.data && <span className="subtle">{t("helmReleases.count", { one: "{{count}} release", other: "{{count}} releases" }, { count: releases.length })}</span>}
        <span className="toolbar-spacer" />
        <Button size="sm" variant="quiet" icon={FolderGit2} isDisabled={!canChange} onPress={() => setDialog("repos")}>
          {t("helmReleases.repositories", "Repositories…")}
        </Button>
        <Button size="sm" icon={PackagePlus} isDisabled={!canChange} onPress={() => setDialog("install")}>
          {t("helmReleases.installChart", "Install Chart…")}
        </Button>
      </div>
      <GetHelm />
      {list.isPending ? (
        <SkeletonRows rows={3} label={t("helmReleases.loading", "Loading Helm releases")} />
      ) : list.error ? (
        <Banner tone="danger" icon={TriangleExclamationPoint} title={(list.error as { message?: string }).message ?? String(list.error)} />
      ) : all.length === 0 ? (
        <EmptyState
          title={t("helmReleases.empty.title", "No Helm releases")}
          actions={
            canChange && (
              <Button size="sm" icon={PackagePlus} onPress={() => setDialog("install")}>
                {t("helmReleases.installChart", "Install Chart…")}
              </Button>
            )
          }
        >
          {namespace
            ? t("helmReleases.empty.bodyIn", "Charts installed with Helm 3 or 4 show here, read from the Secrets Helm keeps for each release in {{namespace}}.", { namespace })
            : t("helmReleases.empty.body", "Charts installed with Helm 3 or 4 show here, read from the Secrets Helm keeps for each release.")}
        </EmptyState>
      ) : releases.length === 0 ? (
        <NoResults
          what="releases"
          fact={
            query.trim() ? (
              <T id="helmReleases.noResults.query" message="No releases match “{{query}}”." values={{ query: <span className="no-results-query">{query.trim()}</span> }} />
            ) : (
              t("helmReleases.noResults.filters", "No releases match these filters.")
            )
          }
          query={query}
          onClear={() => setQuery("")}
        />
      ) : (
        <TableFrame ref={layout.ref} {...layout.containerProps} rows={items.length}>
          <Table aria-label={title} className="table" onRowAction={(key) => onOpen(releases.find((r) => `${r.namespace}/${r.name}` === key)!)}>
            <TableHeader columns={columns} dependencies={[layout.columnProps]}>
              {(col) => (
                <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className} allowsSorting={false} isRowHeader={col.id === "name"}>
                  {col.label}
                </SortableColumn>
              )}
            </TableHeader>
            <TableBody items={items} dependencies={[columns, list.dataUpdatedAt, t]}>
              {(r) => (
                // Ages (`since`) come up to date with each read of the list.
                <Row id={r.id} columns={columns} className="react-aria-Row" dependencies={[list.dataUpdatedAt, t]}>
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
                              {chartText(r)}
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
                            <Lamp spec={helmLamp(r.status)} />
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
      )}
      {dialog === "install" && <HelmInstallDialog context={context} namespace={namespace} onClose={() => setDialog(null)} />}
      {dialog === "repos" && <HelmReposDialog onClose={() => setDialog(null)} />}
    </section>
  );
}

function HistoryTable({ release, onRollBack, canChange }: { release: HelmReleaseDetail; onRollBack: (revision: number) => void; canChange: boolean }) {
  const t = useT();
  const specs = useMemo(() => historyColumns(t), [t]);
  const layout = useColumnLayout("kube-helm-history", specs, release.history);
  const columns = layout.columns;
  // The same objects from render to render, so React Aria keeps the rows it has, and the rows it
  // keeps call the latest `onRollBack` (docs/performance.md).
  const items = useMemo(() => release.history.map((h) => ({ ...h, id: String(h.revision) })), [release.history]);
  const rowActions = useLatestMethods({ onRollBack });
  return (
    <TableFrame ref={layout.ref} {...layout.containerProps} rows={items.length}>
      <Table aria-label={t("helmReleases.history.label", "History of {{name}}, newest first", { name: release.name })} className="table">
        <TableHeader columns={columns} dependencies={[layout.columnProps]}>
          {(col) => (
            <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className} allowsSorting={false} isRowHeader={col.id === "revision"}>
              {col.label}
            </SortableColumn>
          )}
        </TableHeader>
        <TableBody items={items} dependencies={[columns, canChange, release.revision, t]}>
          {(h) => (
            <Row id={h.id} columns={columns} className="react-aria-Row" dependencies={[canChange, release.revision, t]}>
              {(col) => {
                switch (col.id) {
                  case "revision":
                    return (
                      <Cell textValue={t("helmReleases.history.revision", "Revision {{revision}}", { revision: String(h.revision) })}>
                        <T
                          id="helmReleases.history.revisionCell"
                          message="{{#hidden}}Revision {{/hidden}}{{revision}}"
                          values={{ hidden: (text) => <span className="visually-hidden">{text}</span>, revision: <span className="num cell-title">{h.revision}</span> }}
                        />
                        {h.revision === release.revision && <span className="tag helm-current">{t("helmReleases.history.current", "Current")}</span>}
                      </Cell>
                    );
                  case "status":
                    return (
                      <Cell textValue={h.status}>
                        <Lamp spec={helmLamp(h.status)} />
                      </Cell>
                    );
                  case "chart":
                    return (
                      <Cell textValue={chartText(h)}>
                        <span className="mono truncate" translate="no">
                          {chartText(h)}
                        </span>
                      </Cell>
                    );
                  case "app":
                    return <Cell>{h.appVersion ?? "—"}</Cell>;
                  case "updated":
                    return (
                      <Cell textValue={h.updated ?? ""}>
                        <span className="subtle" title={h.updated ? new Date(h.updated).toLocaleString(formatLocale()) : undefined}>
                          {h.updated ? since(h.updated) : ""}
                        </span>
                      </Cell>
                    );
                  case "description":
                    return (
                      <Cell textValue={h.description ?? ""}>
                        <span className="subtle truncate" title={h.description ?? undefined}>
                          {h.description}
                        </span>
                      </Cell>
                    );
                  default:
                    return (
                      <Cell textValue="">
                        {h.revision !== release.revision && (
                          <IconButton
                            size="sm"
                            icon={RotateCcw}
                            label={t("helmReleases.history.rollBackTo", "Roll back to revision {{revision}}", { revision: String(h.revision) })}
                            tooltip={t("helmReleases.rollBack", "Roll Back…")}
                            isDisabled={!canChange}
                            onPress={() => rowActions.onRollBack(h.revision)}
                          />
                        )}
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

function ValuesPanel({ release }: { release: HelmReleaseDetail }) {
  const t = useT();
  const [shown, setShown] = useState<"yours" | "computed">("yours");
  const empty = !release.values.trim() || release.values.trim() === "{}";
  return (
    <div className="helm-values">
      <div className="toolbar">
        <Segmented
          label={t("helmReleases.values.label", "Values")}
          value={shown}
          options={[
            { id: "yours", label: t("helmReleases.values.yours", "Yours") },
            { id: "computed", label: t("helmReleases.values.computed", "Computed") },
          ]}
          onChange={setShown}
        />
        <span className="subtle">
          {shown === "yours"
            ? t("helmReleases.values.yoursHint", "What the release was given, over the chart's defaults.")
            : t("helmReleases.values.computedHint", "Every value the chart rendered with: yours over its defaults.")}
        </span>
      </div>
      {shown === "yours" && empty ? (
        <p className="muted">{t("helmReleases.values.empty", "It uses the chart's defaults, with nothing of its own.")}</p>
      ) : (
        <CodeView text={shown === "yours" ? release.values : release.computed} lang="yaml" />
      )}
    </div>
  );
}

function ManifestPanel({ release }: { release: HelmReleaseDetail }) {
  const t = useT();
  const kinds = new Map<string, number>();
  for (const o of release.objects) kinds.set(o.kind, (kinds.get(o.kind) ?? 0) + 1);
  return (
    <div className="helm-values">
      <p className="subtle">
        {t(
          "helmReleases.manifest.summary",
          { one: "{{count}} object: {{kinds}}. Secrets show their size, not their values.", other: "{{count}} objects: {{kinds}}. Secrets show their size, not their values." },
          { count: release.objects.length, kinds: [...kinds].map(([kind, n]) => `${n} ${kind}`).join(", ") },
        )}
      </p>
      <CodeView text={release.manifest} lang="yaml" />
    </div>
  );
}

/** One release: what it runs, and Upgrade…, Roll Back… and Uninstall…. */
export function HelmReleaseView({ context, namespace, name, onBack }: { context: string; namespace: string; name: string; onBack: () => void }) {
  const t = useT();
  const release = useHelmRelease(context, namespace, name);
  const helm = useHelmStatus().data;
  const { confirm } = useUi();
  const { runTask } = useActivity();
  const engine = useActiveKind();
  const client = useQueryClient();
  const [dialog, setDialog] = useState<{ kind: "upgrade" } | { kind: "rollback"; revision: number | null } | null>(null);
  const canChange = !!helm?.path;
  const r = release.data;
  const refresh = () => void client.invalidateQueries({ queryKey: ["kube"] });

  const uninstall = async () => {
    if (!r) return;
    const ok = await confirm({
      title: t("helmReleases.uninstall.title", "Uninstall {{name}}?", { name: r.name }),
      body: (
        <>
          <p>
            {t(
              "helmReleases.uninstall.body",
              {
                one: "Helm deletes the {{count}} object the release made in {{namespace}} on context {{context}}, and its history. It can't be brought back with Roll Back.",
                other: "Helm deletes the {{count}} objects the release made in {{namespace}} on context {{context}}, and its history. It can't be brought back with Roll Back.",
              },
              { count: r.objects.length, namespace: r.namespace, context },
            )}
          </p>
          <p>{t("helmReleases.uninstall.volumes", "Persistent volume claims a StatefulSet made stay, with their data.")}</p>
        </>
      ),
      confirmLabel: t("helmReleases.uninstall.confirm", "Uninstall"),
      tone: "danger",
    });
    if (!ok) return;
    runTask(engine ?? "wslc", t("helmReleases.uninstall.task", "Uninstall {{name}}", { name: r.name }), (id, out) => helmApi.uninstall(context, r.namespace, r.name, id, out), {
      title: t("helmReleases.uninstall.done", "Uninstalled {{name}}", { name: r.name }),
      invalidate: [],
      after: refresh,
    });
    onBack();
  };

  return (
    <section className="kube-object" aria-label={t("helmReleases.release.label", "Helm release {{name}}", { name })}>
      <header className="kube-object-head">
        <Button size="sm" variant="quiet" icon={ArrowLeft} onPress={onBack}>
          {t("helmReleases.release.back", "Releases")}
        </Button>
        <h2 className="kube-object-name mono" translate="no">
          {name}
        </h2>
        <span className="subtle mono">{namespace}</span>
        {r && <Lamp spec={helmLamp(r.status)} />}
        {r && (
          <span className="subtle mono" translate="no">
            {chartText(r)}
          </span>
        )}
        <span className="toolbar-spacer" />
        {r && (
          <span className="helm-actions">
            <Button size="sm" icon={ArrowUpCircle} isDisabled={!canChange} onPress={() => setDialog({ kind: "upgrade" })}>
              {t("helmReleases.upgrade", "Upgrade…")}
            </Button>
            <Button size="sm" icon={History} isDisabled={!canChange || r.history.length < 2} onPress={() => setDialog({ kind: "rollback", revision: null })}>
              {t("helmReleases.rollBack", "Roll Back…")}
            </Button>
            <Button size="sm" variant="quiet" icon={Trash} isDisabled={!canChange} onPress={() => void uninstall()}>
              {t("helmReleases.uninstall.open", "Uninstall…")}
            </Button>
          </span>
        )}
      </header>
      <GetHelm />
      {release.isPending ? (
        <SkeletonRows rows={6} label={t("helmReleases.release.loading", "Loading the release")} />
      ) : release.error || !r ? (
        <Banner tone="danger" icon={TriangleExclamationPoint} title={(release.error as { message?: string } | null)?.message ?? t("helmReleases.release.failed", "Couldn't read the release")} />
      ) : (
        <Tabs className="tabs">
          <TabList aria-label={t("helmReleases.tabs.label", "Release views")} className="tab-list">
            <Tab id="history" className="tab">
              {t("helmReleases.tabs.history", "History ({{count}})", { count: r.history.length })}
            </Tab>
            <Tab id="values" className="tab">
              {t("helmReleases.tabs.values", "Values")}
            </Tab>
            <Tab id="manifest" className="tab">
              {t("helmReleases.tabs.manifest", "Manifest")}
            </Tab>
            {r.notes && (
              <Tab id="notes" className="tab">
                {t("helmReleases.tabs.notes", "Notes")}
              </Tab>
            )}
          </TabList>
          <TabPanel id="history" className="tab-panel">
            <HistoryTable release={r} canChange={canChange} onRollBack={(revision) => setDialog({ kind: "rollback", revision })} />
          </TabPanel>
          <TabPanel id="values" className="tab-panel">
            <ValuesPanel release={r} />
          </TabPanel>
          <TabPanel id="manifest" className="tab-panel">
            <ManifestPanel release={r} />
          </TabPanel>
          {r.notes && (
            <TabPanel id="notes" className="tab-panel">
              <pre
                className="kube-describe mono"
                tabIndex={0}
                aria-label={r.chart != null ? t("helmReleases.notes.labelChart", "Notes from {{chart}}", { chart: r.chart }) : t("helmReleases.notes.label", "Notes from the chart")}
              >
                {r.notes}
              </pre>
            </TabPanel>
          )}
        </Tabs>
      )}
      {r && dialog?.kind === "upgrade" && <HelmUpgradeDialog context={context} release={r} onClose={() => setDialog(null)} />}
      {r && dialog?.kind === "rollback" && <HelmRollbackDialog context={context} release={r} revision={dialog.revision} onClose={() => setDialog(null)} />}
    </section>
  );
}
