import { Bookmark, Copy, DatabaseBackup, Ellipsis, Eraser, Plus, Route, Trash } from "lucide-react";
import { useMemo, useState, type ReactNode } from "react";
import { Button as AriaButton, Cell, FieldError, Input, Label, Link, Row, Table, TableBody, TableHeader, Text, TextField } from "react-aria-components";
import { useNavigate, useSearchParams } from "react-router";
import { ContainerArt } from "../components/art";
import { ListStates } from "../components/ListStates";
import { IdCode } from "../components/status";
import { ActionMenu, Button, EmptyState, FormDialog, SearchFilter, Segmented, type IconType } from "../components/ui";
import { RefreshButton } from "../components/RefreshButton";
import { NetworkMap } from "../components/Graphs";
import { TraceDialog } from "../components/NetDiag";
import type { Network } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind, useEngine } from "../lib/engine";
import { formatDateTime, formatRelative } from "../lib/format";
import { T, useT, type Translate } from "../lib/i18n";
import { matches, SelectCheckbox, SortableColumn, sortBy, useListState, useSelection, TableFrame } from "../lib/list";
import { SelectionBar } from "../components/SelectionBar";
import { api, type EngineErrorPayload } from "../lib/api";
import { useQueryClient } from "@tanstack/react-query";
import { containersQuery, useContainers, useCreateVolume, useNetworks, usePrune, useRemove, useVolumes } from "../lib/queries";
import { inShownOrder, networkItems, volumeItems } from "../lib/dialogs";
import { useUi } from "../lib/ui";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";
import { PageHeading } from "../components/PageHeading";
import { NetworkCreateDialog } from "../components/NetworkCreateDialog";
import { OriginSub, clusterWarning, originTarget } from "../components/ResourceOrigin";
import { isAnonymous, leftoversApi, networkOrigin, shortVolumeName, unusedNetworks, unusedVolumes, useVolumesUsedBy, volumeOrigin } from "../lib/leftovers";

function volumeColumnSpecs(t: Translate): (ColumnSpec & { id: string; label: string; className: string })[] {
  return [
    { id: "select", label: t("resources.volumes.columns.select", "Select"), className: "col-select", fixed: true },
    { id: "name", label: t("resources.volumes.columns.name", "Name"), className: "", min: 140, max: 360, grow: 1 },
    { id: "driver", label: t("resources.volumes.columns.driver", "Driver"), className: "col-driver", min: 72, hide: 2 },
    { id: "mountpoint", label: t("resources.volumes.columns.mountPoint", "Mount Point"), className: "", min: 140, max: 420, grow: 1, hide: 3 },
    { id: "created", label: t("resources.volumes.columns.created", "Created"), className: "col-created", min: 96, hide: 4, keep: true },
    { id: "actions", label: t("resources.volumes.columns.actions", "Actions"), className: "col-actions", fixed: true },
  ];
}

function networkColumnSpecs(t: Translate): (ColumnSpec & { id: string; label: string; className: string })[] {
  return [
    { id: "select", label: t("resources.networks.columns.select", "Select"), className: "col-select", fixed: true },
    { id: "name", label: t("resources.networks.columns.name", "Name"), className: "", min: 140, max: 320, grow: 1 },
    { id: "driver", label: t("resources.networks.columns.driver", "Driver"), className: "col-driver", min: 72, hide: 2 },
    { id: "flags", label: t("resources.networks.columns.access", "Access"), className: "col-flags", min: 96, max: 220, hide: 3 },
    { id: "id", label: t("resources.networks.columns.id", "ID"), className: "col-id", min: 96, hide: 4 },
    { id: "created", label: t("resources.networks.columns.created", "Created"), className: "col-created", min: 96, hide: 5, keep: true },
    { id: "actions", label: t("resources.networks.columns.actions", "Actions"), className: "col-actions", fixed: true },
  ];
}

const namePattern = /^[a-zA-Z0-9][a-zA-Z0-9_.-]*$/;

/** Up to four names, and how many more, for a confirmation's sentence. */
function someNames(names: string[], t: Translate): string {
  const first = names.slice(0, 4).join(", ");
  return names.length > 4 ? t("resources.volumes.bulkDelete.more", "{{names}}, and {{count}} more", { names: first, count: names.length - 4 }) : first;
}

