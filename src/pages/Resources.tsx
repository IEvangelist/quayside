import { Check, Copy, Ellipsis, Eraser, Plus, Route, Trash } from "lucide-react";
import { useMemo, useState } from "react";
import { Button as AriaButton, Cell, Checkbox, FieldError, Input, Label, Link, Row, Table, TableBody, TableHeader, Text, TextField } from "react-aria-components";
import { useNavigate, useSearchParams } from "react-router";
import { ContainerArt } from "../components/art";
import { ListStates } from "../components/ListStates";
import { IdCode } from "../components/status";
import { ActionMenu, Button, EmptyState, FormDialog, SearchFilter, Segmented } from "../components/ui";
import { NetworkMap } from "../components/Graphs";
import { TraceDialog } from "../components/NetDiag";
import type { Network } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind, useEngine } from "../lib/engine";
import { formatDateTime, formatRelative, pluralize } from "../lib/format";
import { matches, SelectCheckbox, SortableColumn, sortBy, useListState, useSelection, TableFrame } from "../lib/list";
import { SelectionBar } from "../components/SelectionBar";
import { api, type EngineErrorPayload } from "../lib/api";
import { useQueryClient } from "@tanstack/react-query";
import { useContainers, useCreateNetwork, useCreateVolume, useNetworks, usePrune, useRemove, useVolumes } from "../lib/queries";
import { useUi } from "../lib/ui";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";
import { PageHeading } from "../components/PageHeading";

const VOLUME_COLUMNS: (ColumnSpec & { id: string; label: string; className: string })[] = [
  { id: "select", label: "Select", className: "col-select", fixed: true },
  { id: "name", label: "Name", className: "", min: 140, max: 360, grow: 1 },
  { id: "driver", label: "Driver", className: "col-driver", min: 72, hide: 2 },
  { id: "mountpoint", label: "Mount Point", className: "", min: 140, max: 420, grow: 1, hide: 3 },
  { id: "created", label: "Created", className: "col-created", min: 96, hide: 4, keep: true },
  { id: "actions", label: "Actions", className: "col-actions", fixed: true },
];

const NETWORK_COLUMNS: (ColumnSpec & { id: string; label: string; className: string })[] = [
  { id: "name", label: "Name", className: "", min: 140, max: 320, grow: 1 },
  { id: "driver", label: "Driver", className: "col-driver", min: 72, hide: 2 },
  { id: "flags", label: "Access", className: "col-flags", min: 96, max: 220, hide: 3 },
  { id: "id", label: "ID", className: "col-id", min: 96, hide: 4 },
  { id: "created", label: "Created", className: "col-created", min: 96, hide: 5, keep: true },
  { id: "actions", label: "Actions", className: "col-actions", fixed: true },
];

const namePattern = /^[a-zA-Z0-9][a-zA-Z0-9_.-]*$/;

function networkAccess(n: Network): string {
  if (n.driver === "null" || n.driver === "none" || n.name === "none") return "No network";
  if (n.driver === "host") return "Host network";
  return n.internal ? "Internal only" : "Internet access";
}
function validateName(value: string, noun: string): string | null {
  const v = value.trim();
  if (!v) return `Enter a ${noun} name.`;
  if (!namePattern.test(v)) return "Start with a letter or number, then use letters, numbers, _ . or - only.";
  if (v.length > 128) return "Use 128 characters or fewer.";
  return null;
}

function NameField({ noun, value, onChange, error, description }: { noun: string; value: string; onChange: (v: string) => void; error: string | null; description: string }) {
  return (
    <TextField className="field" value={value} onChange={onChange} isInvalid={!!error} autoFocus name={`${noun}-name`}>
      <Label className="field-label">Name</Label>
      <Input className="input mono" spellCheck={false} autoComplete="off" placeholder={noun === "volume" ? "app-data…" : "backend…"} />
      <Text slot="description" className="field-description">
        {description}
      </Text>
      <FieldError className="field-error">{error}</FieldError>
    </TextField>
  );
}

