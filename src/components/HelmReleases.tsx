import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowLeft, ArrowUpCircle, Download, FolderGit2, History, PackagePlus, RotateCcw, Trash, TriangleExclamationPoint } from "lucide-react";
import { useState } from "react";
import { Cell, Row, Tab, Table, TableBody, TableHeader, TabList, TabPanel, Tabs } from "react-aria-components";
import type { HelmRelease } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";
import { pluralize } from "../lib/format";
import { helmApi, useHelmRelease, useHelmStatus, type HelmReleaseDetail } from "../lib/helm";
import { kubeApi, since } from "../lib/kube";
import { matches, SortableColumn, TableFrame } from "../lib/list";
import { useActiveKind } from "../lib/engine";
import { useUi } from "../lib/ui";
import { CodeView } from "./FilePreview";
import { chartText, HelmInstallDialog, HelmReposDialog, HelmRollbackDialog, HelmUpgradeDialog, helmLamp } from "./HelmDialogs";
import { HelmActions } from "./KubeCluster";
import { NoResults } from "./NoResults";
import { Lamp } from "./status";
import { Banner, Button, EmptyState, IconButton, SearchFilter, Segmented, SkeletonRows } from "./ui";

/** Helm releases in the cluster browser (docs/kubernetes.md#helm): the list, and each release's history, values and manifest. */

type Col = ColumnSpec & { id: string; label: string; className: string };

const COLUMNS: Col[] = [
  { id: "name", label: "Release", className: "", min: 140, max: 320, grow: 1 },
  { id: "namespace", label: "Namespace", className: "", min: 96, max: 200, hide: 3 },
  { id: "chart", label: "Chart", className: "", min: 140, max: 320, grow: 1, hide: 1 },
  { id: "app", label: "App version", className: "", min: 96, max: 160, hide: 2 },
  { id: "revision", label: "Revision", className: "", min: 80, max: 100, hide: 4 },
  { id: "status", label: "Status", className: "col-status", min: 110, max: 200, keep: true },
  { id: "updated", label: "Updated", className: "", min: 80, max: 120, hide: 5 },
];

const HISTORY_COLUMNS: Col[] = [
  { id: "revision", label: "Revision", className: "", min: 80, max: 130, keep: true },
  { id: "status", label: "Status", className: "col-status", min: 110, max: 180, keep: true },
  { id: "chart", label: "Chart", className: "", min: 120, max: 240, grow: 1, hide: 1 },
  { id: "app", label: "App version", className: "", min: 96, max: 140, hide: 4 },
  { id: "updated", label: "Updated", className: "", min: 80, max: 120, hide: 3 },
  { id: "description", label: "Description", className: "", min: 140, max: 400, grow: 1, hide: 2 },
  { id: "actions", label: "Actions", className: "col-actions", fixed: true },
];

/** Where Helm is missing or too old: reading works without it, changing needs it. */
function GetHelm() {
  const helm = useHelmStatus().data;
  if (!helm || helm.path) return null;
  return (
    <Banner tone="info" icon={Download} title="Quayside changes releases with Helm" actions={<HelmActions />}>
      {helm.problem ?? "Helm isn't on your PATH."} Releases show here without it. Get Helm {helm.pinned}, checked against a pinned checksum, to upgrade, roll back, install and uninstall them.
    </Banner>
  );
}

