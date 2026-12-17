import { useQuery, useQueryClient } from "@tanstack/react-query";
import { open, save } from "@tauri-apps/plugin-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { ArrowUp, Download, Ellipsis, File, FileSymlink, Folder, FolderUp, RefreshCw, Trash, TriangleExclamationPoint, Upload } from "lucide-react";
import { useMemo, useState } from "react";
import { Button as AriaButton, Breadcrumb, Breadcrumbs, Cell, Row, Table, TableBody, TableHeader } from "react-aria-components";
import { useSearchParams } from "react-router";
import { api, type ContainerState, type FileEntry } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { formatBytes, formatDateTime, formatRelative, pluralize } from "../lib/format";
import { SortableColumn, sortBy, useListState, useWidth } from "../lib/list";
import { useUi } from "../lib/ui";
import { ActionMenu, Banner, Button, EmptyState, PlayIcon, SkeletonRows } from "./ui";

function join(dir: string, name: string) {
  return dir === "/" ? `/${name}` : `${dir}/${name}`;
}

function parent(path: string) {
  const i = path.lastIndexOf("/");
  return i <= 0 ? "/" : path.slice(0, i);
}

function segments(path: string) {
  const parts = path.split("/").filter(Boolean);
  return [{ label: "/", path: "/" }, ...parts.map((p, i) => ({ label: p, path: `/${parts.slice(0, i + 1).join("/")}` }))];
}

function windowsJoin(dir: string, name: string) {
  return /[\\/]$/.test(dir) ? `${dir}${name}` : `${dir}\\${name}`;
}

const kindIcon = { directory: Folder, link: FileSymlink, file: File, other: File };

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

