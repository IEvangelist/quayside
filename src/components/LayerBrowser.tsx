import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { save } from "@tauri-apps/plugin-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { ArrowLeft, ChevronRight, CloudDownload, CornerDownRight, FileWarning, History, Layers, LoaderCircle, SquareDot, SquareMinus, SquarePlus, TriangleExclamationPoint } from "lucide-react";
import { lazy, Suspense, useCallback, useDeferredValue, useEffect, useId, useMemo, useRef, useState, useSyncExternalStore, type CSSProperties, type KeyboardEvent } from "react";
import { ListBox, ListBoxItem, type Key } from "react-aria-components";
import { useLocation, useSearchParams } from "react-router";
import { api, type EngineErrorPayload, type EngineKind, type ImageLayers, type LayerInfo, type LayersProgress, type LayerTree } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { fileType } from "../lib/fileTypes";
import { formatBytes } from "../lib/format";
import { T, useT, type Translate } from "../lib/i18n";
import { shortcutText } from "../lib/platform";
import { useSingleKeys } from "../lib/shortcuts";
import {
  asFileEntry,
  buildFileTree,
  CHANGE,
  changeName,
  describeProgress,
  F,
  isFolder,
  KIND,
  matchTree,
  orderTree,
  resolveLink,
  visibleRows,
  type ChangeName,
  type FileTree,
  type SortKey,
} from "../lib/layers";
import { ExploreMenu } from "./Explorers";
import { FilePreview } from "./FilePreview";
import { NoResults } from "./NoResults";
import { Banner, Button, IconButton, SearchFilter, Segmented, SkeletonRows } from "./ui";

const FileHistory = lazy(() => import("./FileHistory"));

/** Local images up to this size are read as soon as their files are shown; larger ones ask first. */
export const AUTO_READ_BYTES = 1 << 30;
/** Remote layers up to this size download as soon as they're opened; larger ones ask first. */
const AUTO_FETCH_BYTES = 64 << 20;
/** Small layers open with every folder expanded, so their changes are in view at once. */
const EXPAND_ALL_NODES = 400;

// ───────────── Background reads, shared across pages ─────────────

interface LayerJob {
  jobId: string | null;
  status: "running" | "failed" | "cancelled" | "done";
  progress: LayersProgress | null;
  error: EngineErrorPayload | null;
  /** The layers this job reads (remote downloads); empty for a whole local image. */
  layers: string[];
  result: ImageLayers | null;
}

const store = { jobs: new Map<string, LayerJob>(), ready: new Set<string>(), version: 0, listeners: new Set<() => void>() };

function emit() {
  store.version++;
  store.listeners.forEach((l) => l());
}

function setJob(key: string, patch: Partial<LayerJob>) {
  const base: LayerJob = { jobId: null, status: "running", progress: null, error: null, layers: [], result: null };
  store.jobs.set(key, { ...base, ...store.jobs.get(key), ...patch });
  emit();
}

function markReady(ids: string[]) {
  let changed = false;
  for (const id of ids) if (!store.ready.has(id)) (store.ready.add(id), (changed = true));
  if (changed) emit();
}

const subscribe = (listener: () => void) => (store.listeners.add(listener), () => void store.listeners.delete(listener));

/** Re-renders when any layer read or download moves on. */
export function useLayerStore() {
  return useSyncExternalStore(subscribe, () => store.version);
}

const fetchKey = (ids: string[]) => `remote:${ids.join(",")}`;

/** Whether a layer's files can be read now, counting reads that finished since it was listed. */
export const isLayerReady = (l: LayerInfo) => l.ready || store.ready.has(l.diffId);
/** The read of a whole local image, if one started. */
export const localLayerJob = (engine: EngineKind, imageId: string) => store.jobs.get(`local:${engine}:${imageId}`);
/** The download of exactly these remote layers, if one started. */
export const remoteLayerJob = (ids: string[]) => store.jobs.get(fetchKey(ids));

/** Images whose layers are on screen right now; their reads finish without a toast. */
const watching = new Map<string, number>();
const onScreen = (reference: string) => () => (watching.get(reference) ?? 0) > 0 && document.visibilityState === "visible";

export function useWatching(reference: string) {
  useEffect(() => {
    watching.set(reference, (watching.get(reference) ?? 0) + 1);
    return () => {
      const left = (watching.get(reference) ?? 1) - 1;
      if (left > 0) watching.set(reference, left);
      else watching.delete(reference);
    };
  }, [reference]);
}

export function fetching(diffId: string) {
  for (const job of store.jobs.values()) if (job.status === "running" && job.layers.includes(diffId)) return job;
  return null;
}

