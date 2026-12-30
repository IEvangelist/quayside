import { CircleArrowUp, Copy, Download, Ellipsis, Eraser, FolderInput, Hammer, RefreshCw, Trash } from "lucide-react";
import { useMemo, useState } from "react";
import { Button as AriaButton, Cell, Link, Row, Table, TableBody, TableHeader } from "react-aria-components";
import { ContainerArt } from "../components/art";
import { ListStates } from "../components/ListStates";
import { IdCode, Lamp } from "../components/status";
import { RunDialog } from "../components/RunDialog";
import { importMenu, useImageActions } from "../components/ImageActions";
import { ActionMenu, Button, ButtonGroup, EmptyState, IconButton, PlayIcon, SearchFilter, Segmented } from "../components/ui";
import { RefreshButton } from "../components/RefreshButton";
import { api, engineCli, type EngineErrorPayload, type Image } from "../lib/api";
import { imageItems, inShownOrder } from "../lib/dialogs";
import { useActivity } from "../lib/activity";
import { useActiveKind, useEngine } from "../lib/engine";
import { formatBytes, formatDateTime, formatRelative } from "../lib/format";
import { matches, SelectCheckbox, SortableColumn, sortBy, useListState, useSelection, TableFrame } from "../lib/list";
import { SelectionBar } from "../components/SelectionBar";
import { useQueryClient } from "@tanstack/react-query";
import { save as saveDialog } from "@tauri-apps/plugin-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { containersQuery, useImages, usePrune, useRemove } from "../lib/queries";
import { imageReference } from "../lib/compare";
import { PinMark, pinMenuItem, usePinAction } from "../components/Pins";
import { useNavigate } from "react-router";
import { useUi } from "../lib/ui";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";
import { PageHeading } from "../components/PageHeading";
import { checkFor, hasUpdate, updateLamp, useImageUpdates, useUpdateActions, useUpdateCheck, type UpdateCheck } from "../lib/imageUpdates";
import { fitLamp, fitWord, useImagesOs, useWindowsHost } from "../lib/windowsContainers";
import { T, useT, type Translate } from "../lib/i18n";

type ImageColumn = ColumnSpec & { id: string; label: string; className: string };

function imageColumns(t: Translate): ImageColumn[] {
  return [
    { id: "select", label: t("images.columns.select", "Select"), className: "col-select", fixed: true },
    { id: "name", label: t("images.columns.image", "Image"), className: "", min: 140, max: 360, grow: 1 },
    { id: "tag", label: t("images.columns.tag", "Tag"), className: "col-tag", min: 72, max: 200, keep: true },
    { id: "id", label: t("images.columns.id", "ID"), className: "col-id", min: 96, hide: 4 },
    { id: "size", label: t("images.columns.size", "Size"), className: "col-size", min: 72, keep: true },
    { id: "created", label: t("images.columns.created", "Created"), className: "col-created", min: 96, hide: 3, keep: true },
    { id: "used", label: t("images.columns.used", "In Use"), className: "col-size", min: 72, hide: 2 },
    { id: "actions", label: t("images.columns.actions", "Actions"), className: "col-actions", fixed: true },
  ];
}

/** Once any image has been checked, the Updates column joins after Tag. */
const UPDATE_COLUMN: Omit<ImageColumn, "label"> = { id: "update", className: "col-update", min: 112, max: 240, hide: 1, keep: true };
const withUpdates = (columns: ImageColumn[], label: string): ImageColumn[] => [...columns.slice(0, 3), { ...UPDATE_COLUMN, label }, ...columns.slice(3)];
/** On Windows containers, whether each image's Windows build runs on this PC joins after Tag too. */
const FIT_COLUMN: Omit<ImageColumn, "label"> = { id: "fit", className: "col-update", min: 112, max: 200, hide: 1, keep: true };
const withFit = (columns: ImageColumn[], label: string) => [...columns.slice(0, 3), { ...FIT_COLUMN, label }, ...columns.slice(3)];

