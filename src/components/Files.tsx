import { NoResults } from "./NoResults";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { open, save } from "@tauri-apps/plugin-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { ArrowLeft, Box, ChevronLeft, ChevronRight, Download, Ellipsis, Eye, FolderOpen, FolderUp, HardDrive, Info, Lock, RefreshCw, Trash, TriangleExclamationPoint, Upload } from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import {
  Button as AriaButton,
  Breadcrumb,
  Breadcrumbs,
  Cell,
  Input,
  Row,
  Table,
  TableBody,
  TableHeader,
  TextField,
  Tooltip,
  TooltipTrigger,
} from "react-aria-components";
import { useSearchParams } from "react-router";
import { api, supportOf, type ContainerState, type FileEntry, type FileSource } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind, useEngine } from "../lib/engine";
import { describeAccess, fileType } from "../lib/fileTypes";
import { formatBytes, formatDateTime, formatRelative } from "../lib/format";
import { T, useT } from "../lib/i18n";
import { matches, SortableColumn, sortBy, useListState, TableFrame } from "../lib/list";
import { useLatestMethods } from "../lib/latestMethods";
import { shortcutText } from "../lib/platform";
import { useSingleKeys } from "../lib/shortcuts";
import { useUi } from "../lib/ui";
import { FilePreview } from "./FilePreview";
import { ActionMenu, Banner, Button, EmptyState, IconButton, PlayIcon, SearchFilter, SkeletonRows } from "./ui";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";

const FILE_COLUMNS: (ColumnSpec & { id: string; className: string })[] = [
  { id: "name", className: "", min: 160, max: 480, grow: 1 },
  { id: "size", className: "col-size", min: 64, hide: 1, keep: true },
  { id: "modified", className: "col-created", min: 96, hide: 2 },
  { id: "mode", className: "col-access", min: 96, max: 220, hide: 3 },
  { id: "actions", className: "col-actions", fixed: true },
];

function join(dir: string, name: string) {
  return dir === "/" ? `/${name}` : `${dir}/${name}`;
}

function parent(path: string) {
  const i = path.lastIndexOf("/");
  return i <= 0 ? "/" : path.slice(0, i);
}

function segments(path: string) {
  const parts = path.split("/").filter(Boolean);
  return parts.map((p, i) => ({ label: p, path: `/${parts.slice(0, i + 1).join("/")}` }));
}

function windowsJoin(dir: string, name: string) {
  return /[\\/]$/.test(dir) ? `${dir}${name}` : `${dir}\\${name}`;
}

function normalize(input: string) {
  const parts: string[] = [];
  for (const part of input.trim().split("/")) {
    if (!part || part === ".") continue;
    if (part === "..") parts.pop();
    else parts.push(part);
  }
  return `/${parts.join("/")}`;
}

/** Where you are: a folder, and optionally a file open inside it. */
type Location = { path: string; file: string | null };

const sameLocation = (a: Location, b: Location) => a.path === b.path && a.file === b.file;

/** Where focus goes after a move: the row you came out of, the open file, or the top of the new list. */
const FIRST_ROW = "\u0000first";
const OPEN_FILE = "\u0000file";
function cameFrom(from: Location, to: Location) {
  if (to.file !== null) return OPEN_FILE;
  if (from.file !== null && from.path === to.path) return from.file;
  if (from.path !== to.path && from.path.startsWith(to.path === "/" ? "/" : `${to.path}/`)) {
    return from.path.slice(to.path === "/" ? 1 : to.path.length + 1).split("/")[0];
  }
  return FIRST_ROW;
}

function isTyping(target: EventTarget | null) {
  return target instanceof HTMLElement && (target.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName));
}

/** Where the files live: a container's filesystem, or a volume read through a helper container. */
export type FilesTarget =
  | { kind: "container"; id: string; name: string; state: ContainerState; onStart: () => void }
  | { kind: "volume"; name: string };