/** Starts reads and downloads as Activity jobs, so they keep going when you leave the page. */
export function useLayerJobs() {
  const t = useT();
  const { runTask } = useActivity();
  const queryClient = useQueryClient();

  const readLocal = useCallback(
    (engine: EngineKind, imageId: string, reference: string, expected: number) => {
      const key = `local:${engine}:${imageId}`;
      if (store.jobs.get(key)?.status === "running") return;
      setJob(key, { status: "running", progress: null, error: null, jobId: null, result: null });
      let last = "";
      runTask(
        engine,
        t("layerBrowser.read.task", "Read the files in {{reference}}", { reference }),
        (jobId, onOutput) => {
          setJob(key, { jobId });
          return api
            .layersLocal(engine, imageId, reference, expected, jobId, (progress) => {
              markReady(progress.ready);
              setJob(key, { progress });
              const line = describeProgress(progress, false);
              if (line !== last) onOutput((last = line));
            })
            .then((result) => {
              markReady(result.layers.map((l) => l.diffId));
              setJob(key, { status: "done", result });
              queryClient.setQueryData(["layers", "cached", imageId], result);
            })
            .catch((error: EngineErrorPayload) => {
              setJob(key, { status: error.code === "cancelled" ? "cancelled" : "failed", error });
              throw error;
            });
        },
        {
          title: t("layerBrowser.read.done", "The files in {{reference}} are ready", { reference }),
          invalidate: [],
          quiet: onScreen(reference),
          action: { label: t("layerBrowser.browseFiles", "Browse Files"), href: `/images/${encodeURIComponent(reference)}?tab=layers` },
        },
      );
    },
    [runTask, queryClient, t],
  );

  const fetchRemote = useCallback(
    (engine: EngineKind, reference: string, layers: LayerInfo[], href: string) => {
      const ids = layers.map((l) => l.diffId);
      const key = fetchKey(ids);
      if (store.jobs.get(key)?.status === "running") return;
      setJob(key, { status: "running", progress: null, error: null, jobId: null, layers: ids, result: null });
      let last = "";
      runTask(
        engine,
        t("layerBrowser.fetch.task", { "=1": "Download a layer of {{reference}}", other: "Download {{count}} layers of {{reference}}" }, { count: layers.length, reference }),
        (jobId, onOutput) => {
          setJob(key, { jobId });
          return api
            .layersFetch(reference, layers.map((l) => ({ blob: l.blob ?? "", diffId: l.diffId, size: l.size })), jobId, (progress) => {
              markReady(progress.ready);
              setJob(key, { progress });
              const line = describeProgress(progress, false);
              if (line !== last) onOutput((last = line));
            })
            .then(() => {
              markReady(ids);
              setJob(key, { status: "done" });
            })
            .catch((error: EngineErrorPayload) => {
              setJob(key, { status: error.code === "cancelled" ? "cancelled" : "failed", error });
              throw error;
            });
        },
        {
          title: t("layerBrowser.fetch.done", { "=1": "Downloaded a layer of {{reference}}", other: "Downloaded {{count}} layers of {{reference}}" }, { count: layers.length, reference }),
          invalidate: [],
          quiet: onScreen(reference),
          action: { label: t("layerBrowser.browseFiles", "Browse Files"), href },
        },
      );
    },
    [runTask, t],
  );

  return { readLocal, fetchRemote };
}

// ───────────── Pieces ─────────────

/** A Dockerfile instruction with its keyword set apart, as on the Builds page. */
export function Instruction({ text }: { text: string }) {
  const m = /^([A-Z]+)(\s[\s\S]*)?$/.exec(text);
  if (!m) return <>{text}</>;
  return (
    <>
      <span className="step-keyword">{m[1]}</span>
      {m[2]}
    </>
  );
}

const CHANGE_ICON: Record<ChangeName, typeof SquarePlus> = { added: SquarePlus, modified: SquareDot, removed: SquareMinus };

function changeLabel(t: Translate, change: ChangeName): string {
  switch (change) {
    case "added":
      return t("layerBrowser.change.added", "Added");
    case "modified":
      return t("layerBrowser.change.modified", "Modified");
    case "removed":
      return t("layerBrowser.change.removed", "Removed");
  }
}

/** Added, modified or removed: a shape and a word, tinted, never color alone. */
export function ChangeMark({ change }: { change: ChangeName }) {
  const t = useT();
  const Icon = CHANGE_ICON[change];
  return (
    <span className="change-mark" data-change={change}>
      <Icon size={12} aria-hidden="true" />
      {changeLabel(t, change)}
    </span>
  );
}

function shortDigest(digest: string) {
  return digest.replace(/^sha256:/, "").slice(0, 12);
}

export function ProgressBar({ progress }: { progress: LayersProgress | null }) {
  const t = useT();
  const fraction = progress && progress.total > 0 ? Math.min(1, (progress.done + (progress.size ? Math.min(1, progress.bytes / progress.size) : 0)) / progress.total) : null;
  return (
    <div className={fraction == null ? "progress progress-indeterminate layer-progress" : "progress layer-progress"}>
      <div
        className="progress-track"
        role="progressbar"
        aria-label={t("layerBrowser.progress", "Progress")}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={fraction == null ? undefined : Math.round(fraction * 100)}
      >
        <div className="progress-fill" style={fraction == null ? undefined : { transform: `scaleX(${fraction})` }} />
      </div>
    </div>
  );
}

/** A centered note in the files pane: what's happening or what to do next. */
export function PaneNote({ title, children, actions, busy }: { title: string; children?: React.ReactNode; actions?: React.ReactNode; busy?: boolean }) {
  return (
    <div className="layer-note" role="status">
      {busy ? <LoaderCircle size={20} className="lamp-spin subtle" aria-hidden="true" /> : <Layers size={20} className="subtle" aria-hidden="true" />}
      <p className="layer-note-title">{title}</p>
      {children && <div className="layer-note-body">{children}</div>}
      {actions && <div className="layer-note-actions">{actions}</div>}
    </div>
  );
}

// ───────────── Layer list ─────────────