export function VolumesPage() {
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

  const bulkRemove = async () => {
    const targets = all.filter((v) => selection.selected.has(v.name)).map((v) => v.name);
    const names = targets.slice(0, 4).join(", ") + (targets.length > 4 ? `, and ${targets.length - 4} more` : "");
    const ok = await confirm({
      title: `Delete ${pluralize(targets.length, "volume")}?`,
      body: `${names}. All data in these volumes is permanently deleted. This can't be undone. Volumes in use by a container can't be deleted.`,
      confirmLabel: `Delete ${pluralize(targets.length, "Volume")}`,
    });
    if (!ok) return;
    setBulkPending(true);
    const results = await Promise.allSettled(targets.map((name) => api.remove(engine, "volume", name)));
    setBulkPending(false);
    void queryClient.invalidateQueries({ queryKey: [engine, "volumes"] });
    const failed = results.flatMap((r, n) => (r.status === "rejected" ? [`${targets[n]}: ${(r.reason as EngineErrorPayload).message}`] : []));
    if (failed.length === 0) {
      notify({ tone: "ok", title: `Deleted ${pluralize(targets.length, "volume")}` }, "success");
      selection.clear();
    } else notify({ tone: "danger", title: `Deleted ${targets.length - failed.length} of ${pluralize(targets.length, "volume")}`, description: failed.join("\n") }, "failure");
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

  const volumeColumns = useMemo(() => VOLUME_COLUMNS.filter((c) => c.id !== "created" || hasCreated), [hasCreated]);
  const layout = useColumnLayout("volumes", volumeColumns, visible);
  const columns = layout.columns;
  return (
    <div className="page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading>Volumes</PageHeading>
          {data && <span className="page-meta">{pluralize(all.length, "volume")}</span>}
        </div>
        <div className="header-actions">
          <Button
            variant="quiet"
            icon={Eraser}
            isDisabled={all.length === 0}
            isPending={prune.isPending}
            onPress={async () => {
              const ok = await confirm({
                title: "Remove unused volumes?",
                body: "Volumes that no container uses are deleted with all of their data. This can't be undone.",
                confirmLabel: "Delete Unused Volumes",
              });
              if (ok) prune.mutate();
            }}
          >
            Remove Unused
          </Button>
          <Button variant="primary" icon={Plus} onPress={openCreate}>
            Create Volume
          </Button>
        </div>
      </header>

      {all.length > 0 && (
        <div className="toolbar" role="search">
          <SearchFilter label="Filter volumes" value={list.query} onChange={list.setQuery} placeholder="Filter by name or driver…" />
        </div>
      )}

      <div ref={layout.ref} style={{ minWidth: 0 }}>
        <ListStates
          noun="volumes"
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
              title="No volumes yet"
              actions={
                <Button variant="primary" icon={Plus} onPress={openCreate}>
                  Create Volume
                </Button>
              }
            >
              Volumes keep data safe when containers are removed or recreated. Mount one with{" "}
              <span className="mono">-v name:/path</span>.
            </EmptyState>
          }
        >
          <TableFrame {...layout.containerProps}>
            <Table
              aria-label="Volumes"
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
                      <SelectCheckbox label="Select all volumes" />
                    </SortableColumn>
                  ) : (
                    <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className} allowsSorting={col.id !== "actions"} isRowHeader={col.id === "name"}>
                      {col.id === "actions" ? <span className="visually-hidden">{col.label}</span> : col.label}
                    </SortableColumn>
                  )
                }
              </TableHeader>
              <TableBody items={visible.map((v) => ({ ...v, id: v.name }))} dependencies={[columns]}>
                {(v) => (
                  <Row id={v.name} columns={columns} className="react-aria-Row row-enter">
                    {(col) => {
                      switch (col.id) {
                        case "select":
                          return (
                            <Cell>
                              <SelectCheckbox label={`Select ${v.name}`} />
                            </Cell>
                          );
                        case "name":
                          return (
                            <Cell textValue={v.name}>
                              <Link className="cell-title cell-link mono" href={`/volumes/${encodeURIComponent(v.name)}`} translate="no" aria-label={`View details for ${v.name}`}>
                                <span title={v.name}>{v.name}</span>
                              </Link>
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
                        default:
                          return (
                            <Cell>
                              <span className="cell-actions">
                                <ActionMenu
                                  label={`Actions for ${v.name}`}
                                  actions={[
                                    { id: "copy", label: "Copy Name", icon: Copy },
                                    { id: "remove", label: "Delete…", icon: Trash, danger: true, separatorBefore: true },
                                  ]}
                                  onAction={async (id) => {
                                    if (id === "copy") {
                                      await navigator.clipboard.writeText(v.name);
                                      notify({ tone: "ok", title: "Copied volume name" }, "info");
                                      return;
                                    }
                                    const ok = await confirm({
                                      title: `Delete volume ${v.name}?`,
                                      body: "All data in this volume is permanently deleted. This can't be undone. Volumes in use by a container can't be deleted.",
                                      confirmLabel: "Delete Volume",
                                    });
                                    if (ok) remove.mutate({ id: v.name, name: v.name });
                                  }}
                                  trigger={
                                    <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={`More actions for ${v.name}`}>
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

      <SelectionBar count={selection.count} noun="volume" onClear={selection.clear}>
        <Button size="sm" icon={Trash} isPending={bulkPending} isDisabled={bulkPending} onPress={() => void bulkRemove()}>
          Delete…
        </Button>
      </SelectionBar>

      <FormDialog
        isOpen={creating}
        onOpenChange={setCreating}
        title="Create a Volume"
        submitLabel="Create Volume"
        isPending={create.isPending}
        onSubmit={async () => {
          const problem = validateName(name, "volume");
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
          description={`Stored by ${activeInfo?.displayName ?? "the engine"}. Mount it in a container with -v ${name.trim() || "name"}:/path.`}
        />
      </FormDialog>
    </div>
  );
}

export function NetworksPage() {
  const navigate = useNavigate();
  const [params, setParams] = useSearchParams();
  const view = params.get("view") === "list" ? "list" : "map";
  const containers = useContainers();
  const { data, isPending, error, refetch, isRefetching } = useNetworks();
  const { confirm } = useUi();
  const { notify } = useActivity();
  const remove = useRemove("network");
  const create = useCreateNetwork();
  const prune = usePrune("networks");
  const list = useListState<"name" | "driver" | "id" | "created">({ sort: "name" });
  const [creating, setCreating] = useState(false);
  const [name, setName] = useState("");
  const [internal, setInternal] = useState(false);
  const [nameError, setNameError] = useState<string | null>(null);
  const all = data ?? [];
  const custom = all.filter((n) => !n.builtin).length;

  const visible = useMemo(
    () =>
      sortBy(
        all.filter((n) => matches(list.query, n.name, n.driver, n.id)),
        list.sort,
        { name: (n) => `${n.builtin ? 1 : 0}-${n.name}`, driver: (n) => n.driver, id: (n) => n.id, created: (n) => n.createdAt },
      ),
    [all, list.query, list.sort],
  );

  const openCreate = () => {
    setName("");
    setInternal(false);
    setNameError(null);
    setCreating(true);
  };

  const layout = useColumnLayout("networks", NETWORK_COLUMNS, visible);
  const columns = layout.columns;
  return (
    <div className="page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading>Networks</PageHeading>
          {data && (
            <span className="page-meta">
              {pluralize(all.length, "network")} · {custom} custom
            </span>
          )}
        </div>
        <div className="header-actions">
          <Button
            variant="quiet"
            icon={Eraser}
            isDisabled={custom === 0}
            isPending={prune.isPending}
            onPress={async () => {
              const ok = await confirm({
                title: "Remove unused networks?",
                body: "Custom networks that no container is connected to are removed. Built-in networks are kept.",
                confirmLabel: "Remove Unused Networks",
              });
              if (ok) prune.mutate();
            }}
          >
            Remove Unused
          </Button>
          <Button icon={Route} isDisabled={!containers.data?.some((c) => c.state === "running")} onPress={() => setParams((p) => (p.set("trace", "1"), p), { replace: true })}>
            Trace a Request…
          </Button>
          <Button variant="primary" icon={Plus} onPress={openCreate}>
            Create Network
          </Button>
        </div>
      </header>

      {all.length > 0 && (
        <div className="toolbar" role="search">
          <SearchFilter label="Filter networks" value={list.query} onChange={list.setQuery} placeholder="Filter by name, driver or ID…" />
          <Segmented<"list" | "map">
            label="View"
            value={view}
            onChange={(v) => setParams((p) => (v === "list" ? p.set("view", "list") : p.delete("view"), p), { replace: true })}
            options={[
              { id: "map", label: "Map" },
              { id: "list", label: "List" },
            ]}
          />
        </div>
      )}

      <div ref={layout.ref} className={view === "map" ? "graph-host" : undefined} style={{ minWidth: 0 }}>
        <ListStates
          noun="networks"
          isPending={isPending}
          error={error}
          refetch={() => void refetch()}
          isRefetching={isRefetching}
          total={all.length}
          shown={visible.length}
          onClearFilters={list.clear}
          query={list.query}
          empty={<EmptyState title="No networks">The engine didn't report any networks, not even its built-in ones. Check the engine's status.</EmptyState>}
        >
          {view === "map" ? (
            <NetworkMap networks={visible} containers={containers.data ?? []} />
          ) : (
          <TableFrame {...layout.containerProps}>
            <Table
              aria-label="Networks"
              className="table"
              sortDescriptor={list.sort}
              onSortChange={list.setSort}
              onRowAction={(key) => {
                const n = all.find((x) => x.id === key || x.name === key);
                if (n) navigate(`/networks/${encodeURIComponent(n.name)}`);
              }}
            >
              <TableHeader columns={columns} dependencies={[layout.columnProps]}>
                {(col) => (
                  <SortableColumn
                    id={col.id} {...layout.columnProps(col.id)}
                    className={col.className}
                    allowsSorting={col.id !== "actions" && col.id !== "flags"}
                    isRowHeader={col.id === "name"}
                  >
                    {col.id === "actions" ? <span className="visually-hidden">{col.label}</span> : col.label}
                  </SortableColumn>
                )}
              </TableHeader>
              <TableBody items={visible.map((n) => ({ ...n, key: n.id || n.name }))} dependencies={[columns]}>
                {(n) => (
                  <Row id={n.key} columns={columns} className="react-aria-Row row-enter">
                    {(col) => {
                      switch (col.id) {
                        case "name":
                          return (
                            <Cell textValue={n.name}>
                              <span className="cell-primary">
                                <Link className="cell-title cell-link mono" href={`/networks/${encodeURIComponent(n.name)}`} translate="no" aria-label={`View details for ${n.name}`}>
                                  <span title={n.name}>{n.name}</span>
                                </Link>
                                {n.builtin && <span className="cell-sub">Built-in</span>}
                              </span>
                            </Cell>
                          );
                        case "driver":
                          return <Cell>{n.driver && n.driver !== "null" ? n.driver : <span className="subtle">—</span>}</Cell>;
                        case "flags":
                          return (
                            <Cell>
                              {networkAccess(n)}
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
                        default:
                          return (
                            <Cell>
                              <span className="cell-actions">
                                <ActionMenu
                                  label={`Actions for ${n.name}`}
                                  actions={[
                                    { id: "copy", label: "Copy Name", icon: Copy },
                                    {
                                      id: "remove",
                                      label: "Remove…",
                                      icon: Trash,
                                      danger: true,
                                      separatorBefore: true,
                                      disabled: n.builtin,
                                      hint: n.builtin ? "Built-in" : undefined,
                                    },
                                  ]}
                                  onAction={async (id) => {
                                    if (id === "copy") {
                                      await navigator.clipboard.writeText(n.name);
                                      notify({ tone: "ok", title: "Copied network name" }, "info");
                                      return;
                                    }
                                    const ok = await confirm({
                                      title: `Remove network ${n.name}?`,
                                      body: "Containers connected to it must be disconnected or removed first.",
                                      confirmLabel: "Remove Network",
                                    });
                                    if (ok) remove.mutate({ id: n.name, name: n.name });
                                  }}
                                  trigger={
                                    <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={`More actions for ${n.name}`}>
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
          )}
        </ListStates>
      </div>

      <TraceDialog isOpen={params.has("trace")} onClose={() => setParams((p) => (p.delete("trace"), p), { replace: true })} />

      <FormDialog
        isOpen={creating}
        onOpenChange={setCreating}
        title="Create a Network"
        submitLabel="Create Network"
        isPending={create.isPending}
        onSubmit={async () => {
          const problem = validateName(name, "network");
          setNameError(problem);
          if (problem) return false;
          try {
            await create.mutateAsync({ name: name.trim(), internal });
            return true;
          } catch {
            return false;
          }
        }}
      >
        <NameField
          noun="network"
          value={name}
          onChange={(v) => {
            setName(v);
            if (nameError) setNameError(null);
          }}
          error={nameError}
          description="A bridge network. Containers on it can reach each other by name."
        />
        <Checkbox className="checkbox" isSelected={internal} onChange={setInternal}>
          {({ isSelected }) => (
            <>
              <span className="checkbox-box" aria-hidden="true">
                {isSelected && <Check size={12} strokeWidth={3} />}
              </span>
              <span>
                Internal only
                <span className="field-description" style={{ display: "block" }}>
                  Containers on this network can't reach the internet or your PC.
                </span>
              </span>
            </>
          )}
        </Checkbox>
      </FormDialog>
    </div>
  );
}
