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
import { formatRelative } from "../lib/format";
import { t, useT, type Translate } from "../lib/i18n";
import { SortableColumn, TableFrame } from "../lib/list";
import { formatLocale } from "../lib/locale";
import { useUi } from "../lib/ui";
import { Lamp, type LampSpec } from "./status";
import { ActionMenu, Banner, Button, DialogBody, IconButton, SkeletonRows } from "./ui";

function lampOf(status: string): LampSpec {
  switch (status) {
    case "completed":
      return { tone: "ok", label: t("buildkitHistory.status.completed", "Completed"), icon: CircleCheck };
    case "running":
      return { tone: "info", label: t("buildkitHistory.status.running", "Running"), icon: LoaderCircle, spin: true };
    case "error":
    case "failed":
      return { tone: "danger", label: t("buildkitHistory.status.failed", "Failed"), icon: CircleX };
    case "canceled":
      return { tone: "idle", label: t("buildkitHistory.status.cancelled", "Cancelled"), icon: CircleSlash };
    default:
      return { tone: "idle", label: status, icon: CircleSlash };
  }
}

/** What an attachment is, in a word or two. */
export function attachmentWords(kind: string) {
  if (kind.includes("image.index")) return t("buildkitHistory.attachment.imageIndex", "Image index");
  if (kind.includes("image.manifest")) return t("buildkitHistory.attachment.imageManifest", "Image manifest");
  if (kind.includes("provenance")) return t("buildkitHistory.attachment.provenance", "Provenance");
  if (kind.includes("spdx") || kind.includes("cyclonedx")) return "SBOM";
  return kind;
}

const when = (ms: number | null) => (ms ? new Date(ms).toLocaleString(formatLocale()) : t("buildkitHistory.notRecorded", "Not recorded"));
const since = (ms: number | null) => (ms ? formatRelative(ms / 1000) : t("buildkitHistory.notRecorded", "Not recorded"));
const took = (r: Pick<HistoryRecord, "createdMs" | "completedMs">) => (r.createdMs && r.completedMs ? buildDuration(Math.max(0, r.completedMs - r.createdMs)) : "—");

function historyColumns(t: Translate): (ColumnSpec & { label: string; className: string })[] {
  return [
    { id: "name", label: t("buildkitHistory.columns.build", "Build"), className: "", min: 160, max: 360, grow: 1 },
    { id: "status", label: t("buildkitHistory.columns.status", "Status"), className: "col-status", min: 96, max: 160, keep: true },
    { id: "steps", label: t("buildkitHistory.columns.steps", "Steps"), className: "col-steps", min: 110, max: 200, hide: 2 },
    { id: "duration", label: t("buildkitHistory.columns.duration", "Duration"), className: "col-duration", min: 72, hide: 1, keep: true },
    { id: "started", label: t("buildkitHistory.columns.started", "Started"), className: "col-created", min: 120, hide: 3 },
    { id: "actions", label: t("buildkitHistory.columns.actions", "Actions"), className: "col-actions", fixed: true },
  ];
}