export function FileBrowser({ target: where }: { target: FilesTarget }) {
  const containerName = where.name;  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const { confirm } = useUi();
  const [params, setParams] = useSearchParams();
  const [busy, setBusy] = useState<string | null>(null);
  const path = params.get("path") || "/";
  const running = where.kind === "volume" || where.state === "running";
  const ops =
    where.kind === "container"
      ? {
          list: (p: string) => api.listFiles(engine, where.id, p),
          copyFrom: (p: string, dest: string, dir: boolean) => api.copyFrom(engine, where.id, p, dest, dir),
          copyTo: (source: string, dir: string) => api.copyTo(engine, where.id, source, dir),
          remove: (p: string) => api.deleteFile(engine, where.id, p),
        }
      : {
          list: (p: string) => api.volumeFiles(engine, where.name, p),
          copyFrom: (p: string, dest: string, dir: boolean) => api.volumeCopyFrom(engine, where.name, p, dest, dir),
          copyTo: (source: string, dir: string) => api.volumeCopyTo(engine, where.name, source, dir),
          remove: (p: string) => api.volumeDeleteFile(engine, where.name, p),
        };

  const go = (next: string) =>
    setParams(
      (p) => {
        p.set("path", next);
        return p;
      },
      { replace: true },
    );

  const key = [engine, "files", where.kind, where.kind === "container" ? where.id : where.name, path];
  const files = useQuery({ queryKey: key, queryFn: () => ops.list(path), enabled: running, staleTime: 5_000 });
  const list = useListState<"name" | "size" | "modified" | "mode">({ sort: "name" });
  const [frameRef, width] = useWidth<HTMLDivElement>();
  const entries = useMemo(() => {
    const sorted = sortBy(files.data ?? [], list.sort, {
      name: (e) => e.name,
      size: (e) => (e.isDir ? null : e.size),
      modified: (e) => e.modified,
      mode: (e) => e.mode,
    });
    // Folders stay grouped first, the way file managers present them.
    return [...sorted.filter((e) => e.isDir), ...sorted.filter((e) => !e.isDir)];
  }, [files.data, list.sort]);
  const columns = useMemo(
    () =>
      [
        { id: "name", label: "Name", min: 0, className: "" },
        { id: "size", label: "Size", min: 420, className: "col-size" },
        { id: "modified", label: "Modified", min: 560, className: "col-created" },
        { id: "mode", label: "Permissions", min: 720, className: "col-mode" },
        { id: "actions", label: "Actions", min: 0, className: "col-actions" },
      ].filter((c) => width >= c.min),
    [width],
  );

  const transfer = async (label: string, work: () => Promise<void>) => {
    setBusy(label);
    try {
      await work();
    } finally {
      setBusy(null);
    }
  };

  const download = async (entry: FileEntry) => {
    const source = join(path, entry.name);
    const destination = entry.isDir
      ? await open({ directory: true, title: `Choose where to save the ${entry.name} folder` })
      : await save({ defaultPath: entry.name, title: `Save ${entry.name}` });
    if (!destination) return;
    const saved = entry.isDir ? windowsJoin(destination, entry.name) : destination;
    await transfer(`Downloading ${entry.name}…`, () =>
      ops.copyFrom(source, destination, entry.isDir).then(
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
      for (const source of sources) {
        await ops.copyTo(source, path).catch((e: { message: string }) => failures.push(`${source}: ${e.message}`));
      }
      void queryClient.invalidateQueries({ queryKey: key });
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
          void queryClient.invalidateQueries({ queryKey: key });
          notify({ tone: "ok", title: `Deleted ${entry.name}` }, "success");
        },
        (e: { message: string }) => notify({ tone: "danger", title: `Couldn't delete ${entry.name}`, description: e.message }, "failure"),
      ),
    );
  };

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
        Berth reads files through the running container.
      </EmptyState>
    );
  }

  return (
    <div className="files" ref={frameRef}>
      <div className="files-toolbar">
        <Button size="sm" variant="quiet" icon={ArrowUp} isDisabled={path === "/"} onPress={() => go(parent(path))} aria-label="Up one folder">
          Up
        </Button>
        <Breadcrumbs className="files-path" aria-label="Folder path">
          {segments(path).map((s) => (
            <Breadcrumb key={s.path} id={s.path}>
              {s.path === path ? (
                <span className="files-crumb" aria-current="location">
                  {s.label}
                </span>
              ) : (
                <AriaButton className="files-crumb" onPress={() => go(s.path)}>
                  {s.label}
                </AriaButton>
              )}
            </Breadcrumb>
          ))}
        </Breadcrumbs>
        <span className="toolbar-spacer" />
        <Button size="sm" variant="quiet" icon={RefreshCw} isPending={files.isRefetching} onPress={() => void files.refetch()} aria-label="Refresh files" />
        <ActionMenu
          label="Upload"
          actions={[
            { id: "files", label: "Upload Files…", icon: Upload },
            { id: "folder", label: "Upload a Folder…", icon: FolderUp },
          ]}
          onAction={(id) => void upload(id === "folder")}
          trigger={
            <AriaButton className="btn btn-sm" isDisabled={busy !== null}>
              <Upload size={16} aria-hidden="true" />
              Upload
            </AriaButton>
          }
        />
      </div>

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
                Go to /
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
      ) : entries.length === 0 ? (
        <p className="files-empty">This folder is empty.</p>
      ) : (
        <div className="table-frame">
          <Table
            aria-label={`Files in ${path}`}
            className="table files-table"
            sortDescriptor={list.sort}
            onSortChange={list.setSort}
            onRowAction={(key) => {
              const entry = entries.find((e) => e.name === key);
              if (!entry) return;
              if (entry.isDir) go(join(path, entry.name));
              else void download(entry);
            }}
          >
            <TableHeader columns={columns}>
              {(col) => (
                <SortableColumn id={col.id} className={col.className} allowsSorting={col.id !== "actions"} isRowHeader={col.id === "name"}>
                  {col.id === "actions" ? <span className="visually-hidden">{col.label}</span> : col.label}
                </SortableColumn>
              )}
            </TableHeader>
            <TableBody items={entries.map((e) => ({ ...e, id: e.name }))} dependencies={[columns]}>
              {(entry) => (
                <Row id={entry.name} columns={columns} className="react-aria-Row files-row" data-dir={entry.isDir || undefined}>
                  {(col) => {
                    switch (col.id) {
                      case "name": {
                        const Icon = kindIcon[entry.kind];
                        return (
                          <Cell textValue={entry.name}>
                            <span className="files-name" translate="no" title={entry.name}>
                              <Icon size={16} className="files-icon" data-kind={entry.isDir ? "directory" : entry.kind} aria-hidden="true" />
                              <span className="truncate">{entry.name}</span>
                              {entry.kind === "link" && <span className="visually-hidden">(link)</span>}
                            </span>
                          </Cell>
                        );
                      }
                      case "size":
                        return (
                          <Cell>
                            <span className="muted num">{entry.isDir ? "—" : formatBytes(entry.size)}</span>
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
                          <Cell>
                            <span className="mono muted">{entry.mode}</span>
                          </Cell>
                        );
                      default:
                        return (
                          <Cell>
                            <span className="cell-actions">
                              <ActionMenu
                                label={`Actions for ${entry.name}`}
                                actions={[
                                  { id: "download", label: entry.isDir ? "Download Folder…" : "Download…", icon: Download },
                                  { id: "delete", label: "Delete…", icon: Trash, danger: true, separatorBefore: true },
                                ]}
                                onAction={(id) => void (id === "download" ? download(entry) : remove(entry))}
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
              )}
            </TableBody>
          </Table>
        </div>
      )}

      <div className="files-foot" role="status">
        {busy ?? (files.data ? `${pluralize(entries.length, "item")} · Open a folder to browse it, or a file to download it.` : "")}
      </div>
    </div>
  );
}