function LayerList({
  info,
  selected,
  onSelect,
  isReady,
  reading,
}: {
  info: ImageLayers;
  selected: number;
  onSelect: (layer: number) => void;
  isReady: (l: LayerInfo) => boolean;
  reading: (l: LayerInfo) => boolean;
}) {
  const t = useT();
  const largest = Math.max(1, ...info.layers.map((l) => l.size));
  const total = info.layers.reduce((sum, l) => sum + l.size, 0);
  const configOnly = info.steps.flatMap((s, i) => (s.layer == null ? [`step-${i}`] : []));
  return (
    <aside className="layer-steps" aria-label={t("layerBrowser.layers.label", "Layers")}>
      <p className="layer-steps-head">
        <span>{t("layerBrowser.layers.count", { one: "{{count}} layer", other: "{{count}} layers" }, { count: info.layers.length })}</span>
        {total > 0 && <span className="num">{info.remote ? t("layerBrowser.layers.toDownload", "{{size}} to download", { size: formatBytes(total) }) : formatBytes(total)}</span>}
      </p>
      <ListBox
        className="layer-step-list"
        aria-label={t("layerBrowser.layers.listLabel", "Layers of {{reference}}, base first", { reference: info.reference })}
        selectionMode="single"
        selectionBehavior="replace"
        disallowEmptySelection
        selectedKeys={[`layer-${selected}`]}
        disabledKeys={configOnly}
        onSelectionChange={(keys) => {
          const key = [...(keys as Set<Key>)][0];
          if (typeof key === "string" && key.startsWith("layer-")) onSelect(Number(key.slice(6)));
        }}
      >
        {info.steps.map((step, i) => {
          if (step.layer == null) {
            return (
              <ListBoxItem key={`step-${i}`} id={`step-${i}`} className="layer-step" data-config textValue={step.instruction}>
                <span className="layer-step-index" aria-hidden="true" />
                <code className="layer-step-text mono truncate" title={step.instruction} translate="no">
                  <Instruction text={step.instruction} />
                </code>
                <span className="layer-step-tag">{t("layerBrowser.layers.noFiles", "No files")}</span>
              </ListBoxItem>
            );
          }
          const layer = info.layers[step.layer];
          const ready = isReady(layer);
          const busy = !ready && reading(layer);
          const position = String(step.layer + 1);
          const label = step.instruction || t("layerBrowser.layers.layer", "Layer {{number}}", { number: position });
          return (
            <ListBoxItem key={`layer-${step.layer}`} id={`layer-${step.layer}`} className="layer-step" textValue={t("layerBrowser.layers.itemText", "Layer {{number}}: {{label}}", { number: position, label })}>
              <span className="layer-step-index num">{step.layer + 1}</span>
              <span className="layer-step-body">
                <code className="layer-step-text mono clamp-2" title={step.instruction || undefined} translate="no">
                  {step.instruction ? <Instruction text={step.instruction} /> : <span className="subtle">{t("layerBrowser.layers.layer", "Layer {{number}}", { number: position })}</span>}
                </code>
                <span className="layer-step-meta">
                  <span className="mono" title={layer.diffId} translate="no">
                    {shortDigest(layer.diffId)}
                  </span>
                  {busy ? (
                    <span className="layer-step-state">
                      <LoaderCircle size={12} className="lamp-spin" aria-hidden="true" />
                      {info.remote ? t("layerBrowser.layers.downloading", "Downloading") : t("layerBrowser.layers.reading", "Reading")}
                    </span>
                  ) : (
                    !ready &&
                    info.remote && (
                      <span className="layer-step-state">
                        <CloudDownload size={12} aria-hidden="true" />
                        {t("layerBrowser.layers.notDownloaded", "Not downloaded")}
                      </span>
                    )
                  )}
                </span>
              </span>
              <span className="layer-step-size num">
                <span className="layer-step-bar" style={{ inlineSize: `${Math.max(layer.size ? 4 : 0, (layer.size / largest) * 100)}%` }} aria-hidden="true" />
                <span>{layer.size ? formatBytes(layer.size) : "—"}</span>
              </span>
            </ListBoxItem>
          );
        })}
      </ListBox>
    </aside>
  );
}

// ───────────── File tree ─────────────

