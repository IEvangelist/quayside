import { Copy, Download, Ellipsis, Eraser, FolderInput, Hammer, RefreshCw, Trash } from "lucide-react";
import { useMemo, useState } from "react";
import { Button as AriaButton, Cell, Link, Row, Table, TableBody, TableHeader } from "react-aria-components";
import { ContainerArt } from "../components/art";
import { ListStates } from "../components/ListStates";
import { IdCode } from "../components/status";
import { RunDialog } from "../components/RunDialog";
import { importMenu, useImageActions } from "../components/ImageActions";
import { ActionMenu, Button, ButtonGroup, EmptyState, IconButton, PlayIcon, SearchFilter, Segmented } from "../components/ui";
import { api, engineCli, type EngineErrorPayload, type Image } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind, useEngine } from "../lib/engine";
import { formatBytes, formatDateTime, formatRelative, pluralize } from "../lib/format";
import { matches, SelectCheckbox, SortableColumn, sortBy, useListState, useSelection, TableFrame } from "../lib/list";
import { SelectionBar } from "../components/SelectionBar";
import { useQueryClient } from "@tanstack/react-query";
import { save as saveDialog } from "@tauri-apps/plugin-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { useImages, usePrune, useRemove } from "../lib/queries";
import { imageReference } from "../lib/compare";
import { PinMark, pinMenuItem, usePinAction } from "../components/Pins";
import { useNavigate } from "react-router";
import { useUi } from "../lib/ui";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";
import { PageHeading } from "../components/PageHeading";

const IMAGE_COLUMNS: (ColumnSpec & { id: string; label: string; className: string })[] = [
  { id: "select", label: "Select", className: "col-select", fixed: true },
  { id: "name", label: "Image", className: "", min: 140, max: 360, grow: 1 },
  { id: "tag", label: "Tag", className: "col-tag", min: 72, max: 200, keep: true },
  { id: "id", label: "ID", className: "col-id", min: 96, hide: 4 },
  { id: "size", label: "Size", className: "col-size", min: 72, keep: true },
  { id: "created", label: "Created", className: "col-created", min: 96, hide: 3, keep: true },
  { id: "used", label: "In Use", className: "col-size", min: 72, hide: 2 },
  { id: "actions", label: "Actions", className: "col-actions", fixed: true },
];

const reference = imageReference;
/** One row per tag: the engine lists each tag of an image separately under the same ID. */
export const imageKey = (i: Image) => `${i.id}|${reference(i) ?? ""}`;
const displayName = (i: Image) => {
  const short = i.id.replace(/^sha256:/, "").slice(0, 12);
  return reference(i) ?? (i.repository ? `${i.repository} (untagged ${short})` : `Untagged ${short}`);
};

type ColumnId = "select" | "name" | "tag" | "id" | "size" | "created" | "used" | "actions";

/** Splits a registry host (ghcr.io/, localhost:5000/) off a repository so the name scans first. */
export function splitRegistry(repository: string): [string, string] {
  const slash = repository.indexOf("/");
  const first = slash > 0 ? repository.slice(0, slash) : "";
  return first && (first.includes(".") || first.includes(":") || first === "localhost") ? [`${first}/`, repository.slice(slash + 1)] : ["", repository];
}

