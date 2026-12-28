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
import { formatBytes, formatDateTime, formatRelative, pluralize } from "../lib/format";
import { matches, SortableColumn, sortBy, useListState, TableFrame } from "../lib/list";
import { shortcutText } from "../lib/platform";
import { useUi } from "../lib/ui";
import { FilePreview } from "./FilePreview";
import { ActionMenu, Banner, Button, EmptyState, IconButton, PlayIcon, SearchFilter, SkeletonRows } from "./ui";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";

const FILE_COLUMNS: (ColumnSpec & { id: string; label: string; className: string })[] = [
  { id: "name", label: "Name", className: "", min: 160, max: 480, grow: 1 },
  { id: "size", label: "Size", className: "col-size", min: 64, hide: 1, keep: true },
  { id: "modified", label: "Modified", className: "col-created", min: 96, hide: 2 },
  { id: "mode", label: "Access", className: "col-access", min: 96, max: 220, hide: 3 },
  { id: "actions", label: "Actions", className: "col-actions", fixed: true },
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
  const containerName = where.name;
  const engine = useActiveKind();
  const { activeInfo } = useEngine();
  const filesSupport = supportOf(activeInfo, "files.local");
  const filesElsewhere = filesSupport?.support === "unsupported" ? filesSupport.reason : null;
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const { confirm } = useUi();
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
  }, [files.data, list.sort, filter]);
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
      ? await open({ directory: true, title: `Choose where to save the ${entry.name} folder` })
      : await save({ defaultPath: entry.name, title: `Save ${entry.name}` });
    if (!destination) return;
    const saved = entry.isDir ? windowsJoin(destination, entry.name) : destination;
    await transfer(`Downloading ${entry.name}…`, () =>
      ops.copyFrom(from, destination, entry.isDir).then(
        () =>
          notify(
            { tone: "ok", title: `Downloaded ${entry.name}`, description: saved, action: { label: "Show in Folder", run: () => void revealItemInDir(saved) } },
            "success",
          ),
        (e: { message: string }) => notify({ tone: "danger", title: `Couldn't download ${entry.name}`, description: e.message }, "failure"),
      ),
    );
  };

  const upload = async (directory: boolean) => {
    const picked = await open({ directory, multiple: true, title: directory ? `Upload folders to ${path}` : `Upload files to ${path}` });
    const sources = picked == null ? [] : Array.isArray(picked) ? picked : [picked];
    if (sources.length === 0) return;
    const noun = directory ? "folder" : "file";
    await transfer(`Uploading ${pluralize(sources.length, noun)}…`, async () => {
      const failures: string[] = [];
      for (const s of sources) {
        await ops.copyTo(s, path).catch((e: { message: string }) => failures.push(`${s}: ${e.message}`));
      }
      void queryClient.invalidateQueries({ queryKey: queryKey(path) });
      if (failures.length === 0) notify({ tone: "ok", title: `Uploaded ${pluralize(sources.length, noun)} to ${path}` }, "success");
      else notify({ tone: "danger", title: `Couldn't upload ${pluralize(failures.length, noun)}`, description: failures.join("\n") }, "failure");
    });
  };

  const remove = async (entry: FileEntry) => {
    const target = join(path, entry.name);
    const ok = await confirm({
      title: `Delete ${entry.name}?`,
      body: entry.isDir
        ? `The ${target} folder and everything in it is deleted from ${containerName}. This can't be undone.`
        : `${target} is deleted from ${containerName}. This can't be undone.`,
      confirmLabel: entry.isDir ? "Delete Folder" : "Delete File",
    });
    if (!ok) return;
    await transfer(`Deleting ${entry.name}…`, () =>
      ops.remove(target).then(
        () => {
          if (selected === entry.name) closeFile();
          void queryClient.invalidateQueries({ queryKey: queryKey(path) });
          notify({ tone: "ok", title: `Deleted ${entry.name}` }, "success");
        },
        (e: { message: string }) => notify({ tone: "danger", title: `Couldn't delete ${entry.name}`, description: e.message }, "failure"),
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
    if (e.defaultPrevented || !(e.target === document.body || frameRef.current?.contains(e.target as Node))) return;
    const typing = isTyping(e.target);
    if (e.altKey && e.key === "ArrowLeft") (e.preventDefault(), back());
    else if (e.altKey && e.key === "ArrowRight") (e.preventDefault(), forward());
    else if (e.altKey && e.key === "ArrowUp") (e.preventDefault(), up());
    else if (e.ctrlKey && e.key.toLowerCase() === "l") (e.preventDefault(), setEditing(true));
    else if (typing) return;
    else if (e.key === "Backspace") (e.preventDefault(), up());
    else if (selected && e.key === "Escape") (e.preventDefault(), closeFile());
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

  if (!running && where.kind === "container") {
    return (
      <EmptyState
        title="Start the container to browse its files"
        actions={
          <Button variant="primary" icon={PlayIcon} onPress={where.onStart}>
            Start
          </Button>
        }
      >
        Quayside reads files through the running container.
      </EmptyState>
    );
  }

  const RootIcon = where.kind === "container" ? Box : HardDrive;
  const crumbs = [...segments(path), ...(selected ? [{ label: selected, path: join(path, selected) }] : [])];
  const current = crumbs.at(-1)?.path ?? "/";
  const folderCount = entries.filter((e) => e.isDir).length;
  const viewingFile = selected !== null && (openEntry !== undefined || files.isPending);
  return (
    <div className="files explorer" ref={frameRef} tabIndex={-1} data-view={viewingFile ? "file" : "folder"}>
      <div className="files-toolbar">
        <IconButton
          variant="default"
          icon={ArrowLeft}
          label="Back"
          tooltip="Back (Alt+←)"
          isDisabled={history.current.back.length === 0}
          onPress={back}
        />
        {editing ? (
          <TextField
            className="files-pathbar"
            aria-label="Go to path"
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
            <Breadcrumbs className="files-path" aria-label="Location">
              <Breadcrumb id="/">
                {current === "/" ? (
                  <span className="files-crumb files-crumb-root" aria-current="location">
                    <RootIcon size={14} aria-hidden="true" />
                    {containerName}
                  </span>
                ) : (
                  <AriaButton className="files-crumb files-crumb-root" aria-label={`${containerName} (top level)`} onPress={() => go("/")}>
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
            <AriaButton className="files-path-edit" aria-label={`Type a path (${shortcutText("Ctrl+L")})`} onPress={() => setEditing(true)}>
              <span aria-hidden="true">Type a path</span>
            </AriaButton>
          </div>
        )}
        {!viewingFile && (
          <>
            <SearchFilter label="Filter this folder" value={filter} onChange={setFilter} placeholder="Filter…" />
            <IconButton
              icon={RefreshCw}
              label="Refresh"
              isDisabled={files.isRefetching}
              onPress={() => void queryClient.invalidateQueries({ queryKey: [engine, "files"] })}
            />
            <ActionMenu
              label="Upload"
              actions={[
                { id: "files", label: "Upload Files…", icon: Upload },
                { id: "folder", label: "Upload a Folder…", icon: FolderUp },
              ]}
              onAction={(id) => void upload(id === "folder")}
              trigger={
                <AriaButton className="btn" isDisabled={busy !== null || !!filesElsewhere}>
                  <Upload size={16} aria-hidden="true" />
                  Upload
                </AriaButton>
              }
            />
          </>
        )}
      </div>

      {filesElsewhere && (
        <Banner tone="info" icon={Info} title="Upload and Download need an engine that reaches this computer's files">
          {filesElsewhere}
        </Banner>
      )}

      <div className="explorer-body">
        {files.isPending ? (
          <SkeletonRows rows={8} label="Loading files" />
        ) : files.error ? (
          <Banner
            tone={files.error.code === "invalidInput" ? "warn" : "danger"}
            icon={TriangleExclamationPoint}
            title={files.error.code === "invalidInput" ? "Folder not found" : "Couldn't list files"}
            actions={
              path !== "/" ? (
                <Button size="sm" onPress={() => go("/")}>
                  Go to Top Level
                </Button>
              ) : (
                <Button size="sm" onPress={() => void files.refetch()}>
                  Try Again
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
                <span className="pager" role="group" aria-label="Files in this folder">
                  <IconButton size="sm" icon={ChevronLeft} label="Previous file" tooltip={prevFile ? `${prevFile.name} ([)` : "Previous file ([)"} isDisabled={!prevFile} onPress={() => flip(prevFile)} />
                  <span className="pager-count" aria-live="polite">
                    <span className="visually-hidden">File </span>
                    <b>{index + 1}</b> of {siblings.length}
                  </span>
                  <IconButton size="sm" icon={ChevronRight} label="Next file" tooltip={nextFile ? `${nextFile.name} (])` : "Next file (])"} isDisabled={!nextFile} onPress={() => flip(nextFile)} />
                </span>
              )
            }
          />
        ) : entries.length === 0 ? (
          filter ? (
            <NoResults what="files or folders" query={filter} onClear={() => setFilter("")} />
          ) : (
            <p className="files-empty">This folder is empty.</p>
          )
        ) : (
          <div className="explorer-list" ref={listRef}>
          <TableFrame ref={layout.ref} {...layout.containerProps}>
            <Table aria-label={`Contents of ${path}`} className="table files-table" sortDescriptor={list.sort} onSortChange={list.setSort} onRowAction={(key) => {
              const entry = entries.find((e) => e.name === key);
              if (entry) activate(entry);
            }}>
              <TableHeader columns={columns} dependencies={[layout.columnProps]}>
                {(col) => (
                  <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className} allowsSorting={col.id !== "actions"} isRowHeader={col.id === "name"}>
                    {col.id === "actions" ? <span className="visually-hidden">{col.label}</span> : col.label}
                  </SortableColumn>
                )}
              </TableHeader>
              <TableBody items={entries.map((e) => ({ ...e, id: e.name }))} dependencies={[columns]}>
                {(entry) => {
                  const type = fileType(entry);
                  const empty = entry.isDir && entry.contents === "empty";
                  return (
                    <Row id={entry.name} columns={columns} className="react-aria-Row files-row" data-dir={entry.isDir || undefined} data-empty={empty || undefined} textValue={entry.name}>
                      {(col) => {
                        switch (col.id) {
                          case "name": {
                            const Icon = type.icon;
                            return (
                              <Cell textValue={entry.name}>
                                <span className="files-name" translate="no" title={`${entry.name} · ${type.label}`}>
                                  <Icon size={16} className="files-icon" data-tone={type.tone} aria-hidden="true" />
                                  <span className="truncate">{entry.name}</span>
                                  {empty && <span className="files-tag">Empty</span>}
                                  {entry.isDir && entry.contents === "unreadable" && <Lock size={12} className="subtle" aria-label="May not be readable" />}
                                  {entry.kind === "link" && <span className="visually-hidden">(link)</span>}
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
                                    label={`Actions for ${entry.name}`}
                                    actions={[
                                      ...(entry.isDir
                                        ? [{ id: "open", label: "Open", icon: FolderOpen, disabled: empty, hint: empty ? "Empty" : undefined }]
                                        : [{ id: "open", label: "Open", icon: Eye }]),
                                      { id: "download", label: entry.isDir ? "Download Folder…" : "Download…", icon: Download, disabled: !!filesElsewhere },
                                      { id: "delete", label: "Delete…", icon: Trash, danger: true, separatorBefore: true },
                                    ]}
                                    onAction={(id) => void (id === "download" ? download(entry) : id === "delete" ? remove(entry) : activate(entry))}
                                    trigger={
                                      <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={`More actions for ${entry.name}`}>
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
          {busy ?? (files.data ? `${pluralize(folderCount, "folder")} · ${pluralize(entries.length - folderCount, "file")}${filter ? ` matching “${filter}”` : ""}` : "")}
        </div>
      )}
    </div>
  );
}