function TreeView({
  tree,
  rows,
  open,
  active,
  chosen,
  label,
  onActive,
  onToggle,
  onOpen,
  onHistory,
  posInSet,
}: {
  tree: FileTree;
  rows: number[];
  open: (i: number) => boolean;
  active: number;
  /** Whether the active row was chosen, rather than just where the keyboard starts. */
  chosen: boolean;
  label: string;
  onActive: (i: number) => void;
  onToggle: (i: number, open: boolean) => void;
  onOpen: (i: number) => void;
  /** Shows the layers that touched a row's path, beside that row. */
  onHistory: (i: number, row: HTMLElement) => void;
  posInSet: (i: number) => [number, number];
}) {
  const id = useId();
  const t = useT();
  const singleKeys = useSingleKeys();
  const scroller = useRef<HTMLDivElement>(null);
  const virtual = useVirtualizer({ count: rows.length, getScrollElement: () => scroller.current, estimateSize: () => 32, overscan: 16 });
  const activeRow = Math.max(0, rows.indexOf(active));
  useEffect(() => {
    if (rows.length) virtual.scrollToIndex(activeRow, { align: "auto" });
  }, [activeRow, rows.length, virtual]);

  const move = (to: number) => {
    const row = Math.max(0, Math.min(rows.length - 1, to));
    if (rows[row] !== undefined) onActive(rows[row]);
  };
  const pageRows = Math.max(1, Math.floor((scroller.current?.clientHeight ?? 320) / 32) - 1);
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const i = rows[activeRow];
    if (i === undefined) return;
    const folder = isFolder(tree, i);
    const handled = () => e.preventDefault();
    // H shows the path's history. Alt+H does too, and still works while one-key shortcuts are off (WCAG 2.1.4).
    const history = e.key.toLowerCase() === "h" || (e.altKey && e.code === "KeyH");
    if (history && !e.ctrlKey && !e.metaKey && (e.altKey || singleKeys)) {
      handled();
      const row = document.getElementById(`${id}-${i}`);
      if (row) onHistory(i, row);
      return;
    }
    switch (e.key) {
      case "ArrowDown":
        return handled(), move(activeRow + 1);
      case "ArrowUp":
        return handled(), move(activeRow - 1);
      case "Home":
        return handled(), move(0);
      case "End":
        return handled(), move(rows.length - 1);
      case "PageDown":
        return handled(), move(activeRow + pageRows);
      case "PageUp":
        return handled(), move(activeRow - pageRows);
      case "ArrowRight":
        handled();
        if (folder && !open(i)) onToggle(i, true);
        else if (folder) move(activeRow + 1);
        return;
      case "ArrowLeft": {
        handled();
        if (folder && open(i)) return onToggle(i, false);
        const parent = tree.nodes[i][F.parent];
        if (parent >= 0) onActive(parent);
        return;
      }
      case "Enter":
      case " ":
        handled();
        if (folder) onToggle(i, !open(i));
        else onOpen(i);
        return;
    }
  };

  return (
    <div
      ref={scroller}
      className="tree"
      role="tree"
      aria-label={label}
      aria-describedby={`${id}-keys`}
      aria-keyshortcuts={singleKeys ? "H Alt+H" : "Alt+H"}
      tabIndex={0}
      aria-activedescendant={rows.length ? `${id}-${rows[activeRow]}` : undefined}
      onKeyDown={onKeyDown}
    >
      <span id={`${id}-keys`} hidden>
        {singleKeys
          ? t("layerBrowser.tree.keys", "Press H for the history of the selected path.")
          : t("layerBrowser.tree.keysAlt", "Press {{key}} for the history of the selected path.", { key: shortcutText("Alt+H") })}
      </span>
      <div className="tree-canvas" style={{ blockSize: `${virtual.getTotalSize()}px` }}>
        {virtual.getVirtualItems().map((item) => {
          const i = rows[item.index];
          const node = tree.nodes[i];
          const folder = isFolder(tree, i);
          const expanded = folder && open(i);
          const change = changeName(node[F.change]);
          const kind = node[F.kind];
          const entry = asFileEntry(node, folder);
          const type = fileType(entry);
          const Icon = type.icon;
          const [pos, size] = posInSet(i);
          return (
            <div
              key={i}
              id={`${id}-${i}`}
              ref={virtual.measureElement}
              data-index={item.index}
              role="treeitem"
              aria-level={tree.depth[i] + 1}
              aria-expanded={folder ? expanded : undefined}
              aria-selected={chosen && i === active}
              aria-posinset={pos}
              aria-setsize={size}
              className="tree-row"
              data-active={i === active || undefined}
              data-selected={(chosen && i === active) || undefined}
              data-change={change ?? undefined}
              data-folder={folder || undefined}
              style={{ transform: `translateY(${item.start}px)`, "--depth": tree.depth[i] } as CSSProperties}
              onClick={() => {
                onActive(i);
                if (folder) onToggle(i, !expanded);
                else onOpen(i);
              }}
            >
              <ChevronRight size={14} className="tree-chevron" data-open={expanded || undefined} data-hidden={!folder || undefined} aria-hidden="true" />
              <Icon size={16} className="files-icon" data-tone={type.tone} aria-hidden="true" />
              <span className="tree-name truncate" translate="no" title={tree.path(i)}>
                {node[F.name]}
              </span>
              {kind === KIND.symlink && node[F.link] && (
                <span className="tree-link mono truncate" translate="no" title={node[F.link]}>
                  <CornerDownRight size={12} aria-hidden="true" />
                  {node[F.link]}
                </span>
              )}
              {change && <ChangeMark change={change} />}
              <span className="tree-size num">{kind === KIND.dir || folder || kind === KIND.file ? formatBytes(node[F.size]) : ""}</span>
              {/* Keyboard users press H on the row; this is the pointer's way in. */}
              <span
                className="tree-history"
                aria-hidden="true"
                title={singleKeys ? t("layerBrowser.tree.history", "History (H)") : t("layerBrowser.tree.historyAlt", "History ({{key}})", { key: shortcutText("Alt+H") })}
                onClick={(e) => {
                  e.stopPropagation();
                  onActive(i);
                  const row = e.currentTarget.closest<HTMLElement>(".tree-row");
                  if (row) onHistory(i, row);
                }}
              >
                <History size={14} />
              </span>
            </div>
          );
        })}
      </div>
    </div>
  );
}

// ───────────── The browser ─────────────

export type LayerSource =
  | { kind: "local"; imageId: string; reference: string; diffIds: string[]; sizeBytes: number | null }
  | { kind: "remote"; reference: string; platform: string | null };

function Totals({ tree, merged }: { tree: LayerTree; merged: boolean }) {
  const t = useT();
  const totals = tree.totals;
  const parts: string[] = [];
  if (totals.added) parts.push(t("layerBrowser.totals.added", { one: "{{count}} added ({{size}})", other: "{{count}} added ({{size}})" }, { count: totals.added, size: formatBytes(totals.addedBytes) }));
  if (totals.modified) parts.push(t("layerBrowser.totals.modified", { one: "{{count}} modified ({{size}})", other: "{{count}} modified ({{size}})" }, { count: totals.modified, size: formatBytes(totals.modifiedBytes) }));
  if (totals.removed) parts.push(t("layerBrowser.totals.removed", { one: "{{count}} removed", other: "{{count}} removed" }, { count: totals.removed }));
  const changes = parts.length ? parts.join(" · ") : tree.baseline ? t("layerBrowser.totals.noChanges", "No file changes") : null;
  return (
    <p className="layer-totals" aria-live="polite">
      <span className="num">{t("layerBrowser.totals.files", { one: "{{count}} file · {{size}}", other: "{{count}} files · {{size}}" }, { count: totals.files, size: formatBytes(totals.bytes) })}</span>
      {changes && <span className="visually-hidden">. </span>}
      {changes && <span>{merged ? t("layerBrowser.totals.thisLayer", "This layer: {{changes}}", { changes }) : changes}</span>}
    </p>
  );
}