function networkAccess(n: Network, t: Translate): string {
  if (n.driver === "null" || n.driver === "none" || n.name === "none") return t("resources.networks.access.none", "No network");
  if (n.driver === "host") return t("resources.networks.access.host", "Host network");
  return n.internal ? t("resources.networks.access.internal", "Internal only") : t("resources.networks.access.internet", "Internet access");
}
/** Checks a new volume's name. */
function validateName(value: string, t: Translate): string | null {
  const v = value.trim();
  if (!v) return t("resources.volumes.create.nameRequired", "Enter a volume name.");
  if (!namePattern.test(v)) return t("resources.volumes.create.nameInvalid", "Start with a letter or number, then use letters, numbers, _ . or - only.");
  if (v.length > 128) return t("resources.volumes.create.nameTooLong", "Use 128 characters or fewer.");
  return null;
}

function NameField({ noun, value, onChange, error, description }: { noun: string; value: string; onChange: (v: string) => void; error: string | null; description: string }) {
  const t = useT();
  return (
    <TextField className="field" value={value} onChange={onChange} isInvalid={!!error} autoFocus name={`${noun}-name`}>
      <Label className="field-label">{t("resources.volumes.create.nameLabel", "Name")}</Label>
      <Input className="input mono" spellCheck={false} autoComplete="off" placeholder={noun === "volume" ? "app-data…" : "backend…"} />
      <Text slot="description" className="field-description">
        {description}
      </Text>
      <FieldError className="field-error">{error}</FieldError>
    </TextField>
  );
}

/**
 * A selection bar button whose action reads something before it asks to confirm. It shows it's
 * busy itself, so a list of hundreds behind it doesn't render again while it waits.
 */
function ReadingButton({ icon, isPending, onPress, children }: { icon: IconType; isPending: boolean; onPress: (reading: (busy: boolean) => void) => Promise<void>; children: ReactNode }) {
  const [reading, setReading] = useState(false);
  const busy = isPending || reading;
  return (
    <Button size="sm" icon={icon} isPending={busy} isDisabled={busy} onPress={() => void onPress(setReading)}>
      {children}
    </Button>
  );
}

