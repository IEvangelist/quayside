import { useQuery, useQueryClient } from "@tanstack/react-query";
import { open, save } from "@tauri-apps/plugin-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { ChevronDown, CircleCheck, CircleSlash, CircleX, Copy, Download, Ellipsis, FileSearch, Hammer, Info, LoaderCircle, RotateCw, Trash, Upload } from "lucide-react";
import { useMemo, useState } from "react";
import {
  Button as AriaButton,
  Cell,
  Dialog,
  Heading,
  Link,
  ListBox,
  ListBoxItem,
  Modal,
  ModalOverlay,
  Popover,
  Row,
  Select,
  SelectValue,
  Table,
  TableBody,
  TableHeader,
  type Key,
} from "react-aria-components";
import { api } from "../lib/api";
import { useActivity } from "../lib/activity";
import { buildDuration, buildkitApi, unsupportedReason, useBuildkitHistory, type HistoryDetail, type HistoryRecord } from "../lib/buildkit";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";
import { useActiveKind, useEngine } from "../lib/engine";
import { formatRelative, pluralize } from "../lib/format";
import { SortableColumn, TableFrame } from "../lib/list";
import { useUi } from "../lib/ui";
import { Lamp, type LampSpec } from "./status";
import { ActionMenu, Banner, Button, IconButton, SkeletonRows } from "./ui";

const LAMPS: Record<string, LampSpec> = {
  completed: { tone: "ok", label: "Completed", icon: CircleCheck },
  running: { tone: "info", label: "Running", icon: LoaderCircle, spin: true },
  error: { tone: "danger", label: "Failed", icon: CircleX },
  failed: { tone: "danger", label: "Failed", icon: CircleX },
  canceled: { tone: "idle", label: "Cancelled", icon: CircleSlash },
};

const lampOf = (status: string) => LAMPS[status] ?? { tone: "idle", label: status, icon: CircleSlash };

/** What an attachment is, in a word or two. */
export function attachmentWords(kind: string) {
  if (kind.includes("image.index")) return "Image index";
  if (kind.includes("image.manifest")) return "Image manifest";
  if (kind.includes("provenance")) return "Provenance";
  if (kind.includes("spdx") || kind.includes("cyclonedx")) return "SBOM";
  return kind;
}

const when = (ms: number | null) => (ms ? new Date(ms).toLocaleString() : "Not recorded");
const since = (ms: number | null) => (ms ? formatRelative(ms / 1000) : "Not recorded");
const took = (r: Pick<HistoryRecord, "createdMs" | "completedMs">) => (r.createdMs && r.completedMs ? buildDuration(Math.max(0, r.completedMs - r.createdMs)) : "—");

const COLUMNS: (ColumnSpec & { label: string; className: string })[] = [
  { id: "name", label: "Build", className: "", min: 160, max: 360, grow: 1 },
  { id: "status", label: "Status", className: "col-status", min: 96, max: 160, keep: true },
  { id: "steps", label: "Steps", className: "col-steps", min: 110, max: 200, hide: 2 },
  { id: "duration", label: "Duration", className: "col-duration", min: 72, hide: 1, keep: true },
  { id: "started", label: "Started", className: "col-created", min: 120, hide: 3 },
  { id: "actions", label: "Actions", className: "col-actions", fixed: true },
];