function DetailDialog({ id, builder, onClose }: { id: string | null; builder: string | null; onClose: () => void }) {
  const t = useT();
  const engine = useActiveKind();
  const detail = useQuery({ queryKey: [engine, "buildkit-history", builder, "inspect", id], queryFn: () => buildkitApi.historyInspect(engine, builder, id!), enabled: !!id, staleTime: 60_000, retry: false });
  const d = detail.data;
  return (
    <ModalOverlay className="modal-overlay" isOpen={!!id} onOpenChange={(o) => !o && onClose()} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog bk-detail">
          <Heading slot="title" className="dialog-title">
            {d?.name ?? t("buildkitHistory.detail.title", "Build record")}
          </Heading>
          <DialogBody>
          {detail.isPending ? (
            <SkeletonRows rows={5} label={t("buildkitHistory.detail.reading", "Reading the build record")} />
          ) : detail.error ? (
            <Banner tone="danger" icon={CircleX} title={t("buildkitHistory.detail.readFailed", "Couldn't read the build record")}>
              {detail.error.message}
            </Banner>
          ) : d ? (
            <DetailBody d={d} />
          ) : null}
          </DialogBody>
          <div className="dialog-actions">
            <Button variant="primary" onPress={onClose}>
              {t("buildkitHistory.detail.close", "Close")}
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
  const t = useT();
  const lamp = lampOf(d.status);
  return (
    <div className="bk-detail-body">
      <p className="bk-status">
        <Lamp spec={lamp} />
        <span className="subtle">
          {t(
            "buildkitHistory.detail.summary",
            { one: "{{count}} step, {{cached}} cached · {{duration}} · {{started}}", other: "{{count}} steps, {{cached}} cached · {{duration}} · {{started}}" },
            { count: d.totalSteps, cached: d.cachedSteps, duration: d.durationMs != null ? buildDuration(d.durationMs) : "—", started: when(d.startedMs) },
          )}
        </span>
      </p>
      <Pairs
        label={t("buildkitHistory.detail.build", "Build")}
        rows={[
          { key: t("buildkitHistory.detail.context", "Context"), value: d.context ?? "—" },
          // i18n-ignore: the file's name, the same in every language.
          { key: "Dockerfile", value: d.dockerfile ?? "—" },
          ...(d.target ? [{ key: t("buildkitHistory.detail.target", "Target stage"), value: d.target }] : []),
          ...(d.platforms.length ? [{ key: t("buildkitHistory.detail.platforms", "Platforms"), value: d.platforms.join(", ") }] : []),
          ...(d.vcsRepository ? [{ key: t("buildkitHistory.detail.repository", "Repository"), value: `${d.vcsRepository}${d.vcsRevision ? ` @ ${d.vcsRevision.slice(0, 12)}` : ""}` }] : []),
          { key: t("buildkitHistory.detail.record", "Record"), value: d.id },
        ]}
      />
      {d.error && (
        <section className="bk-error" aria-label={t("buildkitHistory.detail.whatFailed", "What failed")}>
          <Banner tone="danger" icon={CircleX} title={d.error.step ? t("buildkitHistory.detail.stepFailed", "{{step}} failed", { step: d.error.step }) : t("buildkitHistory.detail.buildFailed", "The build failed")} quiet>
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
      <Pairs label={t("buildkitHistory.detail.buildArgs", "Build arguments")} rows={d.buildArgs} />
      <Pairs label={t("buildkitHistory.detail.namedContexts", "Named contexts")} rows={d.namedContexts} />
      <Pairs label={t("buildkitHistory.detail.labels", "Labels")} rows={d.labels} />
      {d.materials.length > 0 && (
        <section aria-label={t("buildkitHistory.detail.materials.label", "What it started from")}>
          <h3 className="bk-subtitle">{t("buildkitHistory.detail.materials.title", "Started from")}</h3>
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
        <section aria-label={t("buildkitHistory.detail.attachments.label", "What it made")}>
          <h3 className="bk-subtitle">{t("buildkitHistory.detail.attachments.title", "Made")}</h3>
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
  const t = useT();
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
  const specs = useMemo(() => historyColumns(t), [t]);
  const layout = useColumnLayout("buildkit-history", specs, records);
  const columns = layout.columns;
  const current = builders.data?.find((b) => b.current);
  const shownBuilder = builder ?? current?.name ?? null;
  // Quayside's own builds, by BuildKit's record id, to link back to them.
  const ours = useMemo(() => new Map((builds.data ?? []).filter((b) => b.buildkitRef).map((b) => [b.buildkitRef!.split("/").pop()!, b.id])), [builds.data]);

  const exportTo = async (ids: string[], name: string) => {
    const path = await save({ title: t("buildkitHistory.export.dialogTitle", "Export builds"), defaultPath: `${name}.dockerbuild`, filters: [{ name: t("buildkitHistory.fileFilter", "Docker build records"), extensions: ["dockerbuild"] }] });
    if (!path) return;
    try {
      await buildkitApi.historyExport(engine, builder, ids, path);
      notify({ tone: "ok", title: ids.length === 1 ? t("buildkitHistory.export.exportedBuild", "Exported the build") : t("buildkitHistory.export.exportedBuilds", "Exported the builds"), description: path, action: { label: t("buildkitHistory.export.showInFolder", "Show in Folder"), run: () => void revealItemInDir(path) } }, "success");
    } catch (e) {
      notify({ tone: "danger", title: t("buildkitHistory.export.failed", "Couldn't export"), description: (e as { message: string }).message }, "failure");
    }
  };
  const importFile = async () => {
    const path = await open({ title: t("buildkitHistory.import.dialogTitle", "Import builds into Docker Desktop"), multiple: false, filters: [{ name: t("buildkitHistory.fileFilter", "Docker build records"), extensions: ["dockerbuild"] }] });
    if (typeof path !== "string") return;
    try {
      await buildkitApi.historyImport(engine, path);
      notify({ tone: "ok", title: t("buildkitHistory.import.done", "Imported into Docker Desktop"), description: t("buildkitHistory.import.doneHint", "It's in Docker Desktop's Builds view, under Imported.") }, "success");
    } catch (e) {
      notify({ tone: "danger", title: t("buildkitHistory.import.failed", "Couldn't import"), description: (e as { message: string }).message }, "failure");
    }
  };
  const remove = async (r: HistoryRecord) => {
    const ok = await confirm({
      title: t("buildkitHistory.remove.title", "Remove {{name}} from BuildKit's history?", { name: r.name ?? r.id }),
      body: t("buildkitHistory.remove.body", "BuildKit forgets this build's record, log and attestations. The image it made stays, and so does Quayside's own build history."),
      confirmLabel: t("buildkitHistory.remove.confirm", "Remove"),
    });
    if (!ok) return;
    try {
      await buildkitApi.historyRemove(engine, builder, r.id);
      notify({ tone: "ok", title: t("buildkitHistory.remove.done", "Removed the build record") }, "info");
    } catch (e) {
      notify({ tone: "danger", title: t("buildkitHistory.remove.failed", "Couldn't remove the build record"), description: (e as { message: string }).message }, "failure");
    } finally {
      void queryClient.invalidateQueries({ queryKey: [engine, "buildkit-history"] });
    }
  };

  const builderItems = [{ id: "", label: current ? t("buildkitHistory.builder.current", "{{name}} (in use)", { name: current.name }) : t("buildkitHistory.builder.inUse", "The one in use") }, ...(builders.data ?? []).filter((b) => !b.current).map((b) => ({ id: b.name, label: b.name }))];
  return (
    <section className="builders bk-history" aria-labelledby="bk-history-title">
      <div className="bk-head">
        <h2 id="bk-history-title">{t("buildkitHistory.title", "BuildKit history")}</h2>
        {!unsupported && (
          <span className="toolbar-actions">
            <Select className="bk-builder" aria-label={t("buildkitHistory.builder.label", "Builder")} selectedKey={builder ?? ""} onSelectionChange={(k: Key | null) => setBuilder(k ? String(k) : null)}>
              <AriaButton className="input select-trigger">
                <SelectValue>{({ selectedText }) => <span className="truncate">{t("buildkitHistory.builder.selected", "On {{builder}}", { builder: selectedText })}</span>}</SelectValue>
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
            <IconButton size="sm" icon={RotateCw} label={t("buildkitHistory.refresh.label", "Read BuildKit's history again")} tooltip={t("buildkitHistory.refresh.tooltip", "Read again")} isDisabled={history.isFetching} onPress={() => void history.refetch()} />
            {ability?.export && records.length > 0 && (
              <Button size="sm" icon={Download} onPress={() => void exportTo([], `${shownBuilder ?? "builds"}-history`)}>
                {t("buildkitHistory.exportAll", "Export All…")}
              </Button>
            )}
            {ability?.import && (
              <Button size="sm" icon={Upload} onPress={() => void importFile()}>
                {t("buildkitHistory.import.button", "Import…")}
              </Button>
            )}
          </span>
        )}
      </div>
      <p className="subtle">
        {shownBuilder
          ? t("buildkitHistory.lede.builder", "What BuildKit recorded on {{builder}}: builds from Quayside, a terminal or your editor, with what each started from and made.", { builder: shownBuilder })
          : t("buildkitHistory.lede.any", "What BuildKit recorded: builds from Quayside, a terminal or your editor, with what each started from and made.")}
      </p>
      {unsupported ? (
        <p className="subtle">{unsupported}</p>
      ) : history.isPending ? (
        <SkeletonRows rows={3} label={t("buildkitHistory.reading", "Reading BuildKit's history")} />
      ) : history.error ? (
        <Banner tone="warn" icon={CircleX} title={t("buildkitHistory.readFailed", "Couldn't read BuildKit's history")}>
          {history.error.message}
        </Banner>
      ) : ability && !ability.list ? (
        <p className="subtle">{ability.reason}</p>
      ) : records.length === 0 ? (
        <p className="subtle">{shownBuilder ? t("buildkitHistory.empty.builder", "BuildKit hasn't recorded a build on {{builder}} yet.", { builder: shownBuilder }) : t("buildkitHistory.empty.any", "BuildKit hasn't recorded a build yet.")}</p>
      ) : (
        <div ref={layout.ref} style={{ minWidth: 0 }}>
          <TableFrame {...layout.containerProps} rows={records.length}>
            <Table aria-label={t("buildkitHistory.title", "BuildKit history")} className="table bk-table" onRowAction={(k) => setInspecting(String(k))}>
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
                              <Cell textValue={t("buildkitHistory.row.stepsText", "{{count}} steps", { count: r.totalSteps })}>
                                <span className="num">
                                  {t("buildkitHistory.row.steps", { one: "{{count}} step", other: "{{count}} steps" }, { count: r.totalSteps })}
                                  {r.cachedSteps > 0 && <span className="subtle"> · {t("buildkitHistory.row.cached", "{{count}} cached", { count: r.cachedSteps })}</span>}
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
                                    <Link className="btn btn-icon btn-quiet btn-sm" href={`/builds/${own}`} aria-label={t("buildkitHistory.row.ownBuild", "Quayside's build of {{name}}", { name })}>
                                      <Hammer size={16} aria-hidden="true" />
                                    </Link>
                                  )}
                                  <ActionMenu
                                    label={t("buildkitHistory.row.actions", "Actions for {{name}}", { name })}
                                    actions={[
                                      { id: "inspect", label: t("buildkitHistory.row.inspect", "Inspect…"), icon: FileSearch },
                                      ...(ability?.export ? [{ id: "export", label: t("buildkitHistory.row.export", "Export…"), icon: Download }] : []),
                                      { id: "copy", label: t("buildkitHistory.row.copyId", "Copy Record ID"), icon: Copy },
                                      ...(ability?.remove ? [{ id: "remove", label: t("buildkitHistory.row.remove", "Remove from History…"), icon: Trash, danger: true, separatorBefore: true, disabled: r.status === "running" }] : []),
                                    ]}
                                    onAction={(id) => {
                                      if (id === "inspect") setInspecting(r.id);
                                      else if (id === "export") void exportTo([r.id], name);
                                      else if (id === "copy") void navigator.clipboard.writeText(r.id).then(() => notify({ tone: "ok", title: t("buildkitHistory.row.copied", "Copied the record ID") }, "info"));
                                      else if (id === "remove") void remove(r);
                                    }}
                                    trigger={
                                      <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={t("buildkitHistory.row.moreActions", "More actions for {{name}}", { name })}>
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
          {history.data?.more && <p className="subtle bk-more">{t("buildkitHistory.more", "Showing the newest 200. Export All writes every record.")}</p>}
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