const reference = imageReference;
/** One row per tag: the engine lists each tag of an image separately under the same ID. */
export const imageKey = (i: Image) => `${i.id}|${reference(i) ?? ""}`;
const displayName = (i: Image, t: Translate) => {
  const short = i.id.replace(/^sha256:/, "").slice(0, 12);
  return reference(i) ?? (i.repository ? t("images.name.untaggedRepository", "{{repository}} (untagged {{id}})", { repository: i.repository, id: short }) : t("images.name.untagged", "Untagged {{id}}", { id: short }));
};

type ColumnId = "select" | "name" | "tag" | "fit" | "update" | "id" | "size" | "created" | "used" | "actions";

/** Sorts updates first, then tags that couldn't be checked, then the rest. */
const UPDATE_RANK: Record<UpdateCheck["status"], number> = { updateAvailable: 0, needsSignIn: 1, notFound: 1, error: 1, upToDate: 2, local: 3 };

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
  const updates = useImageUpdates();
  const { check: checkUpdates, progress: checkProgress, checking } = useUpdateCheck();
  const updateActions = useUpdateActions();
  const updateOf = (i: Image) => checkFor(updates.data, i);
  const showUpdates = checking || (updates.data?.checks.length ?? 0) > 0;
  // Windows containers: each image's Windows build, read once per image, and whether this PC has Hyper-V.
  const fits = useImagesOs(engine, useMemo(() => [...new Set((data ?? []).map((i) => i.id))], [data]));
  const hyperv = useWindowsHost(engine === "windows").data?.hyperv ?? false;
  const t = useT();

  const chosen = () => (data ?? []).filter((i) => selection.selected.has(imageKey(i)));

  const bulkUpdate = async () => {
    const targets = chosen().filter((i) => hasUpdate(updateOf(i)));
    if (targets.length === 0) return;
    const ok = await confirm({
      title: t("images.bulk.update.confirmTitle", { one: "Update {{count}} image?", other: "Update {{count}} images?" }, { count: targets.length }),
      body: t(
        "images.bulk.update.lead",
        "Quayside pulls each new image and keeps the previous one for 7 days so you can roll back. Containers keep running on the current image until you recreate them from each image's Updates tab.",
      ),
      items: targets.map((i) => ({ name: reference(i)! })),
      itemsLabel: t("images.bulk.update.items", "Images"),
      confirmLabel: t("images.bulk.update.confirmLabel", { one: "Update {{count}} Image", other: "Update {{count}} Images" }, { count: targets.length }),
      tone: "primary",
    });
    if (!ok) return;
    setBulkPending("update");
    setActivityOpen(true);
    for (const i of targets) await updateActions.update(reference(i)!, updateOf(i)?.latest ?? null, false, []);
    setBulkPending(null);
    selection.clear();
  };

  const bulkRemove = async () => {
    const picked = inShownOrder(chosen(), visible);
    // The containers list says which container uses an image; a press before it has loaded waits for it.
    const items = imageItems(
      picked.map((image) => ({ image, name: reference(image) ?? image.id })),
      await queryClient.ensureQueryData(containersQuery(engine)).catch(() => []),
      t,
    );
    const kept = new Set(items.filter((i) => i.skip).map((i) => i.name));
    const targets = picked.filter((i) => !kept.has(reference(i) ?? i.id));
    if (targets.length === 0) {
      notify(
        {
          tone: "warn",
          title: t("images.bulk.remove.noneRemovable.title", { one: "That image can't be removed", other: "None of those images can be removed" }, { count: picked.length }),
          description: t("images.bulk.remove.noneRemovable.description", "Pinned images stay, and so do images a container uses. Unpin them, or remove those containers, first."),
        },
        "info",
      );
      return;
    }
    const ok = await confirm({
      title: t("images.bulk.remove.confirmTitle", { one: "Remove {{count}} image?", other: "Remove {{count}} images?" }, { count: targets.length }),
      body: t("images.bulk.remove.lead", { one: "The image is deleted. You can pull it again later.", other: "These images are deleted. You can pull them again later." }, { count: targets.length }),
      items,
      itemsLabel: t("images.bulk.remove.items", "Images"),
      confirmLabel: t("images.bulk.remove.confirmLabel", { one: "Remove {{count}} Image", other: "Remove {{count}} Images" }, { count: targets.length }),
    });
    if (!ok) return;
    setBulkPending("remove");
    const results = await Promise.allSettled(targets.map((i) => api.remove(engine, "image", reference(i) ?? i.id)));
    setBulkPending(null);
    void queryClient.invalidateQueries({ queryKey: [engine, "images"] });
    const failed = results.flatMap((r, n) => (r.status === "rejected" ? [`${displayName(targets[n], t)}: ${(r.reason as EngineErrorPayload).message}`] : []));
    if (failed.length === 0) {
      notify({ tone: "ok", title: t("images.bulk.remove.done", { one: "Removed {{count}} image", other: "Removed {{count}} images" }, { count: targets.length }) }, "success");
      selection.clear();
    } else
      notify(
        {
          tone: "danger",
          title: t("images.bulk.remove.partial", { one: "Removed {{removed}} of {{count}} image", other: "Removed {{removed}} of {{count}} images" }, { removed: targets.length - failed.length, count: targets.length }),
          description: failed.join("\n"),
        },
        "failure",
      );
  };

  const bulkSave = async () => {
    const refs = chosen().map((i) => reference(i)).filter((r): r is string => !!r);
    if (refs.length === 0) return;
    const title = t("images.bulk.save.title", { one: "Save {{count}} image", other: "Save {{count}} images" }, { count: refs.length });
    const path = await saveDialog({ title, defaultPath: "images.tar", filters: [{ name: t("images.bulk.save.filter", "Image archive"), extensions: ["tar"] }] });
    if (!path) return;
    runTask(
      engine,
      title,
      { op: "save", references: refs, path },
      { title: t("images.bulk.save.done", { one: "Saved {{count}} image", other: "Saved {{count}} images" }, { count: refs.length }), action: { label: t("images.bulk.save.reveal", "Show in Folder"), run: () => void revealItemInDir(path) } },
    );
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
    const checkOf = (i: Image) => checkFor(updates.data, i);
    const shown = (i: Image) => {
      switch (list.filter) {
        case "used":
          return (i.containers ?? 0) > 0;
        case "unused":
          return (i.containers ?? 0) === 0;
        case "updates":
          return hasUpdate(checkOf(i));
        default:
          return true;
      }
    };
    const filtered = all.filter((i) => shown(i) && matches(list.query, i.repository, i.tag, i.id));
    return sortBy(filtered, list.sort, {
      name: (i) => i.repository ?? "\uffff",
      tag: (i) => i.tag,
      update: (i) => {
        const c = checkOf(i);
        return c ? UPDATE_RANK[c.status] * 1e13 - (c.published ? Date.parse(c.published) || 0 : 0) / 1e3 : 9e13;
      },
      id: (i) => i.id,
      size: (i) => i.sizeBytes,
      created: (i) => i.createdAt,
      used: (i) => i.containers,
      fit: (i) => {
        const f = fits.data?.[i.id]?.fit;
        return f == null ? null : { process: 0, hyperv: 1, no: 2 }[f];
      },
    });
  }, [all, list.filter, list.query, list.sort, updates.data, fits.data]);

  const menuFor = (i: Image) => [
    { id: "run", label: t("images.menu.runEllipsis", "Run…"), icon: PlayIcon },
    { id: "pull", label: t("images.menu.pullAgain", "Pull Again"), icon: RefreshCw, disabled: !reference(i), hint: reference(i) ? undefined : t("images.menu.untagged", "Untagged") },
    hasUpdate(updateOf(i))
      ? { id: "review-update", label: t("images.menu.reviewUpdate", "Review Update"), icon: CircleArrowUp }
      : { id: "check-update", label: t("images.menu.checkUpdate", "Check for Update"), icon: CircleArrowUp, disabled: !reference(i) || checking, hint: reference(i) ? undefined : t("images.menu.untagged", "Untagged") },
    { id: "copy", label: reference(i) ? t("images.menu.copyReference", "Copy Reference") : t("images.menu.copyId", "Copy ID"), icon: Copy },
    ...imageActions.menuFor(reference(i)).map((a, n) => (n === 0 ? { ...a, separatorBefore: true } : a)),
    { ...pinMenuItem(i), separatorBefore: true },
    {
      id: "remove",
      label: t("images.menu.removeEllipsis", "Remove…"),
      icon: Trash,
      danger: true,
      disabled: !!i.pin || (i.containers ?? 0) > 0,
      hint: i.pin ? t("images.menu.pinned", "Pinned") : (i.containers ?? 0) > 0 ? t("images.menu.inUse", "In use") : undefined,
    },
  ];

  const onAction = async (i: Image, id: string) => {
    if (imageActions.handle(id, reference(i))) return;
    if (id === "run") setRunImage(reference(i) ?? i.id);
    if (id === "pin") await togglePin(i);
    if (id === "pull" && reference(i)) pull(engine, reference(i)!);
    if (id === "review-update") navigate(`/images/${encodeURIComponent(reference(i) ?? i.id)}?tab=updates`);
    if (id === "check-update" && reference(i)) void checkUpdates([reference(i)!], true);
    if (id === "copy") {
      await navigator.clipboard.writeText(reference(i) ?? i.id);
      notify({ tone: "ok", title: reference(i) ? t("images.copied.reference", "Copied reference") : t("images.copied.id", "Copied ID") }, "info");
    }
    if (id === "remove") {
      const ok = await confirm({
        title: t("images.remove.confirmTitle", "Remove {{name}}?", { name: displayName(i, t) }),
        body: t("images.remove.confirmBody", "The image is deleted from {{engine}}. You can pull it again later if it's still published to its registry.", { engine: String(activeInfo?.displayName) }),
        confirmLabel: t("images.remove.confirmLabel", "Remove Image"),
      });
      if (ok) remove.mutate({ id: reference(i) ?? i.id, name: displayName(i, t) });
    }
  };

  const cleanUp = async (kind: "dangling" | "unused") => {
    const ok = await confirm(
      kind === "dangling"
        ? {
            title: t("images.cleanUp.dangling.confirmTitle", { one: "Remove {{count}} untagged image?", other: "Remove {{count}} untagged images?" }, { count: dangling }),
            body: t("images.cleanUp.dangling.confirmBody", "Images with no name or tag are deleted. Tagged images and anything a container uses are kept."),
            confirmLabel: t("images.cleanUp.dangling.confirmLabel", "Remove Untagged Images"),
          }
        : {
            title: t("images.cleanUp.unused.confirmTitle", "Remove every unused image?"),
            body: t("images.cleanUp.unused.confirmBody", "Every image that no container uses is deleted, including tagged ones. Pinned images stay. You'll need to pull the others again to use them."),
            confirmLabel: t("images.cleanUp.unused.confirmLabel", "Remove Unused Images"),
          },
    );
    if (ok) (kind === "dangling" ? pruneDangling : pruneUnused).mutate();
  };

  const baseColumns = useMemo(() => imageColumns(t), [t]);
  const updateColumns = useMemo(() => withUpdates(baseColumns, t("images.columns.updates", "Updates")), [baseColumns, t]);
  const layout = useColumnLayout(
    "images",
    engine === "windows" ? withFit(showUpdates ? updateColumns : baseColumns, t("images.runsHere", "Runs Here")) : showUpdates ? updateColumns : baseColumns,
    visible,
  );
  const columns = layout.columns;
  const available = all.filter((i) => hasUpdate(updateOf(i))).length;
  const checkLabel = checkProgress
    ? checkProgress.total
      ? t("images.check.progress", "Checking {{done}} of {{total}}…", { done: checkProgress.done, total: checkProgress.total })
      : t("images.check.started", "Checking…")
    : t("images.check.label", "Check for Updates");
  return (
    <div className="page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading icon="images">{t("images.title", "Images")}</PageHeading>
          {data && (
            <span className="page-meta">
              {t("images.count", { one: "{{count}} image", other: "{{count}} images" }, { count: all.length })} · {formatBytes(totalSize)}
            </span>
          )}
        </div>
        <div className="header-actions">
          <RefreshButton list="images" />
          <ActionMenu
            label={t("images.cleanUp.label", "Clean up images")}
            actions={[
              { id: "dangling", label: t("images.cleanUp.dangling.menu", "Remove Untagged Images…"), disabled: dangling === 0 },
              { id: "unused", label: t("images.cleanUp.unused.menu", "Remove Unused Images…"), danger: true },
            ]}
            onAction={(id) => void cleanUp(id as "dangling" | "unused")}
            trigger={
              <AriaButton className="btn btn-quiet" isDisabled={all.length === 0}>
                <Eraser size={16} aria-hidden="true" />
                <span className="btn-label">{t("images.cleanUp.button", "Clean Up")}</span>
              </AriaButton>
            }
          />
          <Button icon={CircleArrowUp} isPending={checking} isDisabled={all.every((i) => !reference(i))} onPress={() => void checkUpdates(null, true)}>
            {checkLabel}
          </Button>
          <ButtonGroup label={t("images.getImages", "Get images")}>
            <ActionMenu
              label={t("images.import.label", "Import images")}
              actions={importMenu}
              onAction={(id) => void (id === "load" ? imageActions.load() : imageActions.importFilesystem())}
              trigger={
                <AriaButton className="btn">
                  <FolderInput size={16} aria-hidden="true" />
                  <span className="btn-label">{t("images.import.button", "Import")}</span>
                </AriaButton>
              }
            />
            <Button icon={Hammer} onPress={() => openBuild()}>
              {t("images.build", "Build…")}
            </Button>
          </ButtonGroup>
          <Button variant="primary" icon={Download} onPress={() => openPull()}>
            {t("images.pull", "Pull Image")}
          </Button>
        </div>
      </header>

      {all.length > 0 && (
        <div className="toolbar" role="search">
          <SearchFilter label={t("images.filter.label", "Filter images")} value={list.query} onChange={list.setQuery} placeholder={t("images.filter.placeholder", "Filter by name, tag or ID…")} />
          <Segmented
            label={t("images.show.label", "Show")}
            value={list.filter as "all" | "used" | "unused" | "updates"}
            onChange={list.setFilter}
            options={[
              { id: "all", label: t("images.show.all", "All") },
              { id: "used", label: t("images.show.used", "In Use") },
              { id: "unused", label: t("images.show.unused", "Unused") },
              { id: "updates", label: available ? t("images.show.updatesCount", "Has Update ({{count}})", { count: available }) : t("images.show.updates", "Has Update") },
            ]}
          />
        </div>
      )}

      <div ref={layout.ref} style={{ minWidth: 0 }}>
        {list.filter === "updates" && !list.query && visible.length === 0 && all.length > 0 && !isPending && !error ? (
          <EmptyState
            title={
              checking
                ? t("images.updates.checking", "Checking for updates…")
                : updates.data?.checkedMs
                  ? t("images.updates.upToDate", "Every image is up to date")
                  : t("images.updates.notChecked", "Not checked yet")
            }
            actions={
              <>
                <Button variant="primary" icon={CircleArrowUp} isPending={checking} onPress={() => void checkUpdates(null, true)}>
                  {checkLabel}
                </Button>
                <Button onPress={list.clear}>{t("images.updates.showAll", "Show All Images")}</Button>
              </>
            }
          >
            {updates.data?.checkedMs
              ? t("images.updates.noneNewer", "No tag has a newer image published, as of {{when}}.", { when: formatRelative(updates.data.checkedMs / 1000, now) })
              : t("images.updates.howItWorks", "Quayside asks each image's registry for the digest its tag points at now and compares it with yours. Nothing is downloaded.")}
          </EmptyState>
        ) : (
        <ListStates
          what="images"
          loading={t("images.list.loading", "Loading images")}
          failed={(engine) => t("images.list.failed", { named: "Couldn't list images from {{engine}}", other: "Couldn't list images from the engine" }, { select: engine ? "named" : "other", engine: engine ?? "" })}
          fact={list.query.trim() ? <T id="images.list.noResults.query" message="No images match “{{query}}”." values={{ query: <span className="no-results-query">{list.query.trim()}</span> }} /> : t("images.list.noResults.filters", "No images match these filters.")}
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
              title={t("images.list.empty.title", "No images yet")}
              actions={
                <Button variant="primary" icon={Download} onPress={() => openPull()}>
                  {t("images.pull", "Pull Image")}
                </Button>
              }
            >
              <T
                id="images.list.empty.body"
                message="Pull an image from Docker Hub or any registry, or build one with {{command}}."
                values={{
                  // i18n-ignore: a command
                  command: <span className="mono">{engineCli[activeInfo?.kind ?? "wslc"]} build</span>,
                }}
              />
            </EmptyState>
          }
        >
          <TableFrame {...layout.containerProps}>
            <Table
              aria-label={t("images.title", "Images")}
              className="table"
              sortDescriptor={list.sort}
              onSortChange={list.setSort}
              {...selection.tableProps(visible.map(imageKey))}
              onRowAction={(key) => {
                const i = all.find((x) => imageKey(x) === key);
                if (i) navigate(`/images/${encodeURIComponent(reference(i) ?? i.id)}`);
              }}
            >
              <TableHeader columns={columns} dependencies={[layout.columnProps, t]}>
                {(col) =>
                  col.id === "select" ? (
                    <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className}>
                      <SelectCheckbox label={t("images.list.selectAll", "Select all images")} />
                    </SortableColumn>
                  ) : (
                  <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className} allowsSorting={col.id !== "actions"} isRowHeader={col.id === "name"}>
                    {col.id === "actions" ? <span className="visually-hidden">{col.label}</span> : col.label}
                  </SortableColumn>
                  )
                }
              </TableHeader>
              <TableBody items={visible} dependencies={[columns, updates.data, checking, checkProgress, fits.data, hyperv, imageActions.clusterRunning, t]}>
                {(i) => (
                  <Row id={imageKey(i)} columns={columns} dependencies={[updates.data, checking, checkProgress, fits.data, hyperv, imageActions.clusterRunning, t]} className="react-aria-Row row-enter">
                    {(col) => {
                      switch (col.id) {
                        case "select":
                          return (
                            <Cell>
                              <SelectCheckbox label={t("images.row.select", "Select {{name}}", { name: displayName(i, t) })} />
                            </Cell>
                          );
                        case "name":
                          return (
                            <Cell textValue={displayName(i, t)}>
                              <span className="image-name-cell">
                              <Link
                                className={i.repository ? "cell-title cell-link image-name" : "cell-title cell-link subtle"}
                                href={`/images/${encodeURIComponent(reference(i) ?? i.id)}`}
                                translate="no"
                                aria-label={t("images.row.details", "View details for {{name}}", { name: displayName(i, t) })}
                              >
                                {i.repository ? (
                                  <span title={displayName(i, t)}>
                                    <span className="image-registry">{splitRegistry(i.repository)[0]}</span>
                                    {splitRegistry(i.repository)[1]}
                                  </span>
                                ) : (
                                  t("images.row.untagged", "Untagged")
                                )}
                              </Link>
                              <PinMark image={i} />
                              </span>
                            </Cell>
                          );
                        case "tag":
                          return (
                            <Cell textValue={i.tag ?? t("images.row.noTag", "none")}>
                              {i.tag ? (
                                <span className="tag-chip mono" translate="no" title={i.tag}>
                                  {i.tag}
                                </span>
                              ) : (
                                <span className="subtle">—</span>
                              )}
                            </Cell>
                          );
                        case "fit": {
                          const read = fits.data?.[i.id];
                          return (
                            <Cell textValue={read ? `${fitWord(read.fit, hyperv)}. ${read.reason}` : t("images.fitNotRead", "Not read")}>
                              {read ? (
                                <span className="update-cell" title={read.reason}>
                                  <Lamp spec={fitLamp(read.fit, hyperv)} />
                                  {read.release && <span className="cell-sub">{read.release}</span>}
                                </span>
                              ) : (
                                <span className="subtle">—</span>
                              )}
                            </Cell>
                          );
                        }
                        case "update": {
                          const c = updateOf(i);
                          const lamp = reference(i) ? updateLamp(c, checking && (!checkProgress?.refs || checkProgress.refs.includes(reference(i)!)), now) : null;
                          return (
                            <Cell textValue={lamp ? `${lamp.spec.label}${lamp.detail ? `, ${lamp.detail}` : ""}` : t("images.row.notChecked", "Not checked")}>
                              {lamp ? (
                                <span className="update-cell" title={lamp.title}>
                                  {hasUpdate(c) ? (
                                    <Link
                                      className="update-cell-link"
                                      href={`/images/${encodeURIComponent(reference(i)!)}?tab=updates`}
                                      aria-label={t("images.row.reviewUpdate", "{{status}} for {{name}}, review it", { status: lamp.spec.label, name: displayName(i, t) })}
                                    >
                                      <Lamp spec={lamp.spec} />
                                    </Link>
                                  ) : (
                                    <Lamp spec={lamp.spec} />
                                  )}
                                  {lamp.detail && <span className="cell-sub">{lamp.detail}</span>}
                                </span>
                              ) : (
                                <span className="subtle">—</span>
                              )}
                            </Cell>
                          );
                        }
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
                            <Cell textValue={formatDateTime(i.createdAt) || t("images.row.createdUnknown", "Unknown")}>
                              <span className="muted num" title={formatDateTime(i.createdAt) || t("images.row.createdUnknown", "Unknown")}>
                                {formatRelative(i.createdAt, now)}
                              </span>
                            </Cell>
                          );
                        case "used":
                          return (
                            <Cell className="react-aria-Cell num">
                              {(i.containers ?? 0) > 0 ? (
                                t("images.row.containers", { one: "{{count}} container", other: "{{count}} containers" }, { count: i.containers ?? 0 })
                              ) : (
                                <span className="subtle">{t("images.row.unused", "Unused")}</span>
                              )}
                            </Cell>
                          );
                        default:
                          return (
                            <Cell>
                              <span className="cell-actions">
                                <IconButton
                                  size="sm"
                                  label={t("images.row.run", "Run {{name}}", { name: displayName(i, t) })}
                                  tooltip={t("images.row.runTooltip", "Run")}
                                  icon={PlayIcon}
                                  onPress={() => setRunImage(reference(i) ?? i.id)}
                                />
                                <ActionMenu
                                  label={t("images.row.actions", "Actions for {{name}}", { name: displayName(i, t) })}
                                  actions={menuFor(i)}
                                  onAction={(id) => void onAction(i, id)}
                                  onOpen={imageActions.menuOpened}
                                  trigger={
                                    <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={t("images.row.moreActions", "More actions for {{name}}", { name: displayName(i, t) })}>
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
        )}
      </div>
      <SelectionBar count={selection.count} noun="image" onClear={selection.clear}>
        {showUpdates && (
          <Button size="sm" icon={CircleArrowUp} isPending={bulkPending === "update"} isDisabled={!!bulkPending || !chosen().some((i) => hasUpdate(updateOf(i)))} onPress={() => void bulkUpdate()}>
            {t("images.bulk.update.button", "Update…")}
          </Button>
        )}
        <Button size="sm" icon={Download} isDisabled={!!bulkPending || chosen().every((i) => !reference(i))} onPress={() => void bulkSave()}>
          {t("images.bulk.save.button", "Save to File…")}
        </Button>
        <Button size="sm" icon={Trash} isPending={bulkPending === "remove"} isDisabled={!!bulkPending} onPress={() => void bulkRemove()}>
          {t("images.bulk.remove.button", "Remove…")}
        </Button>
      </SelectionBar>
      <RunDialog image={runImage} onClose={() => setRunImage(null)} />
      {imageActions.dialogs}
    </div>
  );
}