function DetailDialog({ id, builder, onClose }: { id: string | null; builder: string | null; onClose: () => void }) {
  const engine = useActiveKind();
  const detail = useQuery({ queryKey: [engine, "buildkit-history", builder, "inspect", id], queryFn: () => buildkitApi.historyInspect(engine, builder, id!), enabled: !!id, staleTime: 60_000, retry: false });
  const d = detail.data;
  return (
    <ModalOverlay className="modal-overlay" isOpen={!!id} onOpenChange={(o) => !o && onClose()} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog bk-detail">
          <Heading slot="title" className="dialog-title">
            {d?.name ?? "Build record"}
          </Heading>
          {detail.isPending ? (
            <SkeletonRows rows={5} label="Reading the build record" />
          ) : detail.error ? (
            <Banner tone="danger" icon={CircleX} title="Couldn't read the build record">
              {detail.error.message}
            </Banner>
          ) : d ? (
            <DetailBody d={d} />
          ) : null}
          <div className="dialog-actions">
            <Button variant="primary" onPress={onClose}>
              Close
            </Button>
          </div>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

function Pairs({ label, rows }: { label: string; rows: { key: string; value: string }[] }) {
  if (rows.length === 0) return null;
  return (
    <section className="bk-pairs" aria-label={label}>
      <h3 className="bk-subtitle">{label}</h3>
      <dl className="bk-dl">
        {rows.map((r) => (
          <div key={r.key} className="bk-dl-row">
            <dt className="mono" translate="no">
              {r.key}
            </dt>
            <dd className="mono truncate" title={r.value} translate="no">
              {r.value}
            </dd>
          </div>
        ))}
      </dl>
    </section>
  );
}

export function DetailBody({ d }: { d: HistoryDetail }) {
  const lamp = lampOf(d.status);
  return (
    <div className="bk-detail-body">
      <p className="bk-status">
        <Lamp spec={lamp} />
        <span className="subtle">
          {pluralize(d.totalSteps, "step")}, {d.cachedSteps} cached · {d.durationMs != null ? buildDuration(d.durationMs) : "—"} · {when(d.startedMs)}
        </span>
      </p>
      <Pairs
        label="Build"
        rows={[
          { key: "Context", value: d.context ?? "—" },
          { key: "Dockerfile", value: d.dockerfile ?? "—" },
          ...(d.target ? [{ key: "Target stage", value: d.target }] : []),
          ...(d.platforms.length ? [{ key: "Platforms", value: d.platforms.join(", ") }] : []),
          ...(d.vcsRepository ? [{ key: "Repository", value: `${d.vcsRepository}${d.vcsRevision ? ` @ ${d.vcsRevision.slice(0, 12)}` : ""}` }] : []),
          { key: "Record", value: d.id },
        ]}
      />
      {d.error && (
        <section className="bk-error" aria-label="What failed">
          <Banner tone="danger" icon={CircleX} title={d.error.step ? `${d.error.step} failed` : "The build failed"} quiet>
            {d.error.message}
          </Banner>
          {d.error.logs.length > 0 && <pre className="detail-block">{d.error.logs.join("\n")}</pre>}
          {d.error.source && (
            <pre className="detail-block" translate="no">
              {d.error.source}
            </pre>
          )}
        </section>
      )}
      <Pairs label="Build arguments" rows={d.buildArgs} />
      <Pairs label="Named contexts" rows={d.namedContexts} />
      <Pairs label="Labels" rows={d.labels} />
      {d.materials.length > 0 && (
        <section aria-label="What it started from">
          <h3 className="bk-subtitle">Started from</h3>
          <ul className="bk-list">
            {d.materials.map((m) => (
              <li key={m.uri} className="mono truncate" title={[m.uri, ...m.digests].join("\n")} translate="no">
                {m.uri}
              </li>
            ))}
          </ul>
        </section>
      )}
      {d.attachments.length > 0 && (
        <section aria-label="What it made">
          <h3 className="bk-subtitle">Made</h3>
          <ul className="bk-list">
            {d.attachments.map((a) => (
              <li key={`${a.digest}${a.platform ?? ""}`}>
                {attachmentWords(a.kind)}
                {a.platform && <span className="subtle"> · {a.platform}</span>}
                <span className="mono subtle" translate="no">
                  {" "}
                  {a.digest.slice(0, 19)}
                </span>
              </li>
            ))}
          </ul>
        </section>
      )}
    </div>
  );
}

/**
 * The builds BuildKit recorded on a builder: from Quayside, a terminal or an editor alike. Each
 * opens in detail, exports to a .dockerbuild file, and leaves the history on request; Docker
 * Desktop imports .dockerbuild files.
 */
export function BuildkitHistory() {
  const engine = useActiveKind();
  const { activeInfo } = useEngine();
  const { notify } = useActivity();
  const { confirm } = useUi();
  const queryClient = useQueryClient();
  const unsupported = unsupportedReason(activeInfo, "builds.history");
  const builders = useQuery({ queryKey: [engine, "builders"], queryFn: () => api.buildxBuilders(engine), enabled: !unsupported, staleTime: 30_000, retry: false });
  const [builder, setBuilder] = useState<string | null>(null);
  const history = useBuildkitHistory(engine, builder, !unsupported);
  const builds = useQuery({ queryKey: ["builds", engine], queryFn: () => api.builds(engine), enabled: !unsupported, staleTime: 30_000 });
  const [inspecting, setInspecting] = useState<string | null>(null);
  const records = history.data?.records ?? [];
  const ability = history.data?.ability;
  const layout = useColumnLayout("buildkit-history", COLUMNS, records);
  const columns = layout.columns;
  const current = builders.data?.find((b) => b.current);
  const shownBuilder = builder ?? current?.name ?? null;
  // Quayside's own builds, by BuildKit's record id, to link back to them.
  const ours = useMemo(() => new Map((builds.data ?? []).filter((b) => b.buildkitRef).map((b) => [b.buildkitRef!.split("/").pop()!, b.id])), [builds.data]);

  const exportTo = async (ids: string[], name: string) => {
    const path = await save({ title: "Export builds", defaultPath: `${name}.dockerbuild`, filters: [{ name: "Docker build records", extensions: ["dockerbuild"] }] });
    if (!path) return;
    try {
      await buildkitApi.historyExport(engine, builder, ids, path);
      notify({ tone: "ok", title: ids.length === 1 ? "Exported the build" : "Exported the builds", description: path, action: { label: "Show in Folder", run: () => void revealItemInDir(path) } }, "success");
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't export", description: (e as { message: string }).message }, "failure");
    }
  };
  const importFile = async () => {
    const path = await open({ title: "Import builds into Docker Desktop", multiple: false, filters: [{ name: "Docker build records", extensions: ["dockerbuild"] }] });
    if (typeof path !== "string") return;
    try {
      await buildkitApi.historyImport(engine, path);
      notify({ tone: "ok", title: "Imported into Docker Desktop", description: "It's in Docker Desktop's Builds view, under Imported." }, "success");
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't import", description: (e as { message: string }).message }, "failure");
    }
  };
  const remove = async (r: HistoryRecord) => {
    const ok = await confirm({
      title: `Remove ${r.name ?? r.id} from BuildKit's history?`,
      body: "BuildKit forgets this build's record, log and attestations. The image it made stays, and so does Quayside's own build history.",
      confirmLabel: "Remove",
    });
    if (!ok) return;
    try {
      await buildkitApi.historyRemove(engine, builder, r.id);
      notify({ tone: "ok", title: "Removed the build record" }, "info");
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't remove the build record", description: (e as { message: string }).message }, "failure");
    } finally {
      void queryClient.invalidateQueries({ queryKey: [engine, "buildkit-history"] });
    }
  };

  const builderItems = [{ id: "", label: current ? `${current.name} (in use)` : "The one in use" }, ...(builders.data ?? []).filter((b) => !b.current).map((b) => ({ id: b.name, label: b.name }))];
  return (
    <section className="builders bk-history" aria-labelledby="bk-history-title">
      <div className="bk-head">
        <h2 id="bk-history-title">BuildKit history</h2>
        {!unsupported && (
          <span className="toolbar-actions">
            <Select className="bk-builder" aria-label="Builder" selectedKey={builder ?? ""} onSelectionChange={(k: Key | null) => setBuilder(k ? String(k) : null)}>
              <AriaButton className="input select-trigger">
                <SelectValue>{({ selectedText }) => <span className="truncate">On {selectedText}</span>}</SelectValue>
                <ChevronDown size={14} aria-hidden="true" className="subtle" />
              </AriaButton>
              <Popover className="popover" placement="bottom end">
                <ListBox className="menu" items={builderItems}>
                  {(item) => (
                    <ListBoxItem id={item.id} className="menu-item" textValue={item.label}>
                      <span className="menu-item-label">{item.label}</span>
                    </ListBoxItem>
                  )}
                </ListBox>
              </Popover>
            </Select>
            <IconButton size="sm" icon={RotateCw} label="Read BuildKit's history again" tooltip="Read again" isDisabled={history.isFetching} onPress={() => void history.refetch()} />
            {ability?.export && records.length > 0 && (
              <Button size="sm" icon={Download} onPress={() => void exportTo([], `${shownBuilder ?? "builds"}-history`)}>
                Export All…
              </Button>
            )}
            {ability?.import && (
              <Button size="sm" icon={Upload} onPress={() => void importFile()}>
                Import…
              </Button>
            )}
          </span>
        )}
      </div>
      <p className="subtle">
        What BuildKit recorded{shownBuilder ? ` on ${shownBuilder}` : ""}: builds from Quayside, a terminal or your editor, with what each started from and made.
      </p>
      {unsupported ? (
        <p className="subtle">{unsupported}</p>
      ) : history.isPending ? (
        <SkeletonRows rows={3} label="Reading BuildKit's history" />
      ) : history.error ? (
        <Banner tone="warn" icon={CircleX} title="Couldn't read BuildKit's history">
          {history.error.message}
        </Banner>
      ) : ability && !ability.list ? (
        <p className="subtle">{ability.reason}</p>
      ) : records.length === 0 ? (
        <p className="subtle">BuildKit hasn't recorded a build{shownBuilder ? ` on ${shownBuilder}` : ""} yet.</p>
      ) : (
        <div ref={layout.ref} style={{ minWidth: 0 }}>
          <TableFrame {...layout.containerProps}>
            <Table aria-label="BuildKit history" className="table bk-table" onRowAction={(k) => setInspecting(String(k))}>
              <TableHeader columns={columns} dependencies={[layout.columnProps]}>
                {(col) => (
                  <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className} isRowHeader={col.id === "name"}>
                    {col.id === "actions" ? <span className="visually-hidden">{col.label}</span> : col.label}
                  </SortableColumn>
                )}
              </TableHeader>
              <TableBody items={records} dependencies={[columns, ours]}>
                {(r) => {
                  const lamp = lampOf(r.status);
                  const name = r.name ?? r.id;
                  const own = ours.get(r.id);
                  return (
                    <Row id={r.id} columns={columns} className="react-aria-Row" dependencies={[ours]}>
                      {(col) => {
                        switch (col.id) {
                          case "name":
                            return (
                              <Cell textValue={name}>
                                <span className="build-cell">
                                  <span className="cell-title mono truncate" title={name} translate="no">
                                    {name}
                                  </span>
                                  <span className="build-context mono" translate="no">
                                    {r.id.slice(0, 12)}
                                  </span>
                                </span>
                              </Cell>
                            );
                          case "status":
                            return (
                              <Cell textValue={lamp.label}>
                                <Lamp spec={lamp} />
                              </Cell>
                            );
                          case "steps":
                            return (
                              <Cell textValue={`${r.totalSteps} steps`}>
                                <span className="num">
                                  {pluralize(r.totalSteps, "step")}
                                  {r.cachedSteps > 0 && <span className="subtle"> · {r.cachedSteps} cached</span>}
                                </span>
                              </Cell>
                            );
                          case "duration":
                            return (
                              <Cell>
                                <span className="num muted">{took(r)}</span>
                              </Cell>
                            );
                          case "started":
                            return (
                              <Cell textValue={since(r.createdMs)}>
                                <span className="num muted" title={when(r.createdMs)}>
                                  {since(r.createdMs)}
                                </span>
                              </Cell>
                            );
                          default:
                            return (
                              <Cell>
                                <span className="cell-actions">
                                  {own && (
                                    <Link className="btn btn-icon btn-quiet btn-sm" href={`/builds/${own}`} aria-label={`Quayside's build of ${name}`}>
                                      <Hammer size={16} aria-hidden="true" />
                                    </Link>
                                  )}
                                  <ActionMenu
                                    label={`Actions for ${name}`}
                                    actions={[
                                      { id: "inspect", label: "Inspect…", icon: FileSearch },
                                      ...(ability?.export ? [{ id: "export", label: "Export…", icon: Download }] : []),
                                      { id: "copy", label: "Copy Record ID", icon: Copy },
                                      ...(ability?.remove ? [{ id: "remove", label: "Remove from History…", icon: Trash, danger: true, separatorBefore: true, disabled: r.status === "running" }] : []),
                                    ]}
                                    onAction={(id) => {
                                      if (id === "inspect") setInspecting(r.id);
                                      else if (id === "export") void exportTo([r.id], name);
                                      else if (id === "copy") void navigator.clipboard.writeText(r.id).then(() => notify({ tone: "ok", title: "Copied the record ID" }, "info"));
                                      else if (id === "remove") void remove(r);
                                    }}
                                    trigger={
                                      <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={`More actions for ${name}`}>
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
          {history.data?.more && <p className="subtle bk-more">Showing the newest 200. Export All writes every record.</p>}
          {!ability?.import && ability?.importReason && (
            <p className="subtle bk-more">
              <Info size={12} aria-hidden="true" /> {ability.importReason}
            </p>
          )}
        </div>
      )}
      <DetailDialog id={inspecting} builder={builder} onClose={() => setInspecting(null)} />
    </section>
  );
}