export function ImagesPage() {
  const { data, isPending, error, refetch, isRefetching } = useImages();
  const engine = useActiveKind();
  const { activeInfo } = useEngine();
  const { openPull, confirm, openBuild } = useUi();
  const { pull, notify } = useActivity();
  const remove = useRemove("image");
  const togglePin = usePinAction();
  const navigate = useNavigate();
  const imageActions = useImageActions();
  const queryClient = useQueryClient();
  const selection = useSelection((data ?? []).map(imageKey));
  const [bulkPending, setBulkPending] = useState<string | null>(null);
  const { runTask } = useActivity();
  const { setActivityOpen } = useUi();

  const chosen = () => (data ?? []).filter((i) => selection.selected.has(imageKey(i)));

  const bulkRemove = async () => {
    const targets = chosen().filter((i) => !i.pin);
    const pinned = chosen().length - targets.length;
    const kept = pinned ? ` ${pluralize(pinned, "pinned image")} ${pinned === 1 ? "stays" : "stay"}.` : "";
    if (targets.length === 0) {
      notify({ tone: "warn", title: "Pinned images can't be removed", description: "Unpin them first." }, "info");
      return;
    }
    const inUse = targets.filter((i) => (i.containers ?? 0) > 0);
    const names = targets.slice(0, 4).map(displayName).join(", ") + (targets.length > 4 ? `, and ${targets.length - 4} more` : "");
    const ok = await confirm({
      title: `Remove ${pluralize(targets.length, "image")}?`,
      body: `${names}.${inUse.length ? ` ${pluralize(inUse.length, "image")} still in use will be refused by the engine.` : ""}${kept} You can pull them again later.`,
      confirmLabel: `Remove ${pluralize(targets.length, "Image")}`,
    });
    if (!ok) return;
    setBulkPending("remove");
    const results = await Promise.allSettled(targets.map((i) => api.remove(engine, "image", reference(i) ?? i.id)));
    setBulkPending(null);
    void queryClient.invalidateQueries({ queryKey: [engine, "images"] });
    const failed = results.flatMap((r, n) => (r.status === "rejected" ? [`${displayName(targets[n])}: ${(r.reason as EngineErrorPayload).message}`] : []));
    if (failed.length === 0) {
      notify({ tone: "ok", title: `Removed ${pluralize(targets.length, "image")}` }, "success");
      selection.clear();
    } else notify({ tone: "danger", title: `Removed ${targets.length - failed.length} of ${pluralize(targets.length, "image")}`, description: failed.join("\n") }, "failure");
  };

  const bulkSave = async () => {
    const refs = chosen().map((i) => reference(i)).filter((r): r is string => !!r);
    if (refs.length === 0) return;
    const path = await saveDialog({ title: `Save ${pluralize(refs.length, "image")}`, defaultPath: "images.tar", filters: [{ name: "Image archive", extensions: ["tar"] }] });
    if (!path) return;
    runTask(engine, `Save ${pluralize(refs.length, "image")}`, { op: "save", references: refs, path }, { title: `Saved ${pluralize(refs.length, "image")}`, action: { label: "Show in Folder", run: () => void revealItemInDir(path) } });
    setActivityOpen(true);
  };  const pruneDangling = usePrune("danglingImages");
  const pruneUnused = usePrune("unusedImages");
  const list = useListState<ColumnId>({ sort: "name" });
  const [now] = useState(() => Date.now());
  const [runImage, setRunImage] = useState<string | null>(null);

  const all = data ?? [];
  const totalSize = all.reduce((sum, i) => sum + (i.sizeBytes ?? 0), 0);
  const dangling = all.filter((i) => !i.repository).length;

  const visible = useMemo(() => {
    const filtered = all.filter(
      (i) =>
        (list.filter === "all" || (list.filter === "used" ? (i.containers ?? 0) > 0 : (i.containers ?? 0) === 0)) &&
        matches(list.query, i.repository, i.tag, i.id),
    );
    return sortBy(filtered, list.sort, {
      name: (i) => i.repository ?? "\uffff",
      tag: (i) => i.tag,
      id: (i) => i.id,
      size: (i) => i.sizeBytes,
      created: (i) => i.createdAt,
      used: (i) => i.containers,
    });
  }, [all, list.filter, list.query, list.sort]);

  const menuFor = (i: Image) => [
    { id: "run", label: "Run…", icon: PlayIcon },
    { id: "pull", label: "Pull Again", icon: RefreshCw, disabled: !reference(i), hint: reference(i) ? undefined : "Untagged" },
    { id: "copy", label: reference(i) ? "Copy Reference" : "Copy ID", icon: Copy },
    ...imageActions.menuFor(reference(i)).map((a, n) => (n === 0 ? { ...a, separatorBefore: true } : a)),
    { ...pinMenuItem(i), separatorBefore: true },
    {
      id: "remove",
      label: "Remove…",
      icon: Trash,
      danger: true,
      disabled: !!i.pin || (i.containers ?? 0) > 0,
      hint: i.pin ? "Pinned" : (i.containers ?? 0) > 0 ? "In use" : undefined,
    },
  ];

  const onAction = async (i: Image, id: string) => {
    if (imageActions.handle(id, reference(i))) return;
    if (id === "run") setRunImage(reference(i) ?? i.id);
    if (id === "pin") await togglePin(i);
    if (id === "pull" && reference(i)) pull(engine, reference(i)!);
    if (id === "copy") {
      await navigator.clipboard.writeText(reference(i) ?? i.id);
      notify({ tone: "ok", title: `Copied ${reference(i) ? "reference" : "ID"}` }, "info");
    }
    if (id === "remove") {
      const ok = await confirm({
        title: `Remove ${displayName(i)}?`,
        body: `The image is deleted from ${activeInfo?.displayName}. You can pull it again later if it's still published to its registry.`,
        confirmLabel: "Remove Image",
      });
      if (ok) remove.mutate({ id: reference(i) ?? i.id, name: displayName(i) });
    }
  };

  const cleanUp = async (kind: "dangling" | "unused") => {
    const ok = await confirm(
      kind === "dangling"
        ? {
            title: `Remove ${pluralize(dangling, "untagged image")}?`,
            body: "Images with no name or tag are deleted. Tagged images and anything a container uses are kept.",
            confirmLabel: "Remove Untagged Images",
          }
        : {
            title: "Remove every unused image?",
            body: "Every image that no container uses is deleted, including tagged ones. Pinned images stay. You'll need to pull the others again to use them.",
            confirmLabel: "Remove Unused Images",
          },
    );
    if (ok) (kind === "dangling" ? pruneDangling : pruneUnused).mutate();
  };

  const layout = useColumnLayout("images", IMAGE_COLUMNS, visible);
  const columns = layout.columns;
  return (
    <div className="page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading>Images</PageHeading>
          {data && (
            <span className="page-meta">
              {pluralize(all.length, "image")} · {formatBytes(totalSize)}
            </span>
          )}
        </div>
        <div className="header-actions">
          <ActionMenu
            label="Clean up images"
            actions={[
              { id: "dangling", label: "Remove Untagged Images…", disabled: dangling === 0 },
              { id: "unused", label: "Remove Unused Images…", danger: true },
            ]}
            onAction={(id) => void cleanUp(id as "dangling" | "unused")}
            trigger={
              <AriaButton className="btn btn-quiet" isDisabled={all.length === 0}>
                <Eraser size={16} aria-hidden="true" />
                <span className="btn-label">Clean Up</span>
              </AriaButton>
            }
          />
          <ButtonGroup label="Get images">
            <ActionMenu
              label="Import images"
              actions={importMenu}
              onAction={(id) => void (id === "load" ? imageActions.load() : imageActions.importFilesystem())}
              trigger={
                <AriaButton className="btn">
                  <FolderInput size={16} aria-hidden="true" />
                  <span className="btn-label">Import</span>
                </AriaButton>
              }
            />
            <Button icon={Hammer} onPress={() => openBuild()}>
              Build…
            </Button>
          </ButtonGroup>
          <Button variant="primary" icon={Download} onPress={() => openPull()}>
            Pull Image
          </Button>
        </div>
      </header>

      {all.length > 0 && (
        <div className="toolbar" role="search">
          <SearchFilter label="Filter images" value={list.query} onChange={list.setQuery} placeholder="Filter by name, tag or ID…" />
          <Segmented
            label="Show"
            value={list.filter as "all" | "used" | "unused"}
            onChange={list.setFilter}
            options={[
              { id: "all", label: "All" },
              { id: "used", label: "In Use" },
              { id: "unused", label: "Unused" },
            ]}
          />
        </div>
      )}

      <div ref={layout.ref} style={{ minWidth: 0 }}>
        <ListStates
          noun="images"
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
              title="No images yet"
              actions={
                <Button variant="primary" icon={Download} onPress={() => openPull()}>
                  Pull Image
                </Button>
              }
            >
              Pull an image from Docker Hub or any registry, or build one with{" "}
              <span className="mono">{engineCli[activeInfo?.kind ?? "wslc"]} build</span>.
            </EmptyState>
          }
        >
          <TableFrame {...layout.containerProps}>
            <Table
              aria-label="Images"
              className="table"
              sortDescriptor={list.sort}
              onSortChange={list.setSort}
              {...selection.tableProps(visible.map(imageKey))}
              onRowAction={(key) => {
                const i = all.find((x) => imageKey(x) === key);
                if (i) navigate(`/images/${encodeURIComponent(reference(i) ?? i.id)}`);
              }}
            >
              <TableHeader columns={columns} dependencies={[layout.columnProps]}>
                {(col) =>
                  col.id === "select" ? (
                    <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className}>
                      <SelectCheckbox label="Select all images" />
                    </SortableColumn>
                  ) : (
                  <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className} allowsSorting={col.id !== "actions"} isRowHeader={col.id === "name"}>
                    {col.id === "actions" ? <span className="visually-hidden">{col.label}</span> : col.label}
                  </SortableColumn>
                  )
                }
              </TableHeader>
              <TableBody items={visible} dependencies={[columns]}>
                {(i) => (
                  <Row id={imageKey(i)} columns={columns} className="react-aria-Row row-enter">
                    {(col) => {
                      switch (col.id) {
                        case "select":
                          return (
                            <Cell>
                              <SelectCheckbox label={`Select ${displayName(i)}`} />
                            </Cell>
                          );
                        case "name":
                          return (
                            <Cell textValue={displayName(i)}>
                              <span className="image-name-cell">
                              <Link
                                className={i.repository ? "cell-title cell-link image-name" : "cell-title cell-link subtle"}
                                href={`/images/${encodeURIComponent(reference(i) ?? i.id)}`}
                                translate="no"
                                aria-label={`View details for ${displayName(i)}`}
                              >
                                {i.repository ? (
                                  <span title={displayName(i)}>
                                    <span className="image-registry">{splitRegistry(i.repository)[0]}</span>
                                    {splitRegistry(i.repository)[1]}
                                  </span>
                                ) : (
                                  "Untagged"
                                )}
                              </Link>
                              <PinMark image={i} />
                              </span>
                            </Cell>
                          );
                        case "tag":
                          return (
                            <Cell textValue={i.tag ?? "none"}>
                              {i.tag ? (
                                <span className="tag-chip mono" translate="no" title={i.tag}>
                                  {i.tag}
                                </span>
                              ) : (
                                <span className="subtle">—</span>
                              )}
                            </Cell>
                          );
                        case "id":
                          return (
                            <Cell textValue={i.id}>
                              <IdCode id={i.id} />
                            </Cell>
                          );
                        case "size":
                          return <Cell className="react-aria-Cell num">{formatBytes(i.sizeBytes)}</Cell>;
                        case "created":
                          return (
                            <Cell textValue={formatDateTime(i.createdAt) || "Unknown"}>
                              <span className="muted num" title={formatDateTime(i.createdAt) || "Unknown"}>
                                {formatRelative(i.createdAt, now)}
                              </span>
                            </Cell>
                          );
                        case "used":
                          return (
                            <Cell className="react-aria-Cell num">
                              {(i.containers ?? 0) > 0 ? pluralize(i.containers ?? 0, "container") : <span className="subtle">Unused</span>}
                            </Cell>
                          );
                        default:
                          return (
                            <Cell>
                              <span className="cell-actions">
                                <IconButton size="sm" label={`Run ${displayName(i)}`} tooltip="Run" icon={PlayIcon} onPress={() => setRunImage(reference(i) ?? i.id)} />
                                <ActionMenu
                                  label={`Actions for ${displayName(i)}`}
                                  actions={menuFor(i)}
                                  onAction={(id) => void onAction(i, id)}
                                  trigger={
                                    <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={`More actions for ${displayName(i)}`}>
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
      <SelectionBar count={selection.count} noun="image" onClear={selection.clear}>
        <Button size="sm" icon={Download} isDisabled={!!bulkPending || chosen().every((i) => !reference(i))} onPress={() => void bulkSave()}>
          Save to File…
        </Button>
        <Button size="sm" icon={Trash} isPending={bulkPending === "remove"} isDisabled={!!bulkPending} onPress={() => void bulkRemove()}>
          Remove…
        </Button>
      </SelectionBar>
      <RunDialog image={runImage} onClose={() => setRunImage(null)} />
      {imageActions.dialogs}
    </div>
  );
}