export function LayerBrowser({ source }: { source: LayerSource }) {
  const t = useT();
  useLayerStore();
  useWatching(source.reference);
  const engine = useActiveKind();
  const { notify, cancel } = useActivity();
  const jobs = useLayerJobs();
  const [params, setParams] = useSearchParams();
  const location = useLocation();
  const here = location.pathname + location.search;
  const local = source.kind === "local";
  const reference = source.reference;

  const cached = useQuery({
    queryKey: ["layers", "cached", local ? source.imageId : ""],
    queryFn: () => api.layersCached(local ? source.imageId : ""),
    enabled: local,
    staleTime: 30_000,
  });
  const remote = useQuery({
    queryKey: ["layers", "remote", reference, source.kind === "remote" ? source.platform : null],
    queryFn: () => api.layersRemote(reference, source.kind === "remote" ? source.platform : null),
    enabled: !local,
    staleTime: 5 * 60_000,
    retry: false,
  });

  const localKey = local ? `local:${engine}:${source.imageId}` : "";
  const localJob = local ? store.jobs.get(localKey) : undefined;
  const placeholder = useMemo<ImageLayers | null>(
    () =>
      source.kind === "local"
        ? {
            reference: source.reference,
            digest: source.imageId,
            platform: null,
            platforms: [],
            layers: source.diffIds.map((diffId) => ({ diffId, size: 0, blob: null, mediaType: null, ready: false })),
            steps: source.diffIds.map((_, i) => ({ instruction: "", created: null, layer: i })),
            remote: false,
          }
        : null,
    [source],
  );
  const info: ImageLayers | null = local ? (localJob?.result ?? cached.data ?? (cached.isSuccess ? placeholder : null)) : (remote.data ?? null);
  const isReady = useCallback((l: LayerInfo) => l.ready || store.ready.has(l.diffId), []);
  const complete = !!info && info.layers.length > 0 && info.layers.every(isReady);
  const localRunning = localJob?.status === "running";
  const tooBigToAuto = local && (source.sizeBytes ?? 0) > AUTO_READ_BYTES;

  const startLocal = useCallback(() => {
    if (source.kind === "local") jobs.readLocal(engine, source.imageId, reference, source.diffIds.length);
  }, [source, jobs, engine, reference]);
  useEffect(() => {
    if (local && cached.isSuccess && !complete && !localJob && !tooBigToAuto) startLocal();
  }, [local, cached.isSuccess, complete, localJob, tooBigToAuto, startLocal]);

  // Where you are, kept in the URL: the layer, the view, and an open file.
  const layerCount = info?.layers.length ?? 0;
  const requested = Number(params.get("layer"));
  const selected = layerCount === 0 ? 0 : Number.isInteger(requested) && requested >= 1 && requested <= layerCount ? requested - 1 : layerCount - 1;
  // Local images default to the whole filesystem; remote ones to one layer, so nothing
  // downloads until a layer is opened.
  const files = params.get("files");
  const merged = files === "all" || (local && files !== "layer");
  const openPath = params.get("open");
  const setParam = (patch: Record<string, string | null>) =>
    setParams(
      (p) => {
        for (const [k, v] of Object.entries(patch)) v === null ? p.delete(k) : p.set(k, v);
        return p;
      },
      { replace: true },
    );

  const layers = info?.layers ?? [];
  const chain = layers.slice(0, selected + 1).map((l) => l.diffId);
  const current = layers[selected];
  const below = layers.slice(0, selected);
  const missingBelow = below.filter((l) => !isReady(l));
  const currentReady = !!current && isReady(current);
  const canTree = currentReady && (!merged || missingBelow.length === 0);
  const tree = useQuery({
    queryKey: ["layers", "tree", chain.join(","), selected, merged, missingBelow.length === 0],
    queryFn: () => api.layerTree(chain, selected, merged),
    enabled: canTree,
    staleTime: Infinity,
    gcTime: 2 * 60_000,
    placeholderData: (previous) => previous,
    retry: false,
  });
  const showingTree = canTree && tree.data;

  // Remote layers download when they're opened, unless they're big enough to ask first.
  const autoFetched = useRef(new Set<string>());
  useEffect(() => {
    if (local || !info || !current || currentReady || fetching(current.diffId) || autoFetched.current.has(current.diffId)) return;
    if (current.size > AUTO_FETCH_BYTES) return;
    autoFetched.current.add(current.diffId);
    jobs.fetchRemote(engine, reference, [current], here);
  }, [local, info, current, currentReady, jobs, engine, reference, here]);

  const fileTree = useMemo(() => (tree.data ? buildFileTree(tree.data.nodes) : null), [tree.data]);
  const [sort, setSort] = useState<SortKey>("name");
  const order = useMemo(() => (fileTree ? orderTree(fileTree, sort) : null), [fileTree, sort]);
  const [filter, setFilter] = useState("");
  const query = useDeferredValue(filter);
  const marks = useMemo(() => (fileTree ? matchTree(fileTree, query) : null), [fileTree, query]);
  const index = useMemo(() => {
    const map = new Map<string, number>();
    if (fileTree) for (let i = 0; i < fileTree.nodes.length; i++) map.set(fileTree.path(i), i);
    return map;
  }, [fileTree]);

  // Open folders are remembered by path, so they stay open as you move between layers.
  const [openPaths, setOpenPaths] = useState<Set<string>>(() => new Set());
  const expandAll = !!fileTree && fileTree.nodes.length <= EXPAND_ALL_NODES && !merged;
  const [collapsed, setCollapsed] = useState<Set<string>>(() => new Set());
  const isOpen = useCallback(
    (i: number) => {
      if (!fileTree) return false;
      const path = fileTree.path(i);
      return expandAll ? !collapsed.has(path) : openPaths.has(path);
    },
    [fileTree, expandAll, collapsed, openPaths],
  );
  const openSet = useMemo(() => {
    const set = new Set<number>();
    if (fileTree) for (let i = 0; i < fileTree.nodes.length; i++) if (isFolder(fileTree, i) && isOpen(i)) set.add(i);
    return set;
  }, [fileTree, isOpen]);
  const rows = useMemo(() => (order ? visibleRows(order, openSet, marks) : []), [order, openSet, marks]);
  const toggle = (i: number, next: boolean) => {
    if (!fileTree) return;
    const path = fileTree.path(i);
    const update = (set: Set<string>, add: boolean) => {
      const copy = new Set(set);
      if (add) copy.add(path);
      else copy.delete(path);
      return copy;
    };
    if (expandAll) setCollapsed((s) => update(s, !next));
    else setOpenPaths((s) => update(s, next));
  };

  const [activePath, setActivePath] = useState<string | null>(null);
  const active = (activePath !== null ? index.get(activePath) : undefined) ?? rows[0] ?? -1;
  const setActive = (i: number) => fileTree && setActivePath(fileTree.path(i));
  const posInSet = (i: number): [number, number] => {
    if (!fileTree || !order) return [1, 1];
    const p = fileTree.nodes[i][F.parent];
    const siblings = (p < 0 ? order.roots : order.children[p]) ?? [];
    const shown = marks ? siblings.filter((s) => marks[s] !== 0) : siblings;
    return [shown.indexOf(i) + 1, shown.length];
  };

  const treeFocus = useRef<HTMLDivElement>(null);
  const [historyPath, setHistoryPath] = useState<string | null>(null);
  const historyAnchor = useRef<HTMLElement | null>(null);
  const fileHistoryAnchor = useRef<HTMLSpanElement>(null);
  const showHistory = (path: string, anchor: HTMLElement | null) => {
    historyAnchor.current = anchor;
    setHistoryPath(path);
  };
  const openNode = openPath !== null ? index.get(openPath) : undefined;
  const closeFile = () => {
    setParam({ open: null });
    requestAnimationFrame(() => treeFocus.current?.querySelector<HTMLElement>(".tree")?.focus({ preventScroll: true }));
  };
  const openFile = (i: number) => {
    if (!fileTree) return;
    setActive(i);
    setParam({ open: fileTree.path(i) });
  };
  const reveal = (path: string) => {
    if (!focusPath(path)) return false;
    setParam({ open: null });
    return true;
  };
  const focusPath = (path: string) => {
    const i = index.get(path);
    if (i === undefined || !fileTree) return false;
    setOpenPaths((s) => {
      const next = new Set(s);
      for (let p = fileTree.nodes[i][F.parent]; p >= 0; p = fileTree.nodes[p][F.parent]) next.add(fileTree.path(p));
      return next;
    });
    setCollapsed(new Set());
    setFilter("");
    setActivePath(path);
    return true;
  };

  // Other views link here with `reveal`: once the files are in, select that path and drop the param.
  const revealPath = params.get("reveal");
  useEffect(() => {
    if (revealPath === null || !fileTree || tree.isPlaceholderData) return;
    if (focusPath(revealPath)) requestAnimationFrame(() => treeFocus.current?.querySelector<HTMLElement>(".tree")?.focus({ preventScroll: true }));
    setParam({ reveal: null, open: null });
  }, [revealPath, fileTree, tree.isPlaceholderData]); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    if (openPath === null) return;
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (e.key === "Escape" && !e.defaultPrevented && !(e.target instanceof HTMLInputElement)) {
        e.preventDefault();
        closeFile();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  const download = async (path: string, diffId: string) => {
    const name = path.split("/").pop() || "file";
    const destination = await save({ defaultPath: name, title: t("layerBrowser.save.dialogTitle", "Save {{name}}", { name }) });
    if (!destination) return;
    await api.layerFileSave(diffId, path, destination).then(
      () =>
        notify(
          {
            tone: "ok",
            title: t("layerBrowser.save.done", "Saved {{name}}", { name }),
            description: destination,
            action: { label: t("layerBrowser.save.showInFolder", "Show in Folder"), run: () => void revealItemInDir(destination) },
          },
          "success",
        ),
      (e: { message: string }) => notify({ tone: "danger", title: t("layerBrowser.save.failed", "Couldn't save {{name}}", { name }), description: e.message }, "failure"),
    );
  };

  // ───── Rendering ─────

  if (!local && remote.error) {
    return (
      <Banner
        tone="danger"
        icon={TriangleExclamationPoint}
        title={t("layerBrowser.error.read", "Couldn't read {{reference}}", { reference })}
        actions={<Button size="sm" onPress={() => void remote.refetch()}>{t("layerBrowser.retry", "Try Again")}</Button>}
      >
        {remote.error.message}
      </Banner>
    );
  }
  if (!info) return <SkeletonRows rows={8} label={t("layerBrowser.loading.layers", "Loading layers")} />;
  if (info.layers.length === 0) {
    return <PaneNote title={t("layerBrowser.noLayers.title", "This image has no layers")}>{t("layerBrowser.noLayers.body", "It's made of configuration only, so there are no files to show.")}</PaneNote>;
  }

  const fetchJob = current ? fetching(current.diffId) : null;
  const missingAll = [...missingBelow, ...(currentReady ? [] : [current])];
  const missingBytes = missingAll.reduce((sum, l) => sum + l.size, 0);
  const fetchMissing = () => jobs.fetchRemote(engine, reference, missingAll, here);
  const failedFetch = current ? store.jobs.get(fetchKey([current.diffId])) : undefined;

  const body = () => {
    if (local && !complete && !currentReady) {
      if (localRunning) {
        return (
          <PaneNote
            busy
            title={describeProgress(localJob?.progress)}
            actions={
              localJob?.jobId && (
                <Button size="sm" onPress={() => cancel(localJob.jobId!)}>
                  {t("layerBrowser.cancel", "Cancel")}
                </Button>
              )
            }
          >
            <ProgressBar progress={localJob?.progress ?? null} />
            <p>{t("layerBrowser.local.reading", "Quayside exports the image through the engine and reads each layer once. Layers appear as soon as they're read.")}</p>
          </PaneNote>
        );
      }
      if (localJob?.status === "failed") {
        return (
          <Banner
            tone="danger"
            icon={TriangleExclamationPoint}
            title={t("layerBrowser.local.failed", "Couldn't read this image's files")}
            actions={<Button size="sm" onPress={startLocal}>{t("layerBrowser.retry", "Try Again")}</Button>}
          >
            {localJob.error?.message}
          </Banner>
        );
      }
      if (!cached.isSuccess) return <SkeletonRows rows={8} label={t("layerBrowser.loading.layers", "Loading layers")} />;
      return (
        <PaneNote
          title={t("layerBrowser.local.prompt.title", "Read this image's files")}
          actions={
            <Button variant="primary" onPress={startLocal}>
              {t("layerBrowser.local.prompt.read", "Read Files")}
            </Button>
          }
        >
          {localJob?.status === "cancelled"
            ? t("layerBrowser.local.prompt.cancelled", "Reading stopped. Start again whenever you're ready.")
            : t("layerBrowser.local.prompt.body", "Quayside exports the image ({{size}}) through the engine and reads each layer once, without running it.", {
                size: formatBytes(source.kind === "local" ? source.sizeBytes : null),
              })}
        </PaneNote>
      );
    }
    if (!local && !currentReady) {
      if (fetchJob) {
        return (
          <PaneNote busy title={describeProgress(fetchJob.progress)} actions={fetchJob.jobId && <Button size="sm" onPress={() => cancel(fetchJob.jobId!)}>{t("layerBrowser.cancel", "Cancel")}</Button>}>
            <ProgressBar progress={fetchJob.progress} />
          </PaneNote>
        );
      }
      if (failedFetch?.status === "failed") {
        return (
          <Banner
            tone="danger"
            icon={TriangleExclamationPoint}
            title={t("layerBrowser.remote.failed", "Couldn't download this layer")}
            actions={<Button size="sm" onPress={fetchMissing}>{t("layerBrowser.retry", "Try Again")}</Button>}
          >
            {failedFetch.error?.message}
          </Banner>
        );
      }
      return (
        <PaneNote
          title={t("layerBrowser.remote.prompt.title", "This layer is {{size}} to download", { size: formatBytes(current.size) })}
          actions={
            <Button variant="primary" icon={CloudDownload} onPress={() => jobs.fetchRemote(engine, reference, [current], here)}>
              {t("layerBrowser.remote.prompt.download", "Download Layer")}
            </Button>
          }
        >
          {t("layerBrowser.remote.prompt.body", "Quayside reads it straight from the registry, without pulling the image, and keeps it for next time.")}
        </PaneNote>
      );
    }
    if (merged && missingBelow.length > 0) {
      const busy = missingBelow.some((l) => fetching(l.diffId)) || localRunning;
      return (
        <PaneNote
          busy={busy}
          title={
            busy
              ? t("layerBrowser.merged.reading", "Reading the layers below this one…")
              : t("layerBrowser.merged.needs", { one: "Everything up to here needs {{count}} more layer", other: "Everything up to here needs {{count}} more layers" }, { count: missingBelow.length })
          }
          actions={
            !busy &&
            !local && (
              <>
                <Button onPress={() => setParam({ files: "layer" })}>{t("layerBrowser.merged.thisLayerOnly", "Show This Layer Only")}</Button>
                <Button variant="primary" icon={CloudDownload} onPress={fetchMissing}>
                  {t("layerBrowser.downloadLayers", { one: "Download {{count}} Layer ({{size}})", other: "Download {{count}} Layers ({{size}})" }, { count: missingBelow.length, size: formatBytes(missingBytes) })}
                </Button>
              </>
            )
          }
        >
          {busy
            ? describeProgress((missingBelow.map((l) => fetching(l.diffId)).find(Boolean) ?? localJob)?.progress)
            : t("layerBrowser.merged.body", "The merged view combines every layer from the base up, so it needs them all.")}
        </PaneNote>
      );
    }
    if (tree.error && !tree.data) {
      return (
        <Banner
          tone="danger"
          icon={TriangleExclamationPoint}
          title={t("layerBrowser.tree.failed", "Couldn't show these files")}
          actions={<Button size="sm" onPress={() => void tree.refetch()}>{t("layerBrowser.retry", "Try Again")}</Button>}
        >
          {tree.error.message}
        </Banner>
      );
    }
    if (!showingTree || !fileTree) return <SkeletonRows rows={10} label={t("layerBrowser.loading.files", "Loading files")} />;

    if (openNode !== undefined) {
      const node = fileTree.nodes[openNode];
      const path = fileTree.path(openNode);
      const dir = path.slice(0, path.lastIndexOf("/")) || "/";
      const layerOf = node[F.layer];
      const diffId = layerOf >= 0 ? chain[layerOf] : current.diffId;
      if (node[F.change] === CHANGE.removed) {
        return (
          <PaneNote
            title={t("layerBrowser.removed.title", "{{name}} was removed by this layer", { name: node[F.name] })}
            actions={
              layerOf >= 0 && (
                <Button onPress={() => setParam({ layer: String(layerOf + 1), files: "all" })}>
                  {t("layerBrowser.removed.show", "Show in Layer {{number}}", { number: String(layerOf + 1) })}
                </Button>
              )
            }
          >
            {layerOf >= 0
              ? t("layerBrowser.removed.from", "It came from layer {{number}}. Its contents are still in that layer, so the image still carries them.", { number: String(layerOf + 1) })
              : t("layerBrowser.removed.unknown", "Read the layers below this one to see where it came from.")}
          </PaneNote>
        );
      }
      if (node[F.kind] === KIND.symlink) {
        const target = resolveLink(path, node[F.link]);
        return (
          <PaneNote
            title={t("layerBrowser.link.title", "{{name}} is a link", { name: node[F.name] })}
            actions={index.has(target) && <Button onPress={() => reveal(target)}>{t("layerBrowser.link.go", "Go to Target")}</Button>}
          >
            <span className="mono" translate="no">{`${path} → ${node[F.link]}`}</span>
            {!index.has(target) && (
              <p>
                {merged
                  ? t("layerBrowser.link.missingImage", "The target isn't in this image.")
                  : t("layerBrowser.link.missingLayer", "The target isn't in this layer. Show everything up to here to find it.")}
              </p>
            )}
          </PaneNote>
        );
      }
      return (
        <FilePreview
          key={`${diffId}:${path}`}
          source={{ kind: "layer", diffId }}
          dir={dir}
          entry={asFileEntry(node, false)}
          onDownload={() => void download(path, diffId)}
        />
      );
    }

    if (fileTree.nodes.length === 0) {
      return (
        <PaneNote title={t("layerBrowser.noFiles.title", "No files here")}>
          {merged
            ? t("layerBrowser.noFiles.merged", "Nothing is in the image's filesystem as of this layer.")
            : t("layerBrowser.noFiles.layer", "This layer doesn't change any files. It only records its step.")}
        </PaneNote>
      );
    }
    if (rows.length === 0 && query) {
      return (
        <NoResults
          what="files"
          fact={
            query.trim() ? (
              <T id="layerBrowser.noResults.query" message="No files match “{{query}}”." values={{ query: <span className="no-results-query">{query.trim()}</span> }} />
            ) : (
              t("layerBrowser.noResults.filters", "No files match these filters.")
            )
          }
          query={query}
          onClear={() => setFilter("")}
        />
      );
    }
    return (
      <div ref={treeFocus} className="layer-tree-frame" data-stale={tree.isPlaceholderData || undefined}>
        {!tree.data!.baseline && (
          <Banner
            tone="info"
            icon={FileWarning}
            title={t("layerBrowser.baseline.title", "Added and modified marks need the layers below")}
            actions={
              !local && (
                <Button size="sm" icon={CloudDownload} onPress={fetchMissing}>
                  {t(
                    "layerBrowser.downloadLayers",
                    { one: "Download {{count}} Layer ({{size}})", other: "Download {{count}} Layers ({{size}})" },
                    { count: missingBelow.length, size: formatBytes(missingBelow.reduce((s, l) => s + l.size, 0)) },
                  )}
                </Button>
              )
            }
          >
            {t("layerBrowser.baseline.body", "Until then, only what this layer removes is marked.")}
          </Banner>
        )}
        <TreeView
          tree={fileTree}
          rows={rows}
          open={isOpen}
          active={active}
          chosen={activePath !== null}
          label={merged ? t("layerBrowser.files.upTo", "Files up to layer {{number}}", { number: String(selected + 1) }) : t("layerBrowser.files.inLayer", "Files in layer {{number}}", { number: String(selected + 1) })}
          onActive={setActive}
          onToggle={toggle}
          onOpen={openFile}
          onHistory={(i, row) => showHistory(fileTree.path(i), row)}
          posInSet={posInSet}
        />
      </div>
    );
  };

  const filePath = openNode !== undefined && fileTree ? fileTree.path(openNode) : null;
  const fromLayer = openNode !== undefined && fileTree ? fileTree.nodes[openNode][F.layer] : -1;
  return (
    <div className="layer-browser">
      <LayerList
        info={info}
        selected={selected}
        onSelect={(layer) => setParam({ layer: String(layer + 1), open: null })}
        isReady={isReady}
        reading={(l) => (local ? localRunning : !!fetching(l.diffId))}
      />
      <section className="layer-files" aria-label={t("layerBrowser.files.inLayer", "Files in layer {{number}}", { number: String(selected + 1) })}>
        <div className="layer-files-bar">
          {filePath ? (
            <>
              <IconButton
                variant="default"
                icon={ArrowLeft}
                label={t("layerBrowser.file.back", "Back to files")}
                tooltip={t("layerBrowser.file.backTooltip", "Back to files (Esc)")}
                onPress={closeFile}
              />
              <span className="layer-files-path mono truncate" title={filePath} translate="no">
                {filePath}
              </span>
              {merged && fromLayer >= 0 && (
                <span className="tag">
                  {fromLayer === selected
                    ? t("layerBrowser.file.fromThisLayer", "From this layer")
                    : t("layerBrowser.file.fromLayer", "From layer {{number}}", { number: String(fromLayer + 1) })}
                </span>
              )}
              <span ref={fileHistoryAnchor}>
                <Button size="sm" variant="quiet" icon={History} onPress={() => showHistory(filePath, fileHistoryAnchor.current)}>
                  {t("layerBrowser.file.history", "History")}
                </Button>
              </span>
            </>
          ) : (
            <>
              <Segmented<"layer" | "all">
                label={t("layerBrowser.toolbar.show", "Show")}
                value={merged ? "all" : "layer"}
                onChange={(v) => setParam({ files: v, open: null })}
                options={[
                  { id: "layer", label: t("layerBrowser.toolbar.thisLayer", "This Layer") },
                  { id: "all", label: t("layerBrowser.toolbar.upToHere", "Everything Up to Here") },
                ]}
              />
              <SearchFilter
                label={t("layerBrowser.toolbar.filter.label", "Filter files by path")}
                value={filter}
                onChange={setFilter}
                placeholder={t("layerBrowser.toolbar.filter.placeholder", "Filter by path…")}
              />
              <Segmented<SortKey>
                label={t("layerBrowser.toolbar.sort", "Sort")}
                value={sort}
                onChange={setSort}
                options={[
                  { id: "name", label: t("layerBrowser.toolbar.sortName", "Name") },
                  { id: "size", label: t("layerBrowser.toolbar.sortSize", "Size") },
                ]}
              />
              <span className="toolbar-spacer" />
              <ExploreMenu target={source.kind === "local" ? { reference, imageId: source.imageId, platform: null } : { reference, imageId: null, platform: info.platform }} />
            </>
          )}
        </div>
        {!filePath && showingTree && tree.data && <Totals tree={tree.data} merged={merged} />}
        <div className="layer-files-body">{body()}</div>
      </section>
      {historyPath !== null && (
        <Suspense fallback={null}>
          <FileHistory
            triggerRef={historyAnchor}
            path={historyPath}
            info={info}
            isReady={isReady}
            reading={local ? localRunning : info.layers.some((l) => !!fetching(l.diffId))}
            onClose={() => setHistoryPath(null)}
            onShow={(layer) => {
              setHistoryPath(null);
              setParam({ layer: String(layer + 1), open: null, reveal: historyPath });
            }}
            onFetch={local ? null : (missing) => jobs.fetchRemote(engine, reference, missing, here)}
          />
        </Suspense>
      )}
    </div>
  );
}