export function VolumesPage() {
  const t = useT();
  const navigate = useNavigate();
  const { data, isPending, error, refetch, isRefetching } = useVolumes();
  const { activeInfo } = useEngine();
  const { confirm } = useUi();
  const { notify } = useActivity();
  const remove = useRemove("volume");
  const create = useCreateVolume();
  const prune = usePrune("volumes");
  const list = useListState<"name" | "driver" | "mountpoint" | "created">({ sort: "name" });
  const [creating, setCreating] = useState(false);
  const [name, setName] = useState("");
  const [nameError, setNameError] = useState<string | null>(null);
  const all = data ?? [];
  const hasCreated = all.some((v) => v.createdAt != null);
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const selection = useSelection(all.map((v) => v.name));
  const [bulkPending, setBulkPending] = useState(false);
  // The containers list is loaded for the sidebar on every page; who uses each anonymous volume
  // comes from one inspect, made only while there are anonymous volumes to say it for.
  const containers = useContainers().data;
  const usedBy = useVolumesUsedBy(all.some((v) => isAnonymous(v.name)));
  const unused = useMemo(() => (usedBy.data ? unusedVolumes(all, usedBy.data) : []), [all, usedBy.data]);

  /** `reading` marks the Delete… button busy while Quayside reads which volumes are in use, without redrawing the list. */
  const bulkRemove = async (reading: (busy: boolean) => void) => {
    const chosen = inShownOrder(
      all.filter((v) => selection.selected.has(v.name)),
      visible,
    );
    // Busy shows only if the read is slow, so a quick confirmation opens without a flicker.
    const slow = window.setTimeout(() => reading(true), 200);
    // Without the read, the engine still refuses a volume in use; the rows just can't say which.
    const users = await leftoversApi.volumesUsedBy(engine).catch(() => ({}));
    window.clearTimeout(slow);
    reading(false);
    const items = volumeItems(chosen, users, t);
    const kept = new Set(items.filter((i) => i.skip).map((i) => i.name));
    const targets = chosen.filter((v) => !kept.has(v.name)).map((v) => v.name);
    if (targets.length === 0) {
      notify(
        {
          tone: "warn",
          title: t("resources.volumes.bulkDelete.allInUse", { one: "That volume is in use, so it can't be deleted", other: "Those volumes are all in use, so none can be deleted" }, { count: chosen.length }),
          description: t("resources.volumes.bulkDelete.allInUseHint", "Remove the containers that use them first."),
        },
        "info",
      );
      return;
    }
    const ok = await confirm({
      title: t("resources.volumes.bulkDelete.title", { one: "Delete {{count}} volume?", other: "Delete {{count}} volumes?" }, { count: targets.length }),
      body: t(
        "resources.volumes.bulkDelete.lead",
        { one: "All data in this volume is deleted. This can't be undone.", other: "All data in these volumes is deleted. This can't be undone." },
        { count: targets.length },
      ),
      items,
      itemsLabel: t("resources.volumes.bulkDelete.items", "Volumes"),
      confirmLabel: t("resources.volumes.bulkDelete.confirm", { one: "Delete {{count}} Volume", other: "Delete {{count}} Volumes" }, { count: targets.length }),
    });
    if (!ok) return;
    setBulkPending(true);
    const results = await Promise.allSettled(targets.map((name) => api.remove(engine, "volume", name)));
    setBulkPending(false);
    void queryClient.invalidateQueries({ queryKey: [engine, "volumes"] });
    const failed = results.flatMap((r, n) => (r.status === "rejected" ? [`${targets[n]}: ${(r.reason as EngineErrorPayload).message}`] : []));
    if (failed.length === 0) {
      notify({ tone: "ok", title: t("resources.volumes.bulkDelete.done", { one: "Deleted {{count}} volume", other: "Deleted {{count}} volumes" }, { count: targets.length }) }, "success");
      selection.clear();
    } else
      notify(
        {
          tone: "danger",
          title: t(
            "resources.volumes.bulkDelete.partial",
            { one: "Deleted {{deleted}} of {{count}} volume", other: "Deleted {{deleted}} of {{count}} volumes" },
            { deleted: targets.length - failed.length, count: targets.length },
          ),
          description: failed.join("\n"),
        },
        "failure",
      );
  };

  const visible = useMemo(
    () =>
      sortBy(
        all.filter((v) => matches(list.query, v.name, v.driver, v.mountpoint)),
        list.sort,
        { name: (v) => v.name, driver: (v) => v.driver, mountpoint: (v) => v.mountpoint, created: (v) => v.createdAt },
      ),
    [all, list.query, list.sort],
  );

  const openCreate = () => {
    setName("");
    setNameError(null);
    setCreating(true);
  };

  const volumeColumns = useMemo(() => volumeColumnSpecs(t).filter((c) => c.id !== "created" || hasCreated), [hasCreated, t]);
  const layout = useColumnLayout("volumes", volumeColumns, visible);
  const columns = layout.columns;
  return (
    <div className="page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading>{t("resources.volumes.title", "Volumes")}</PageHeading>
          {data && <span className="page-meta">{t("resources.volumes.count", { one: "{{count}} volume", other: "{{count}} volumes" }, { count: all.length })}</span>}
        </div>
        <div className="header-actions">
          <RefreshButton list="volumes" />
          <Button
            variant="quiet"
            icon={Eraser}
            unavailable={
              usedBy.isLoading
                ? t("resources.volumes.prune.checking", "Checking which volumes are in use…")
                : unused.length === 0 && t("resources.volumes.prune.none", "No anonymous volumes are unused. Named volumes stay until you delete them.")
            }
            isPending={prune.isPending}
            onPress={async () => {
              const ok = await confirm({
                title: t("resources.volumes.prune.title", "Remove unused volumes?"),
                body: t(
                  "leftovers.volumes.prune.body",
                  {
                    one: "Deletes {{names}}, an anonymous volume no container uses, with its data. Named volumes stay until you delete them. This can't be undone.",
                    other: "Deletes {{names}}: anonymous volumes no container uses, with their data. Named volumes stay until you delete them. This can't be undone.",
                  },
                  { names: someNames(unused.map(shortVolumeName), t), count: unused.length },
                ),
                confirmLabel: t("leftovers.volumes.prune.confirm", { one: "Delete {{count}} Volume", other: "Delete {{count}} Volumes" }, { count: unused.length }),
              });
              if (ok) prune.mutate();
            }}
          >
            {t("resources.volumes.prune.label", "Remove Unused")}
          </Button>
          <Button variant="primary" icon={Plus} onPress={openCreate}>
            {t("resources.volumes.create.label", "Create Volume")}
          </Button>
        </div>
      </header>

      {all.length > 0 && (
        <div className="toolbar" role="search">
          <SearchFilter
            label={t("resources.volumes.filter.label", "Filter volumes")}
            value={list.query}
            onChange={list.setQuery}
            placeholder={t("resources.volumes.filter.placeholder", "Filter by name or driver…")}
          />
        </div>
      )}

      <div ref={layout.ref} style={{ minWidth: 0 }}>
        <ListStates
          what="volumes"
          loading={t("resources.volumes.loading", "Loading volumes")}
          failed={(engine) => t("resources.volumes.failed", { named: "Couldn't list volumes from {{engine}}", other: "Couldn't list volumes from the engine" }, { select: engine ? "named" : "other", engine: engine ?? "" })}
          fact={list.query.trim() ? <T id="resources.volumes.noResults.query" message="No volumes match “{{query}}”." values={{ query: <span className="no-results-query">{list.query.trim()}</span> }} /> : t("resources.volumes.noResults.filters", "No volumes match these filters.")}
          isPending={isPending}
          error={error}
          refetch={() => void refetch()}
          isRefetching={isRefetching}
          total={all.length}
          shown={visible.length}
          onClearFilters={list.clear}
          query={list.query}
          empty={
            <EmptyState
              art={<ContainerArt />}
              title={t("resources.volumes.empty.title", "No volumes yet")}
              actions={
                <Button variant="primary" icon={Plus} onPress={openCreate}>
                  {t("resources.volumes.create.label", "Create Volume")}
                </Button>
              }
            >
              <T
                id="resources.volumes.empty.body"
                message="Volumes keep data safe when containers are removed or recreated. Mount one with {{command}}."
                values={{
                  // i18n-ignore: a command
                  command: <span className="mono">-v name:/path</span>,
                }}
              />
            </EmptyState>
          }
        >
          <TableFrame {...layout.containerProps}>
            <Table
              aria-label={t("resources.volumes.table", "Volumes")}
              className="table"
              sortDescriptor={list.sort}
              onSortChange={list.setSort}
              {...selection.tableProps(visible.map((v) => v.name))}
              onRowAction={(key) => navigate(`/volumes/${encodeURIComponent(String(key))}`)}
            >
              <TableHeader columns={columns} dependencies={[layout.columnProps]}>
                {(col) =>
                  col.id === "select" ? (
                    <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className}>
                      <SelectCheckbox label={t("resources.volumes.selectAll", "Select all volumes")} />
                    </SortableColumn>
                  ) : (
                    <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className} allowsSorting={col.id !== "actions"} isRowHeader={col.id === "name"}>
                      {col.id === "actions" ? <span className="visually-hidden">{col.label}</span> : col.label}
                    </SortableColumn>
                  )
                }
              </TableHeader>
              <TableBody items={visible.map((v) => ({ ...v, id: v.name }))} dependencies={[columns, containers, usedBy.data]}>
                {(v) => (
                  <Row id={v.name} columns={columns} className="react-aria-Row row-enter" dependencies={[containers, usedBy.data, t]}>
                    {(col) => {
                      switch (col.id) {
                        case "select":
                          return (
                            <Cell>
                              <SelectCheckbox label={t("resources.volumes.row.select", "Select {{name}}", { name: shortVolumeName(v.name) })} />
                            </Cell>
                          );
                        case "name":
                          return (
                            <Cell textValue={v.name}>
                              <span className="cell-primary">
                                <Link
                                  className="cell-title cell-link mono"
                                  href={`/volumes/${encodeURIComponent(v.name)}`}
                                  translate="no"
                                  aria-label={t("resources.volumes.row.view", "View details for {{name}}", { name: shortVolumeName(v.name) })}
                                >
                                  <span title={v.name}>{shortVolumeName(v.name)}</span>
                                </Link>
                                <OriginSub origin={volumeOrigin(v, containers ?? [], usedBy.data)} noun="volume" />
                              </span>
                            </Cell>
                          );
                        case "driver":
                          return <Cell>{v.driver}</Cell>;
                        case "mountpoint":
                          return (
                            <Cell textValue={v.mountpoint ?? ""}>
                              <span className="code" title={v.mountpoint ?? undefined} translate="no">
                                {v.mountpoint ?? "—"}
                              </span>
                            </Cell>
                          );
                        case "created":
                          return (
                            <Cell textValue={formatDateTime(v.createdAt)}>
                              <span className="muted num">{formatRelative(v.createdAt)}</span>
                            </Cell>
                          );
                        default: {
                          const target = originTarget(volumeOrigin(v, containers ?? [], usedBy.data), t);
                          return (
                            <Cell>
                              <span className="cell-actions">
                                <ActionMenu
                                  label={t("resources.volumes.row.actions", "Actions for {{name}}", { name: shortVolumeName(v.name) })}
                                  actions={[
                                    ...(target ? [{ id: "origin", label: target.label, icon: target.icon }] : []),
                                    { id: "copy", label: t("resources.volumes.menu.copyName", "Copy Name"), icon: Copy },
                                    { id: "savepoint", label: t("resources.volumes.menu.takeSavePoint", "Take Save Point…"), icon: Bookmark, separatorBefore: true },
                                    { id: "backup", label: t("resources.volumes.menu.backUp", "Back Up…"), icon: DatabaseBackup },
                                    { id: "remove", label: t("resources.volumes.menu.delete", "Delete…"), icon: Trash, danger: true, separatorBefore: true },
                                  ]}
                                  onAction={async (id) => {
                                    if (id === "origin" && target) {
                                      navigate(target.href);
                                      return;
                                    }
                                    if (id === "copy") {
                                      await navigator.clipboard.writeText(v.name);
                                      notify({ tone: "ok", title: t("resources.volumes.copied", "Copied volume name") }, "info");
                                      return;
                                    }
                                    if (id === "savepoint" || id === "backup") {
                                      const at = id === "savepoint" ? "tab=savepoints&do=take" : "tab=backups&do=backup";
                                      navigate(`/volumes/${encodeURIComponent(v.name)}?${at}`);
                                      return;
                                    }
                                    const ok = await confirm({
                                      title: t("resources.volumes.delete.title", "Delete volume {{name}}?", { name: shortVolumeName(v.name) }),
                                      body: (
                                        <>
                                          {v.cluster && <p>{clusterWarning("volume", t)}</p>}
                                          <p>
                                            {t(
                                              "resources.volumes.delete.body",
                                              "All data in this volume is permanently deleted. This can't be undone. Volumes in use by a container can't be deleted.",
                                            )}
                                          </p>
                                        </>
                                      ),
                                      confirmLabel: t("resources.volumes.delete.confirm", "Delete Volume"),
                                    });
                                    if (ok) remove.mutate({ id: v.name, name: v.name });
                                  }}
                                  trigger={
                                    <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={t("resources.volumes.row.more", "More actions for {{name}}", { name: shortVolumeName(v.name) })}>
                                      <Ellipsis size={16} aria-hidden="true" />
                                    </AriaButton>
                                  }
                                />
                              </span>
                            </Cell>
                          );
                        }
                      }
                    }}
                  </Row>
                )}
              </TableBody>
            </Table>
          </TableFrame>
        </ListStates>
      </div>

      <SelectionBar count={selection.count} noun="volume" onClear={selection.clear}>
        <ReadingButton icon={Trash} isPending={bulkPending} onPress={bulkRemove}>
          {t("resources.volumes.bulkDelete.label", "Delete…")}
        </ReadingButton>
      </SelectionBar>

      <FormDialog
        isOpen={creating}
        onOpenChange={setCreating}
        title={t("resources.volumes.create.title", "Create a Volume")}
        submitLabel={t("resources.volumes.create.label", "Create Volume")}
        isPending={create.isPending}
        onSubmit={async () => {
          const problem = validateName(name, t);
          setNameError(problem);
          if (problem) return false;
          try {
            await create.mutateAsync({ name: name.trim() });
            return true;
          } catch {
            return false;
          }
        }}
      >
        <NameField
          noun="volume"
          value={name}
          onChange={(v) => {
            setName(v);
            if (nameError) setNameError(null);
          }}
          error={nameError}
          description={
            activeInfo
              ? t("resources.volumes.create.description", "Stored by {{engine}}. Mount it in a container with {{command}}.", {
                  engine: activeInfo.displayName,
                  command: `-v ${name.trim() || "name"}:/path`,
                })
              : t("resources.volumes.create.descriptionEngine", "Stored by the engine. Mount it in a container with {{command}}.", { command: `-v ${name.trim() || "name"}:/path` })
          }
        />
      </FormDialog>
    </div>
  );
}