export function ContainerFiles({
  containerId,
  containerName,
  state,
  onStart,
}: {
  containerId: string;
  containerName: string;
  state: ContainerState;
  onStart: () => void;
}) {
  return <FileBrowser target={{ kind: "container", id: containerId, name: containerName, state, onStart }} />;
}

function AccessCell({ entry }: { entry: FileEntry }) {
  useT();
  const access = describeAccess(entry.mode, entry.isDir);
  return (
    <TooltipTrigger delay={400}>
      <AriaButton className="files-access">{access.label}</AriaButton>
      <Tooltip className="tooltip files-access-tip" offset={6} placement="bottom">
        {access.rows.length > 0 && (
          <dl>
            {access.rows.map((r) => (
              <div key={r.who}>
                <dt>{r.who}</dt>
                <dd>{r.can}</dd>
              </div>
            ))}
          </dl>
        )}
        <code translate="no">{entry.mode}</code>
      </Tooltip>
    </TooltipTrigger>
  );
}

/**
 * A file explorer for a container or volume. One view at a time: a folder's contents, or one file
 * opened in place. The breadcrumb shows where you are and takes you anywhere above it; Back
 * returns to wherever you just were, folder or file.
 */
export function FileBrowser({ target: where }: { target: FilesTarget }) {
  const t = useT();
  const containerName = where.name;
  const engine = useActiveKind();
  const { activeInfo } = useEngine();
  const filesSupport = supportOf(activeInfo, "files.local");
  const filesElsewhere = filesSupport?.support === "unsupported" ? filesSupport.reason : null;
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const { confirm } = useUi();
  const singleKeys = useSingleKeys();
  const [params, setParams] = useSearchParams();
  const [busy, setBusy] = useState<string | null>(null);
  const path = params.get("path") || "/";
  const selected = params.get("file");
  const here: Location = { path, file: selected };
  const running = where.kind === "volume" || where.state === "running";
  const source: FileSource = where.kind === "container" ? { kind: "container", id: where.id } : { kind: "volume", name: where.name };
  const ops =
    where.kind === "container"
      ? {
          list: (p: string) => api.listFiles(engine, where.id, p),
          copyFrom: (p: string, dest: string, dir: boolean) => api.copyFrom(engine, where.id, p, dest, dir),
          copyTo: (src: string, dir: string) => api.copyTo(engine, where.id, src, dir),
          remove: (p: string) => api.deleteFile(engine, where.id, p),
        }
      : {
          list: (p: string) => api.volumeFiles(engine, where.name, p),
          copyFrom: (p: string, dest: string, dir: boolean) => api.volumeCopyFrom(engine, where.name, p, dest, dir),
          copyTo: (src: string, dir: string) => api.volumeCopyTo(engine, where.name, src, dir),
          remove: (p: string) => api.volumeDeleteFile(engine, where.name, p),
        };
  const queryKey = (p: string) => [engine, "files", where.kind, where.kind === "container" ? where.id : where.name, p];

  // The URL holds where you are; history holds where you've been, folders and files alike.
  const history = useRef<{ back: Location[]; forward: Location[] }>({ back: [], forward: [] });
  const [, bump] = useState(0);
  const refocus = useRef<string | null>(null);
  const setLocation = (to: Location) => {
    refocus.current = cameFrom(here, to);
    setParams(
      (p) => {
        p.set("path", to.path);
        if (to.file) p.set("file", to.file);
        else p.delete("file");
        return p;
      },
      { replace: true },
    );
  };
  const navigate = (to: Location, push = true) => {
    if (sameLocation(to, here)) return;
    if (push) {
      history.current.back.push(here);
      history.current.forward = [];
      bump((n) => n + 1);
    }
    setLocation(to);
  };
  const go = (next: string) => navigate({ path: next, file: null });
  const openFile = (name: string) => navigate({ path, file: name });
  const back = () => {
    const prev = history.current.back.pop();
    if (!prev) return;
    history.current.forward.push(here);
    bump((n) => n + 1);
    setLocation(prev);
  };
  const forward = () => {
    const next = history.current.forward.pop();
    if (!next) return;
    history.current.back.push(here);
    bump((n) => n + 1);
    setLocation(next);
  };
  // Closing a file you just opened is the same as going back, so history doesn't fill with detours.
  const closeFile = () => {
    const prev = history.current.back.at(-1);
    if (prev && sameLocation(prev, { path, file: null })) back();
    else go(path);
  };
  const up = () => (selected ? closeFile() : path !== "/" && go(parent(path)));

  const files = useQuery({ queryKey: queryKey(path), queryFn: () => ops.list(path), enabled: running, staleTime: 5_000 });
  const list = useListState<"name" | "size" | "modified" | "mode">({ sort: "name" });
  const [filter, setFilter] = useState("");
  useEffect(() => setFilter(""), [path]);
  const frameRef = useRef<HTMLDivElement>(null);
  // t: sorting by access sorts by its words, which are in the window's language.
  const entries = useMemo(() => {
    const sorted = sortBy(
      (files.data ?? []).filter((e) => matches(filter, e.name)),
      list.sort,
      {
        name: (e) => e.name,
        size: (e) => (e.isDir || e.kind === "link" ? null : e.size),
        modified: (e) => e.modified,
        mode: (e) => describeAccess(e.mode, e.isDir).label,
      },
    );
    // Folders stay grouped first, the way file managers present them.
    return [...sorted.filter((e) => e.isDir), ...sorted.filter((e) => !e.isDir)];
  }, [files.data, list.sort, filter, t]);
  const openEntry = selected ? files.data?.find((e) => e.name === selected && !e.isDir) : undefined;

  // Flip through the files in this folder, in the order the list shows them.
  const siblings = entries.filter((e) => !e.isDir);
  const index = openEntry ? siblings.findIndex((e) => e.name === openEntry.name) : -1;
  const prevFile = index > 0 ? siblings[index - 1] : undefined;
  const nextFile = index >= 0 && index < siblings.length - 1 ? siblings[index + 1] : undefined;
  const flip = (entry: FileEntry | undefined) => entry && navigate({ path, file: entry.name }, false);

  // Clicking a row replaces it, so focus would fall to the page. Keep it in the explorer: on the
  // row you came out of, the file you opened, or the first row of a folder you entered.
  const listRef = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (!refocus.current || !files.data) return;
    let frame = 0;
    // The table fills in its rows a frame or two after the data arrives, so retry briefly.
    const attempt = (tries: number) => {
      const want = refocus.current;
      if (!want) return;
      if (want === OPEN_FILE) {
        const preview = frameRef.current?.querySelector<HTMLElement>(".preview");
        if (preview) return (refocus.current = null), preview.focus({ preventScroll: true });
      } else if (!selected) {
        const rows = [...(listRef.current?.querySelectorAll<HTMLElement>("tbody [role=row]") ?? [])];
        const row = want === FIRST_ROW ? rows[0] : rows.find((r) => r.dataset.key === want);
        if (row) {
          refocus.current = null;
          row.focus({ preventScroll: true });
          return row.scrollIntoView({ block: "nearest" });
        }
      }
      if (tries < 20) frame = requestAnimationFrame(() => attempt(tries + 1));
      else (refocus.current = null), frameRef.current?.focus({ preventScroll: true });
    };
    attempt(0);
    return () => cancelAnimationFrame(frame);
  }, [path, selected, files.data, entries]);

  const transfer = async (label: string, work: () => Promise<void>) => {
    setBusy(label);
    try {
      await work();
    } finally {
      setBusy(null);
    }
  };

  const download = async (entry: FileEntry, dir = path) => {
    if (filesElsewhere) return;
    const from = join(dir, entry.name);
    const destination = entry.isDir
      ? await open({ directory: true, title: t("files.download.folderTitle", "Choose where to save the {{name}} folder", { name: entry.name }) })
      : await save({ defaultPath: entry.name, title: t("files.download.fileTitle", "Save {{name}}", { name: entry.name }) });
    if (!destination) return;
    const saved = entry.isDir ? windowsJoin(destination, entry.name) : destination;
    await transfer(t("files.download.busy", "Downloading {{name}}…", { name: entry.name }), () =>
      ops.copyFrom(from, destination, entry.isDir).then(
        () =>
          notify(
            {
              tone: "ok",
              title: t("files.download.done", "Downloaded {{name}}", { name: entry.name }),
              description: saved,
              action: { label: t("files.download.show", "Show in Folder"), run: () => void revealItemInDir(saved) },
            },
            "success",
          ),
        (e: { message: string }) => notify({ tone: "danger", title: t("files.download.failed", "Couldn't download {{name}}", { name: entry.name }), description: e.message }, "failure"),
      ),
    );
  };

  const upload = async (directory: boolean) => {
    const picked = await open({
      directory,
      multiple: true,
      title: directory ? t("files.upload.foldersTitle", "Upload folders to {{path}}", { path }) : t("files.upload.filesTitle", "Upload files to {{path}}", { path }),
    });
    const sources = picked == null ? [] : Array.isArray(picked) ? picked : [picked];
    if (sources.length === 0) return;
    const busyLabel = directory
      ? t("files.upload.busyFolders", { one: "Uploading {{count}} folder…", other: "Uploading {{count}} folders…" }, { count: sources.length })
      : t("files.upload.busyFiles", { one: "Uploading {{count}} file…", other: "Uploading {{count}} files…" }, { count: sources.length });
    await transfer(busyLabel, async () => {
      const failures: string[] = [];
      for (const s of sources) {
        await ops.copyTo(s, path).catch((e: { message: string }) => failures.push(`${s}: ${e.message}`));
      }
      void queryClient.invalidateQueries({ queryKey: queryKey(path) });
      if (failures.length === 0) {
        const title = directory
          ? t("files.upload.doneFolders", { one: "Uploaded {{count}} folder to {{path}}", other: "Uploaded {{count}} folders to {{path}}" }, { count: sources.length, path })
          : t("files.upload.doneFiles", { one: "Uploaded {{count}} file to {{path}}", other: "Uploaded {{count}} files to {{path}}" }, { count: sources.length, path });
        notify({ tone: "ok", title }, "success");
      } else {
        const title = directory
          ? t("files.upload.failedFolders", { one: "Couldn't upload {{count}} folder", other: "Couldn't upload {{count}} folders" }, { count: failures.length })
          : t("files.upload.failedFiles", { one: "Couldn't upload {{count}} file", other: "Couldn't upload {{count}} files" }, { count: failures.length });
        notify({ tone: "danger", title, description: failures.join("\n") }, "failure");
      }
    });
  };

  const remove = async (entry: FileEntry) => {
    const target = join(path, entry.name);
    const ok = await confirm({
      title: t("files.delete.title", "Delete {{name}}?", { name: entry.name }),
      body: entry.isDir
        ? t("files.delete.folderBody", "The {{path}} folder and everything in it is deleted from {{container}}. This can't be undone.", { path: target, container: containerName })
        : t("files.delete.fileBody", "{{path}} is deleted from {{container}}. This can't be undone.", { path: target, container: containerName }),
      confirmLabel: entry.isDir ? t("files.delete.folderConfirm", "Delete Folder") : t("files.delete.fileConfirm", "Delete File"),
    });
    if (!ok) return;
    await transfer(t("files.delete.busy", "Deleting {{name}}…", { name: entry.name }), () =>
      ops.remove(target).then(
        () => {
          if (selected === entry.name) closeFile();
          void queryClient.invalidateQueries({ queryKey: queryKey(path) });
          notify({ tone: "ok", title: t("files.delete.done", "Deleted {{name}}", { name: entry.name }) }, "success");
        },
        (e: { message: string }) => notify({ tone: "danger", title: t("files.delete.failed", "Couldn't delete {{name}}", { name: entry.name }), description: e.message }, "failure"),
      ),
    );
  };

  const activate = (entry: FileEntry) => {
    if (!entry.isDir) openFile(entry.name);
    else if (entry.contents !== "empty") go(join(path, entry.name));
  };

  // A typed path can point at a folder or a file; if it's a file, open it in its folder.
  const goTo = async (typed: string) => {
    const target = normalize(typed);
    if (target === "/") return go("/");
    const dir = parent(target);
    const name = target.slice(dir === "/" ? 1 : dir.length + 1);
    const listing = await queryClient.fetchQuery({ queryKey: queryKey(dir), queryFn: () => ops.list(dir), staleTime: 5_000 }).catch(() => null);
    const found = listing?.find((e) => e.name === name);
    if (found && !found.isDir) navigate({ path: dir, file: name });
    else go(target);
  };

  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState("");
  useEffect(() => setDraft(selected ? join(path, selected) : path), [path, selected, editing]);

  const onKeyDown = (e: globalThis.KeyboardEvent) => {
    // Ours when focus is in the explorer, or nowhere in particular; never inside menus or dialogs.
    const inside = !!frameRef.current?.contains(e.target as Node);
    if (e.defaultPrevented || !(e.target === document.body || inside)) return;
    const typing = isTyping(e.target);
    if (e.altKey && e.key === "ArrowLeft") (e.preventDefault(), back());
    else if (e.altKey && e.key === "ArrowRight") (e.preventDefault(), forward());
    else if (e.altKey && e.key === "ArrowUp") (e.preventDefault(), up());
    else if (e.ctrlKey && e.key.toLowerCase() === "l") (e.preventDefault(), setEditing(true));
    else if (typing) return;
    else if (e.key === "Backspace") (e.preventDefault(), up());
    else if (selected && e.key === "Escape") (e.preventDefault(), closeFile());
    // One-key shortcuts act only with focus in the explorer, and not at all while they're off (WCAG 2.1.4).
    else if (!inside || !singleKeys || e.ctrlKey || e.altKey || e.metaKey) return;
    else if (selected && e.key === "[") (e.preventDefault(), flip(prevFile));
    else if (selected && e.key === "]") (e.preventDefault(), flip(nextFile));
  };

  const keys = useRef(onKeyDown);
  keys.current = onKeyDown;
  useEffect(() => {
    const listen = (e: globalThis.KeyboardEvent) => keys.current(e);
    window.addEventListener("keydown", listen);
    return () => window.removeEventListener("keydown", listen);
  }, []);

  const layout = useColumnLayout("files", FILE_COLUMNS, entries);
  const columns = layout.columns;
  // The same objects from render to render, so React Aria keeps the rows it has, and the rows it
  // keeps call the latest handlers (docs/performance.md).
  const items = useMemo(() => entries.map((e) => ({ ...e, id: e.name })), [entries]);
  const rowActions = useLatestMethods({ download, remove, activate });

  if (!running && where.kind === "container") {
    return (
      <EmptyState
        title={t("files.stopped.title", "Start the container to browse its files")}
        actions={
          <Button variant="primary" icon={PlayIcon} onPress={where.onStart}>
            {t("files.stopped.start", "Start")}
          </Button>
        }
      >
        {t("files.stopped.body", "Quayside reads files through the running container.")}
      </EmptyState>
    );
  }

  const RootIcon = where.kind === "container" ? Box : HardDrive;
  const crumbs = [...segments(path), ...(selected ? [{ label: selected, path: join(path, selected) }] : [])];
  const current = crumbs.at(-1)?.path ?? "/";
  const folderCount = entries.filter((e) => e.isDir).length;
  const viewingFile = selected !== null && (openEntry !== undefined || files.isPending);
  const columnLabels: Record<string, string> = {
    name: t("files.column.name", "Name"),
    size: t("files.column.size", "Size"),
    modified: t("files.column.modified", "Modified"),
    mode: t("files.column.access", "Access"),
    actions: t("files.column.actions", "Actions"),
  };
  const counts = `${t("files.foot.folders", { one: "{{count}} folder", other: "{{count}} folders" }, { count: folderCount })} · ${t("files.foot.files", { one: "{{count}} file", other: "{{count}} files" }, { count: entries.length - folderCount })}`;
  const footer = filter ? t("files.foot.matching", "{{counts}} matching “{{filter}}”", { counts, filter }) : counts;
  return (
    <div className="files explorer" ref={frameRef} tabIndex={-1} data-view={viewingFile ? "file" : "folder"}>
      <div className="files-toolbar">
        <IconButton
          variant="default"
          icon={ArrowLeft}
          label={t("files.back.label", "Back")}
          tooltip={t("files.back.tooltip", "Back ({{shortcut}})", { shortcut: "Alt+←" })}
          isDisabled={history.current.back.length === 0}
          onPress={back}
        />
        {editing ? (
          <TextField
            className="files-pathbar"
            aria-label={t("files.path.label", "Go to path")}
            value={draft}
            onChange={setDraft}
            autoFocus
            onBlur={() => setEditing(false)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                void goTo(draft);
                setEditing(false);
              } else if (e.key === "Escape") {
                setEditing(false);
              } else e.continuePropagation();
            }}
          >
            <Input className="input mono" spellCheck={false} autoComplete="off" onFocus={(e) => e.currentTarget.select()} />
          </TextField>
        ) : (
          // Clicking the empty part of the path bar edits it, like Explorer's address bar.
          <div className="files-pathbar" onClick={(e) => e.target === e.currentTarget && setEditing(true)}>
            <Breadcrumbs className="files-path" aria-label={t("files.path.location", "Location")}>
              <Breadcrumb id="/">
                {current === "/" ? (
                  <span className="files-crumb files-crumb-root" aria-current="location">
                    <RootIcon size={14} aria-hidden="true" />
                    {containerName}
                  </span>
                ) : (
                  <AriaButton className="files-crumb files-crumb-root" aria-label={t("files.path.root", "{{name}} (top level)", { name: containerName })} onPress={() => go("/")}>
                    <RootIcon size={14} aria-hidden="true" />
                    {containerName}
                  </AriaButton>
                )}
              </Breadcrumb>
              {crumbs.map((s) => (
                <Breadcrumb key={s.path} id={s.path}>
                  {s.path === current ? (
                    <span className="files-crumb" aria-current="location" translate="no">
                      {s.label}
                    </span>
                  ) : (
                    <AriaButton className="files-crumb" translate="no" onPress={() => go(s.path)}>
                      {s.label}
                    </AriaButton>
                  )}
                </Breadcrumb>
              ))}
            </Breadcrumbs>
            <AriaButton className="files-path-edit" aria-label={t("files.path.editLabel", "Type a path ({{shortcut}})", { shortcut: shortcutText("Ctrl+L") })} onPress={() => setEditing(true)}>
              <span aria-hidden="true">{t("files.path.edit", "Type a path")}</span>
            </AriaButton>
          </div>
        )}
        {!viewingFile && (
          <>
            <SearchFilter label={t("files.filter.label", "Filter this folder")} value={filter} onChange={setFilter} placeholder={t("files.filter.placeholder", "Filter…")} />
            <IconButton
              icon={RefreshCw}
              label={t("files.refresh", "Refresh")}
              isDisabled={files.isRefetching}
              onPress={() => void queryClient.invalidateQueries({ queryKey: [engine, "files"] })}
            />
            <ActionMenu
              label={t("files.upload.label", "Upload")}
              actions={[
                { id: "files", label: t("files.upload.files", "Upload Files…"), icon: Upload },
                { id: "folder", label: t("files.upload.folder", "Upload a Folder…"), icon: FolderUp },
              ]}
              onAction={(id) => void upload(id === "folder")}
              trigger={
                <AriaButton className="btn" isDisabled={busy !== null || !!filesElsewhere}>
                  <Upload size={16} aria-hidden="true" />
                  {t("files.upload.label", "Upload")}
                </AriaButton>
              }
            />
          </>
        )}
      </div>

      {filesElsewhere && (
        <Banner tone="info" icon={Info} title={t("files.elsewhere.title", "Upload and Download need an engine that reaches this computer's files")}>
          {filesElsewhere}
        </Banner>
      )}

      <div className="explorer-body">
        {files.isPending ? (
          <SkeletonRows rows={8} label={t("files.loading", "Loading files")} />
        ) : files.error ? (
          <Banner
            tone={files.error.code === "invalidInput" ? "warn" : "danger"}
            icon={TriangleExclamationPoint}
            title={files.error.code === "invalidInput" ? t("files.error.notFound", "Folder not found") : t("files.error.failed", "Couldn't list files")}
            actions={
              path !== "/" ? (
                <Button size="sm" onPress={() => go("/")}>
                  {t("files.error.top", "Go to Top Level")}
                </Button>
              ) : (
                <Button size="sm" onPress={() => void files.refetch()}>
                  {t("files.error.retry", "Try Again")}
                </Button>
              )
            }
          >
            {files.error.message}
          </Banner>
        ) : openEntry ? (
          <FilePreview
            key={`${path}/${openEntry.name}`}
            source={source}
            dir={path}
            entry={openEntry}
            onDownload={filesElsewhere ? undefined : () => void download(openEntry)}
            nav={
              siblings.length > 1 && (
                <span className="pager" role="group" aria-label={t("files.pager.label", "Files in this folder")}>
                  <IconButton
                    size="sm"
                    icon={ChevronLeft}
                    label={t("files.pager.previous", "Previous file")}
                    tooltip={prevFile ? (singleKeys ? `${prevFile.name} ([)` : prevFile.name) : singleKeys ? t("files.pager.previousTooltip", "Previous file ({{key}})", { key: "[" }) : undefined}
                    isDisabled={!prevFile}
                    onPress={() => flip(prevFile)}
                  />
                  <span className="pager-count" aria-live="polite">
                    <T
                      id="files.pager.count"
                      message="{{#hidden}}File {{/hidden}}{{#strong}}{{index}}{{/strong}} of {{total}}"
                      values={{ hidden: (text) => <span className="visually-hidden">{text}</span>, strong: (text) => <b>{text}</b>, index: index + 1, total: siblings.length }}
                    />
                  </span>
                  <IconButton
                    size="sm"
                    icon={ChevronRight}
                    label={t("files.pager.next", "Next file")}
                    tooltip={nextFile ? (singleKeys ? `${nextFile.name} (])` : nextFile.name) : singleKeys ? t("files.pager.nextTooltip", "Next file ({{key}})", { key: "]" }) : undefined}
                    isDisabled={!nextFile}
                    onPress={() => flip(nextFile)}
                  />
                </span>
              )
            }
          />
        ) : entries.length === 0 ? (
          filter ? (
            <NoResults
              // i18n-ignore: it picks the quip; `fact` says what didn't match
              what="files or folders"
              fact={
                filter.trim() ? (
                  <T id="files.noResults.query" message="No files or folders match “{{query}}”." values={{ query: <span className="no-results-query">{filter.trim()}</span> }} />
                ) : (
                  t("files.noResults.filters", "No files or folders match these filters.")
                )
              }
              query={filter}
              onClear={() => setFilter("")}
            />
          ) : (
            <p className="files-empty">{t("files.emptyFolder", "This folder is empty.")}</p>
          )
        ) : (
          <div className="explorer-list" ref={listRef}>
          <TableFrame ref={layout.ref} {...layout.containerProps} rows={items.length}>
            <Table aria-label={t("files.table.label", "Contents of {{path}}", { path })} className="table files-table" sortDescriptor={list.sort} onSortChange={list.setSort} onRowAction={(key) => {
              const entry = entries.find((e) => e.name === key);
              if (entry) activate(entry);
            }}>
              <TableHeader columns={columns} dependencies={[layout.columnProps, t]}>
                {(col) => (
                  <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className} allowsSorting={col.id !== "actions"} isRowHeader={col.id === "name"}>
                    {col.id === "actions" ? <span className="visually-hidden">{columnLabels[col.id]}</span> : columnLabels[col.id]}
                  </SortableColumn>
                )}
              </TableHeader>
              <TableBody items={items} dependencies={[columns, filesElsewhere, t]}>
                {(entry) => {
                  const type = fileType(entry);
                  const empty = entry.isDir && entry.contents === "empty";
                  return (
                    <Row id={entry.name} columns={columns} className="react-aria-Row files-row" data-dir={entry.isDir || undefined} data-empty={empty || undefined} textValue={entry.name} dependencies={[filesElsewhere, t]}>
                      {(col) => {
                        switch (col.id) {
                          case "name": {
                            const Icon = type.icon;
                            return (
                              <Cell textValue={entry.name}>
                                <span className="files-name" translate="no" title={`${entry.name} · ${type.label}`}>
                                  <Icon size={16} className="files-icon" data-tone={type.tone} aria-hidden="true" />
                                  <span className="truncate">{entry.name}</span>
                                  {empty && <span className="files-tag">{t("files.row.empty", "Empty")}</span>}
                                  {entry.isDir && entry.contents === "unreadable" && <Lock size={12} className="subtle" aria-label={t("files.row.unreadable", "May not be readable")} />}
                                  {entry.kind === "link" && <span className="visually-hidden">{t("files.row.link", "(link)")}</span>}
                                  {entry.isDir && !empty && <ChevronRight size={14} className="files-go" aria-hidden="true" />}
                                </span>
                              </Cell>
                            );
                          }
                          case "size":
                            return (
                              <Cell>
                                <span className="muted num">{entry.isDir || entry.kind === "link" ? "—" : formatBytes(entry.size)}</span>
                              </Cell>
                            );
                          case "modified":
                            return (
                              <Cell textValue={formatDateTime(entry.modified)}>
                                <span className="muted num" title={formatDateTime(entry.modified)}>
                                  {formatRelative(entry.modified)}
                                </span>
                              </Cell>
                            );
                          case "mode":
                            return (
                              <Cell textValue={describeAccess(entry.mode, entry.isDir).label}>
                                <AccessCell entry={entry} />
                              </Cell>
                            );
                          default:
                            return (
                              <Cell>
                                <span className="cell-actions">
                                  <ActionMenu
                                    label={t("files.actions.label", "Actions for {{name}}", { name: entry.name })}
                                    actions={[
                                      ...(entry.isDir
                                        ? [{ id: "open", label: t("files.actions.open", "Open"), icon: FolderOpen, disabled: empty, hint: empty ? t("files.row.empty", "Empty") : undefined }]
                                        : [{ id: "open", label: t("files.actions.open", "Open"), icon: Eye }]),
                                      {
                                        id: "download",
                                        label: entry.isDir ? t("files.actions.downloadFolder", "Download Folder…") : t("files.actions.download", "Download…"),
                                        icon: Download,
                                        disabled: !!filesElsewhere,
                                      },
                                      { id: "delete", label: t("files.actions.delete", "Delete…"), icon: Trash, danger: true, separatorBefore: true },
                                    ]}
                                    onAction={(id) => void (id === "download" ? rowActions.download(entry) : id === "delete" ? rowActions.remove(entry) : rowActions.activate(entry))}
                                    trigger={
                                      <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={t("files.actions.more", "More actions for {{name}}", { name: entry.name })}>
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
          </div>
        )}
      </div>

      {(!viewingFile || busy) && (
        <div className="files-foot" role="status">
          {busy ?? (files.data ? footer : "")}
        </div>
      )}
    </div>
  );
}