/** The releases in a context, in one namespace or all, with Install Chart… and the repositories. */
export function HelmReleases({ context, namespace, onOpen }: { context: string; namespace: string | null; onOpen: (r: Pick<HelmRelease, "name" | "namespace">) => void }) {
  const [query, setQuery] = useState("");
  const [dialog, setDialog] = useState<"install" | "repos" | null>(null);
  const helm = useHelmStatus().data;
  const list = useQuery({ queryKey: ["kube", "helm", context, namespace], queryFn: () => kubeApi.helmReleases(context, namespace), refetchInterval: 15_000, retry: false });
  const all = list.data ?? [];
  const releases = all.filter((r) => matches(query, r.name, r.namespace, r.chart ?? "", r.status));
  const layout = useColumnLayout("kube-helm", COLUMNS, releases);
  const columns = layout.columns;
  const canChange = !!helm?.path;
  return (
    <section className="kube-objects" aria-label="Helm releases">
      <div className="toolbar" role="search">
        <SearchFilter label="Filter releases" value={query} onChange={setQuery} placeholder="Filter releases…" />
        {list.data && <span className="subtle">{pluralize(releases.length, "release")}</span>}
        <span className="toolbar-spacer" />
        <Button size="sm" variant="quiet" icon={FolderGit2} isDisabled={!canChange} onPress={() => setDialog("repos")}>
          Repositories…
        </Button>
        <Button size="sm" icon={PackagePlus} isDisabled={!canChange} onPress={() => setDialog("install")}>
          Install Chart…
        </Button>
      </div>
      <GetHelm />
      {list.isPending ? (
        <SkeletonRows rows={3} label="Loading Helm releases" />
      ) : list.error ? (
        <Banner tone="danger" icon={TriangleExclamationPoint} title={(list.error as { message?: string }).message ?? String(list.error)} />
      ) : all.length === 0 ? (
        <EmptyState
          title="No Helm releases"
          actions={
            canChange && (
              <Button size="sm" icon={PackagePlus} onPress={() => setDialog("install")}>
                Install Chart…
              </Button>
            )
          }
        >
          Charts installed with Helm 3 or 4 show here, read from the Secrets Helm keeps for each release{namespace ? ` in ${namespace}` : ""}.
        </EmptyState>
      ) : releases.length === 0 ? (
        <NoResults what="releases" query={query} onClear={() => setQuery("")} />
      ) : (
        <TableFrame ref={layout.ref} {...layout.containerProps}>
          <Table aria-label="Helm releases" className="table" onRowAction={(key) => onOpen(releases.find((r) => `${r.namespace}/${r.name}` === key)!)}>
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
  const layout = useColumnLayout("kube-helm-history", HISTORY_COLUMNS, release.history);
  const columns = layout.columns;
  return (
    <TableFrame ref={layout.ref} {...layout.containerProps}>
      <Table aria-label={`History of ${release.name}, newest first`} className="table">
        <TableHeader columns={columns} dependencies={[layout.columnProps]}>
          {(col) => (
            <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className} allowsSorting={false} isRowHeader={col.id === "revision"}>
              {col.label}
            </SortableColumn>
          )}
        </TableHeader>
        <TableBody items={release.history.map((h) => ({ ...h, id: String(h.revision) }))} dependencies={[columns, canChange]}>
          {(h) => (
            <Row id={h.id} columns={columns} className="react-aria-Row">
              {(col) => {
                switch (col.id) {
                  case "revision":
                    return (
                      <Cell textValue={`Revision ${h.revision}`}>
                        <span className="visually-hidden">Revision </span>
                        <span className="num cell-title">{h.revision}</span>
                        {h.revision === release.revision && <span className="tag helm-current">Current</span>}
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
                        <span className="subtle" title={h.updated ? new Date(h.updated).toLocaleString() : undefined}>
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
                          <IconButton size="sm" icon={RotateCcw} label={`Roll back to revision ${h.revision}`} tooltip="Roll Back…" isDisabled={!canChange} onPress={() => onRollBack(h.revision)} />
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
  const [shown, setShown] = useState<"yours" | "computed">("yours");
  const empty = !release.values.trim() || release.values.trim() === "{}";
  return (
    <div className="helm-values">
      <div className="toolbar">
        <Segmented
          label="Values"
          value={shown}
          options={[
            { id: "yours", label: "Yours" },
            { id: "computed", label: "Computed" },
          ]}
          onChange={setShown}
        />
        <span className="subtle">{shown === "yours" ? "What the release was given, over the chart's defaults." : "Every value the chart rendered with: yours over its defaults."}</span>
      </div>
      {shown === "yours" && empty ? <p className="muted">It uses the chart's defaults, with nothing of its own.</p> : <CodeView text={shown === "yours" ? release.values : release.computed} lang="yaml" />}
    </div>
  );
}

function ManifestPanel({ release }: { release: HelmReleaseDetail }) {
  const kinds = new Map<string, number>();
  for (const o of release.objects) kinds.set(o.kind, (kinds.get(o.kind) ?? 0) + 1);
  return (
    <div className="helm-values">
      <p className="subtle">
        {pluralize(release.objects.length, "object")}: {[...kinds].map(([kind, n]) => `${n} ${kind}`).join(", ")}. Secrets show their size, not their values.
      </p>
      <CodeView text={release.manifest} lang="yaml" />
    </div>
  );
}

/** One release: what it runs, and Upgrade…, Roll Back… and Uninstall…. */
export function HelmReleaseView({ context, namespace, name, onBack }: { context: string; namespace: string; name: string; onBack: () => void }) {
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
      title: `Uninstall ${r.name}?`,
      body: (
        <>
          <p>
            Helm deletes the {pluralize(r.objects.length, "object")} the release made in {r.namespace} on context {context}, and its history. It can't be brought back with Roll Back.
          </p>
          <p>Persistent volume claims a StatefulSet made stay, with their data.</p>
        </>
      ),
      confirmLabel: "Uninstall",
      tone: "danger",
    });
    if (!ok) return;
    runTask(engine ?? "wslc", `Uninstall ${r.name}`, (id, out) => helmApi.uninstall(context, r.namespace, r.name, id, out), { title: `Uninstalled ${r.name}`, invalidate: [], after: refresh });
    onBack();
  };

  return (
    <section className="kube-object" aria-label={`Helm release ${name}`}>
      <header className="kube-object-head">
        <Button size="sm" variant="quiet" icon={ArrowLeft} onPress={onBack}>
          Releases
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
              Upgrade…
            </Button>
            <Button size="sm" icon={History} isDisabled={!canChange || r.history.length < 2} onPress={() => setDialog({ kind: "rollback", revision: null })}>
              Roll Back…
            </Button>
            <Button size="sm" variant="quiet" icon={Trash} isDisabled={!canChange} onPress={() => void uninstall()}>
              Uninstall…
            </Button>
          </span>
        )}
      </header>
      <GetHelm />
      {release.isPending ? (
        <SkeletonRows rows={6} label="Loading the release" />
      ) : release.error || !r ? (
        <Banner tone="danger" icon={TriangleExclamationPoint} title={(release.error as { message?: string } | null)?.message ?? "Couldn't read the release"} />
      ) : (
        <Tabs className="tabs">
          <TabList aria-label="Release views" className="tab-list">
            <Tab id="history" className="tab">
              History ({r.history.length})
            </Tab>
            <Tab id="values" className="tab">
              Values
            </Tab>
            <Tab id="manifest" className="tab">
              Manifest
            </Tab>
            {r.notes && (
              <Tab id="notes" className="tab">
                Notes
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
              <pre className="kube-describe mono" tabIndex={0} aria-label={`Notes from ${r.chart ?? "the chart"}`}>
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