export function NetworksPage() {
  const t = useT();
  const navigate = useNavigate();
  const [params, setParams] = useSearchParams();
  // Below 1,100px wide the map shrinks its names past reading, so the page opens on List there; the
  // window's width when it opens decides, so resizing doesn't swap the view under you.
  const [narrow] = useState(() => window.innerWidth < 1100);
  const asked = params.get("view");
  const view = asked === "list" || asked === "map" ? asked : narrow ? "list" : "map";
  const containers = useContainers();
  const { data, isPending, error, refetch, isRefetching } = useNetworks();
  const { confirm } = useUi();
  const { notify } = useActivity();
  const remove = useRemove("network");
  const prune = usePrune("networks");
  const list = useListState<"name" | "driver" | "id" | "created">({ sort: "name" });
  const all = data ?? [];
  const custom = all.filter((n) => !n.builtin).length;
  const unused = useMemo(() => unusedNetworks(all, containers.data ?? []), [all, containers.data]);
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const selection = useSelection(all.map((n) => n.id || n.name));
  const [bulkPending, setBulkPending] = useState(false);

  const bulkRemove = async () => {
    const chosen = inShownOrder(
      all.filter((n) => selection.selected.has(n.id || n.name)),
      visible,
    );
    // Which containers use which network comes from the containers list; a press before it has loaded waits for it.
    const users = await queryClient.ensureQueryData(containersQuery(engine)).catch(() => []);
    const items = networkItems(chosen, users, t);
    const kept = new Set(items.filter((i) => i.skip).map((i) => i.name));
    const targets = chosen.filter((n) => !kept.has(n.name)).map((n) => n.name);
    if (targets.length === 0) {
      notify(
        {
          tone: "warn",
          title: t("resources.networks.bulkRemove.noneRemovable", { one: "That network can't be removed", other: "None of those networks can be removed" }, { count: chosen.length }),
          description: t("resources.networks.bulkRemove.noneRemovableHint", "Built-in networks stay, and so do networks a container is connected to."),
        },
        "info",
      );
      return;
    }
    const ok = await confirm({
      title: t("resources.networks.bulkRemove.title", { one: "Remove {{count}} network?", other: "Remove {{count}} networks?" }, { count: targets.length }),
      body: t(
        "resources.networks.bulkRemove.lead",
        { one: "The network is removed. A container can't join it again until you create it again.", other: "These networks are removed. A container can't join one again until you create it again." },
        { count: targets.length },
      ),
      items,
      itemsLabel: t("resources.networks.bulkRemove.items", "Networks"),
      confirmLabel: t("resources.networks.bulkRemove.confirm", { one: "Remove {{count}} Network", other: "Remove {{count}} Networks" }, { count: targets.length }),
    });
    if (!ok) return;
    setBulkPending(true);
    const results = await Promise.allSettled(targets.map((name) => api.remove(engine, "network", name)));
    setBulkPending(false);
    void queryClient.invalidateQueries({ queryKey: [engine, "networks"] });
    const failed = results.flatMap((r, n) => (r.status === "rejected" ? [`${targets[n]}: ${(r.reason as EngineErrorPayload).message}`] : []));
    if (failed.length === 0) {
      notify({ tone: "ok", title: t("resources.networks.bulkRemove.done", { one: "Removed {{count}} network", other: "Removed {{count}} networks" }, { count: targets.length }) }, "success");
      selection.clear();
    } else
      notify(
        {
          tone: "danger",
          title: t(
            "resources.networks.bulkRemove.partial",
            { one: "Removed {{removed}} of {{count}} network", other: "Removed {{removed}} of {{count}} networks" },
            { removed: targets.length - failed.length, count: targets.length },
          ),
          description: failed.join("\n"),
        },
        "failure",
      );
  };

  const visible = useMemo(
    () =>
      sortBy(
        all.filter((n) => matches(list.query, n.name, n.driver, n.id)),
        list.sort,
        { name: (n) => `${n.builtin ? 1 : 0}-${n.name}`, driver: (n) => n.driver, id: (n) => n.id, created: (n) => n.createdAt },
      ),
    [all, list.query, list.sort],
  );

  const openCreate = () => setParams((p) => (p.set("create", "1"), p), { replace: true });

  const networkColumns = useMemo(() => networkColumnSpecs(t), [t]);
  const layout = useColumnLayout("networks", networkColumns, visible);
  const columns = layout.columns;
  return (
    <div className="page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading>{t("resources.networks.title", "Networks")}</PageHeading>
          {data && (
            <span className="page-meta">
              {t("resources.networks.count", { one: "{{count}} network", other: "{{count}} networks" }, { count: all.length })} ·{" "}
              {t("resources.networks.custom", "{{count}} custom", { count: custom })}
            </span>
          )}
        </div>
        <div className="header-actions">
          <RefreshButton list="networks" />
          <Button
            variant="quiet"
            icon={Eraser}
            unavailable={unused.length === 0 && t("resources.networks.prune.none", "No unused networks")}
            isPending={prune.isPending}
            onPress={async () => {
              const ok = await confirm({
                title: t("resources.networks.prune.title", "Remove unused networks?"),
                body: t(
                  "leftovers.networks.prune.body",
                  {
                    one: "Removes {{names}}: no container is on it, running or stopped. Built-in networks and the parts of Quayside's Kubernetes cluster stay.",
                    other: "Removes {{names}}: no container is on them, running or stopped. Built-in networks and the parts of Quayside's Kubernetes cluster stay.",
                  },
                  { names: someNames(unused, t), count: unused.length },
                ),
                confirmLabel: t("leftovers.networks.prune.confirm", { one: "Remove {{count}} Network", other: "Remove {{count}} Networks" }, { count: unused.length }),
              });
              if (ok) prune.mutate();
            }}
          >
            {t("resources.networks.prune.label", "Remove Unused")}
          </Button>
          <Button
            icon={Route}
            unavailable={!containers.data?.some((c) => c.state === "running") && t("resources.networks.noneRunning", "No running container to trace from")}
            onPress={() => setParams((p) => (p.set("trace", "1"), p), { replace: true })}
          >
            {t("resources.networks.trace", "Trace a Request…")}
          </Button>
          <Button variant="primary" icon={Plus} onPress={openCreate}>
            {t("resources.networks.create.label", "Create Network")}
          </Button>
        </div>
      </header>

      {all.length > 0 && (
        <div className="toolbar" role="search">
          <SearchFilter
            label={t("resources.networks.filter.label", "Filter networks")}
            value={list.query}
            onChange={list.setQuery}
            placeholder={t("resources.networks.filter.placeholder", "Filter by name, driver or ID…")}
          />
          <Segmented<"list" | "map">
            label={t("resources.networks.view.label", "View")}
            value={view}
            onChange={(v) => setParams((p) => (p.set("view", v), p), { replace: true })}
            options={[
              { id: "map", label: t("resources.networks.view.map", "Map") },
              { id: "list", label: t("resources.networks.view.list", "List") },
            ]}
          />
        </div>
      )}

      <div ref={layout.ref} className={view === "map" ? "graph-host" : undefined} style={{ minWidth: 0 }}>
        <ListStates
          what="networks"
          loading={t("resources.networks.loading", "Loading networks")}
          failed={(engine) => t("resources.networks.failed", { named: "Couldn't list networks from {{engine}}", other: "Couldn't list networks from the engine" }, { select: engine ? "named" : "other", engine: engine ?? "" })}
          fact={list.query.trim() ? <T id="resources.networks.noResults.query" message="No networks match “{{query}}”." values={{ query: <span className="no-results-query">{list.query.trim()}</span> }} /> : t("resources.networks.noResults.filters", "No networks match these filters.")}
          isPending={isPending}
          error={error}
          refetch={() => void refetch()}
          isRefetching={isRefetching}
          total={all.length}
          shown={visible.length}
          onClearFilters={list.clear}
          query={list.query}
          empty={
            <EmptyState title={t("resources.networks.empty.title", "No networks")}>
              {t("resources.networks.empty.body", "The engine didn't report any networks, not even its built-in ones. Check the engine's status.")}
            </EmptyState>
          }
        >
          {view === "map" ? (
            <NetworkMap networks={visible} containers={containers.data ?? []} />
          ) : (
          <TableFrame {...layout.containerProps}>
            <Table
              aria-label={t("resources.networks.table", "Networks")}
              className="table"
              sortDescriptor={list.sort}
              onSortChange={list.setSort}
              {...selection.tableProps(visible.map((n) => n.id || n.name))}
              onRowAction={(key) => {
                const n = all.find((x) => x.id === key || x.name === key);
                if (n) navigate(`/networks/${encodeURIComponent(n.name)}`);
              }}
            >
              <TableHeader columns={columns} dependencies={[layout.columnProps]}>
                {(col) =>
                  col.id === "select" ? (
                    <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className}>
                      <SelectCheckbox label={t("resources.networks.selectAll", "Select all networks")} />
                    </SortableColumn>
                  ) : (
                  <SortableColumn
                    id={col.id} {...layout.columnProps(col.id)}
                    className={col.className}
                    allowsSorting={col.id !== "actions" && col.id !== "flags"}
                    isRowHeader={col.id === "name"}
                  >
                    {col.id === "actions" ? <span className="visually-hidden">{col.label}</span> : col.label}
                  </SortableColumn>
                  )
                }
              </TableHeader>
              <TableBody items={visible.map((n) => ({ ...n, key: n.id || n.name }))} dependencies={[columns, containers.data]}>
                {(n) => (
                  <Row id={n.key} columns={columns} className="react-aria-Row row-enter" dependencies={[containers.data, t]}>
                    {(col) => {
                      switch (col.id) {
                        case "select":
                          return (
                            <Cell>
                              <SelectCheckbox label={t("resources.networks.row.select", "Select {{name}}", { name: n.name })} />
                            </Cell>
                          );
                        case "name":
                          return (
                            <Cell textValue={n.name}>
                              <span className="cell-primary">
                                <Link
                                  className="cell-title cell-link mono"
                                  href={`/networks/${encodeURIComponent(n.name)}`}
                                  translate="no"
                                  aria-label={t("resources.networks.row.view", "View details for {{name}}", { name: n.name })}
                                >
                                  <span title={n.name}>{n.name}</span>
                                </Link>
                                <OriginSub origin={networkOrigin(n, containers.data ?? [])} noun="network" />
                              </span>
                            </Cell>
                          );
                        case "driver":
                          return <Cell>{n.driver && n.driver !== "null" ? n.driver : <span className="subtle">—</span>}</Cell>;
                        case "flags":
                          return (
                            <Cell>
                              {networkAccess(n, t)}
                              {n.ipv6 ? " · IPv6" : ""}
                            </Cell>
                          );
                        case "id":
                          return (
                            <Cell textValue={n.id}>
                              <IdCode id={n.id} />
                            </Cell>
                          );
                        case "created":
                          return (
                            <Cell textValue={formatDateTime(n.createdAt)}>
                              <span className="muted num">{formatRelative(n.createdAt)}</span>
                            </Cell>
                          );
                        default: {
                          const target = originTarget(networkOrigin(n, containers.data ?? []), t);
                          return (
                            <Cell>
                              <span className="cell-actions">
                                <ActionMenu
                                  label={t("resources.networks.row.actions", "Actions for {{name}}", { name: n.name })}
                                  actions={[
                                    ...(target ? [{ id: "origin", label: target.label, icon: target.icon }] : []),
                                    { id: "copy", label: t("resources.networks.menu.copyName", "Copy Name"), icon: Copy },
                                    {
                                      id: "remove",
                                      label: t("resources.networks.menu.remove", "Remove…"),
                                      icon: Trash,
                                      danger: true,
                                      separatorBefore: true,
                                      disabled: n.builtin,
                                      hint: n.builtin ? t("resources.networks.builtIn", "Built-in") : undefined,
                                    },
                                  ]}
                                  onAction={async (id) => {
                                    if (id === "origin" && target) {
                                      navigate(target.href);
                                      return;
                                    }
                                    if (id === "copy") {
                                      await navigator.clipboard.writeText(n.name);
                                      notify({ tone: "ok", title: t("resources.networks.copied", "Copied network name") }, "info");
                                      return;
                                    }
                                    const ok = await confirm({
                                      title: t("resources.networks.remove.title", "Remove network {{name}}?", { name: n.name }),
                                      body: n.cluster
                                        ? clusterWarning("network", t)
                                        : t("resources.networks.remove.body", "Containers connected to it must be disconnected or removed first."),
                                      confirmLabel: t("resources.networks.remove.confirm", "Remove Network"),
                                    });
                                    if (ok) remove.mutate({ id: n.name, name: n.name });
                                  }}
                                  trigger={
                                    <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={t("resources.networks.row.more", "More actions for {{name}}", { name: n.name })}>
                                      <Ellipsis size={16} aria-hidden="true" />
                                    </AriaButton>
                                  }
                                />
                              </span>
                            </Cell>
                          );
                        }
                      }
                    }}
                  </Row>
                )}
              </TableBody>
            </Table>
          </TableFrame>
          )}
        </ListStates>
      </div>

      <SelectionBar count={selection.count} noun="network" onClear={selection.clear}>
        <Button size="sm" icon={Trash} isPending={bulkPending} isDisabled={bulkPending} onPress={() => void bulkRemove()}>
          {t("resources.networks.bulkRemove.label", "Remove…")}
        </Button>
      </SelectionBar>

      <TraceDialog isOpen={params.has("trace")} onClose={() => setParams((p) => (p.delete("trace"), p), { replace: true })} />

      <NetworkCreateDialog isOpen={params.has("create")} onClose={() => setParams((p) => (p.delete("create"), p), { replace: true })} />
    </div>
  );
}
