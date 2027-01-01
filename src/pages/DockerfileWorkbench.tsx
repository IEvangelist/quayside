import { useQueryClient } from "@tanstack/react-query";
import { openUrl, revealItemInDir } from "@tauri-apps/plugin-opener";
import { ChevronDown, ChevronUp, CircleCheck, CircleX, FileCode, FileDiff, FolderOpen, Hammer, LoaderCircle, Maximize2, Minimize2, RefreshCw, RotateCcw, Save, SquareCode, TriangleExclamationPoint, Wand } from "lucide-react";
import { lazy, Suspense, useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { Breadcrumb, Breadcrumbs, Dialog, Heading, Link, Modal, ModalOverlay, Tab, TabList, TabPanel, Tabs, type Key } from "react-aria-components";
import { useNavigate, useSearchParams } from "react-router";
import { DiffView } from "../components/ai/DiffView";
import { ContainerArt } from "../components/art";
import { suggestTag } from "../components/BuildDialog";
import { CopyButton, DetailHeader, MetaItem } from "../components/DetailLayout";
import { LearnPanel, StagesStrip, useDockerfileCheck, useFixReview, type FixTarget } from "../components/DockerfileChecks";
import type { InsightProps } from "../components/DockerfileInsights";
import { lineDiff } from "../components/dockerfileEditor/diff";
import { DockerfileEditor, type DockerfileEditorHandle } from "../components/dockerfileEditor/DockerfileEditor";
import { FindingsPanel } from "../components/dockerfileEditor/FindingsPanel";
import { clampPanel, readPanelLayout, rememberPanelLayout, type PanelLayout } from "../components/dockerfileEditor/panelLayout";
import { PanelSplitter } from "../components/dockerfileEditor/PanelSplitter";
import { Lamp, type LampSpec } from "../components/status";
import { Banner, Button, DialogBody, EmptyState, IconButton, modalClass, SkeletonRows } from "../components/ui";
import { useActivity } from "../lib/activity";
import { toEngineError } from "../lib/api";
import { findingCounts, vscodeFileLink, type DockerfileCheck } from "../lib/craft";
import { dockerfileCompletion } from "../lib/dockerfileCompletion";
import { keepBuffer, readBuffer, useUnsavedDockerfiles } from "../lib/dockerfileEditor";
import { editorApi, fromFile, textChecker, toFile, type TextChecker } from "../lib/dockerfileEditorCalls";
import { useLineNotes } from "../lib/dockerfileInsights";
import { insightCounts, insightFixes } from "../lib/dockerfileInsightCounts";
import { useEngine } from "../lib/engine";
import { useLanguage, useT, type Translate } from "../lib/i18n";
import { shortcutText } from "../lib/platform";
import { useUi } from "../lib/ui";

// Optimize, Security and Validate load with their tab, after the editor, so the editor opens without
// them; the page starts loading them once the file is open, so a tab rarely waits.
const insightPanels = () => import("../components/DockerfileInsights");
const OptimizePanel = lazy(() => insightPanels().then((m) => ({ default: m.OptimizePanel })));
const SecurityPanel = lazy(() => insightPanels().then((m) => ({ default: m.SecurityPanel })));
const ValidatePanel = lazy(() => insightPanels().then((m) => ({ default: m.ValidatePanel })));

const parts = (path: string) => path.split(/[\\/]/).filter(Boolean);
/** "api/Dockerfile": the file with its folder, so two Dockerfiles named alike can be told apart. */
const fileName = (path: string) => parts(path).slice(-2).join("/") || path;

const TABS = ["findings", "optimize", "security", "validate", "learn"] as const;
/** The tab in the address; Base Image moved into Optimize, so old links to it land there. */
const tabOf = (value: string | null) => (value === "base" ? "optimize" : TABS.find((tab) => tab === value) ?? "findings");

/** What the checks found, in the words the status row and screen readers use: every finding, so it adds up to the Findings tab's count. */
function checkSummary(findings: DockerfileCheck["findings"], tag: string, t: Translate) {
  const counts = findingCounts(findings);
  if (counts.problems + counts.warnings + counts.notes === 0) return t("dockerfileWorkbench.noProblemsWarnings", "No problems or warnings");
  return new Intl.ListFormat(tag, { style: "short", type: "unit" }).format(
    [
      counts.problems ? t("dockerfileWorkbench.problems", { one: "{{count}} problem", other: "{{count}} problems" }, { count: counts.problems }) : "",
      counts.warnings ? t("dockerfileWorkbench.warnings", { one: "{{count}} warning", other: "{{count}} warnings" }, { count: counts.warnings }) : "",
      counts.notes ? t("dockerfileWorkbench.notes", { one: "{{count}} note", other: "{{count}} notes" }, { count: counts.notes }) : "",
    ].filter(Boolean),
  );
}

/** A polite live region for what the editor says after a check, a fix or a save. Messages close together are said together. */
function useAnnouncer(): [ReactNode, (message: string) => void] {
  const [message, setMessage] = useState("");
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const pending = useRef<string[]>([]);
  const announce = useCallback((next: string) => {
    // Cleared first, so the same words said twice are heard twice.
    pending.current.push(next);
    setMessage("");
    clearTimeout(timer.current);
    timer.current = setTimeout(() => {
      setMessage(pending.current.join(" "));
      pending.current = [];
    }, 150);
  }, []);
  useEffect(() => () => clearTimeout(timer.current), []);
  return [
    <div key="announcer" className="visually-hidden" role="status">
      {message}
    </div>,
    announce,
  ];
}

/** The file on disk against the editor's text, with what to do about it. */
function CompareDialog({
  name,
  path,
  disk,
  mine,
  onClose,
  onReload,
  onOverwrite,
}: {
  name: string;
  path: string;
  disk: string | null;
  mine: string;
  onClose: () => void;
  onReload: (() => void) | null;
  onOverwrite: () => void;
}) {
  const t = useT();
  const diff = useMemo(() => lineDiff(disk ?? "", mine), [disk, mine]);
  return (
    <ModalOverlay className="modal-overlay" isOpen onOpenChange={(open) => !open && onClose()} isDismissable>
      <Modal className={modalClass("full")}>
        <Dialog className="dialog">
          {({ close }) => (
            <>
              <Heading slot="title" className="dialog-title">
                {t("dockerfileWorkbench.compare.title", "Compare {{name}}", { name })}
              </Heading>
              <DialogBody>
                <p>
                  {disk == null
                    ? t("dockerfileWorkbench.compare.gone", "The file isn't on disk any more. Overwrite saves the editor's text there again.")
                    : t("dockerfileWorkbench.compare.lede", "Removed lines are what's on disk now. Added lines are what the editor has.")}
                </p>
                {diff.length === 0 ? <p className="subtle">{t("dockerfileWorkbench.compare.same", "The file on disk and the editor have the same text.")}</p> : <DiffView file={path} diff={diff} />}
              </DialogBody>
              <div className="dialog-actions">
                <Button autoFocus onPress={close}>
                  {t("dockerfileWorkbench.compare.close", "Close")}
                </Button>
                {onReload && (
                  <Button icon={RotateCcw} onPress={() => (onReload(), close())}>
                    {t("dockerfileWorkbench.reloadFromDisk", "Reload From Disk")}
                  </Button>
                )}
                <Button variant="danger" icon={Save} onPress={() => (onOverwrite(), close())}>
                  {t("dockerfileWorkbench.overwrite", "Overwrite")}
                </Button>
              </div>
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

/**
 * The Dockerfile workbench: the Dockerfile in an editor with Quayside's checks on its lines as you
 * type, fixes made in the editor, what each instruction does, its stages, Optimize, Security and
 * Validate beside it, and Save. Build… saves first, then runs it.
 */
export function DockerfileWorkbenchPage() {
  const t = useT();
  const [params] = useSearchParams();
  const navigate = useNavigate();
  const path = params.get("path");
  const context = params.get("context");
  if (!path) {
    return (
      <div className="page">
        <EmptyState art={<ContainerArt />} title={t("dockerfileWorkbench.chooseDockerfile", "Choose a Dockerfile")} actions={<Button onPress={() => navigate("/builds")}>{t("dockerfileWorkbench.backBuilds", "Back to Builds")}</Button>}>
          {t("dockerfileWorkbench.openDockerfileBuildsPage", "Open a Dockerfile from the Builds page to check it.")}
        </EmptyState>
      </div>
    );
  }
  return <Workbench key={`${path}\n${context ?? ""}`} path={path} context={context} />;
}

/** What the editor opens with. */
interface Opened {
  text: string;
  snapshot?: unknown;
}

function Workbench({ path, context }: { path: string; context: string | null }) {
  const t = useT();
  const { tag } = useLanguage();
  const [params, setParams] = useSearchParams();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const { openBuild } = useUi();
  const { notify } = useActivity();
  const { active } = useEngine();
  const file = useDockerfileCheck(path, context, { refetchOnWindowFocus: false });
  const editor = useRef<DockerfileEditorHandle>(null);
  const [opened, setOpened] = useState<Opened | null>(null);
  useEffect(() => void (opened && insightPanels()), [opened]);
  /** The latest check of the editor's text, and that text. */
  const [checked, setChecked] = useState<{ check: DockerfileCheck; text: string } | null>(null);
  const [checkError, setCheckError] = useState<string | null>(null);
  /** The editor's text as of the last pause in typing, for the panels. */
  const [text, setText] = useState("");
  const [selected, setSelected] = useState<string | null>(null);
  const [stage, setStage] = useState<number | null>(null);
  /** The file changed on disk and saving wrote nothing: what's there now. */
  const [conflict, setConflict] = useState<{ text: string | null; fingerprint: string | null } | null>(null);
  /** The file changed on disk since the editor read it, found when the window came back. */
  const [changed, setChanged] = useState<DockerfileCheck | null>(null);
  const [comparing, setComparing] = useState(false);
  const [saving, setSaving] = useState(false);
  const [announcer, announce] = useAnnouncer();
  const dirty = useUnsavedDockerfiles().has(path);
  const latestText = useRef("");
  const lastSummary = useRef<string | null>(null);
  const name = fileName(path);
  const engine = active?.kind ?? null;
  const engineRef = useRef(engine);
  engineRef.current = engine;
  const contextRef = useRef<string | null>(null);
  contextRef.current = checked?.check.context ?? file.data?.context ?? context;
  const completion = useMemo(() => dockerfileCompletion({ engine: () => engineRef.current, context: () => contextRef.current }), []);
  const lineNotes = useLineNotes(path, text);
  const tab = tabOf(params.get("tab"));
  const setTab = useCallback((k: Key) => setParams((p) => (p.set("tab", String(k)), p), { replace: true }), [setParams]);

  // The panel under the editor: as tall as it was left, between the shortest it's useful at and the
  // room the editor's 12 lines leave. Nothing saved yet, it opens when it fits and stays folded when
  // it doesn't; a link to one of its tabs opens it.
  const workspace = useRef<HTMLDivElement>(null);
  const source = useRef<HTMLDivElement>(null);
  const panelBar = useRef<HTMLDivElement>(null);
  const panelId = useId();
  const [room, setRoom] = useState<{ total: number; editorMin: number; bar: number; rem: number } | null>(null);
  const [layout, setLayout] = useState<PanelLayout | null>(() => readPanelLayout());
  // Nothing saved yet, the panel opens when it fits the window the page first finds, and keeps that
  // when something above it, such as a banner, takes room later.
  const [fitsAtFirst, setFitsAtFirst] = useState<boolean | null>(null);
  const [linked, setLinked] = useState(() => params.has("tab"));
  const moved = useRef<PanelLayout | null>(null);
  const reveal = useRef(params.has("tab"));
  const holdFocus = useRef(false);
  const splitter = room ? room.rem / 2 : 0;
  const minOpen = room ? Math.round(room.bar + room.rem * 8) : 0;
  const maxOpen = room ? Math.round(room.total - room.editorMin - splitter) : 0;
  const panelOpen = linked || (layout ? layout.open : (fitsAtFirst ?? true));
  // Until someone sizes it, a long file shares the room 62 to 38 with the panel, and a short one gives
  // the panel the lines it would leave empty. Counted when the file opens, so typing never moves it.
  const openedLines = useMemo(() => (opened ? opened.text.split("\n").length : 0), [opened]);
  const autoHeight = room ? Math.max(room.total * 0.38, room.total - splitter - Math.max(room.editorMin, ((openedLines + 1) * (room.editorMin - 3 * room.rem)) / 12 + 3 * room.rem)) : 0;
  const panelHeight = room ? clampPanel(layout?.height ?? autoHeight, minOpen, maxOpen) : 0;
  const resizePanel = useCallback(
    (height: number) => {
      const next = { open: true, height: clampPanel(height, minOpen, maxOpen) };
      moved.current = next;
      setLinked(false);
      setLayout(next);
    },
    [minOpen, maxOpen],
  );
  const commitPanel = useCallback(() => {
    if (moved.current) rememberPanelLayout(moved.current);
    moved.current = null;
  }, []);
  const togglePanel = useCallback(() => {
    const next: PanelLayout = layout?.height == null ? { open: !panelOpen } : { open: !panelOpen, height: layout.height };
    reveal.current = next.open;
    // Focus in the panel would go nowhere when it folds; it goes back to the code, or from the
    // splitter, which folding removes, to the button that opens the panel again.
    if (!next.open && document.activeElement?.closest(".df-panel-body")) editor.current?.focus();
    holdFocus.current = !next.open && !!document.activeElement?.closest(".df-splitter");
    setLinked(false);
    setLayout(next);
    rememberPanelLayout(next);
  }, [panelOpen, layout]);
  const openPanel = useCallback(() => void (!panelOpen && togglePanel()), [panelOpen, togglePanel]);
  // A click does what dragging the splitter does: the tallest the editor's 12 lines allow, and back to
  // the height before, which may be the page's own choice; with none, to 38% of the room.
  const restoreTo = useRef<number | undefined | null>(null);
  const filled = panelOpen && maxOpen > minOpen && panelHeight >= maxOpen - 1;
  // Maximized is a height someone chose; when the page's own height already fills the room, there's nothing to offer.
  const tallest = filled && layout?.height != null;
  const canMaximize = panelOpen && maxOpen > minOpen && !(filled && layout?.height == null);
  const maximizePanel = useCallback(() => {
    if (!room) return;
    if (!tallest) restoreTo.current = layout?.height;
    const height = tallest ? (restoreTo.current === null ? room.total * 0.38 : restoreTo.current) : maxOpen;
    if (tallest) restoreTo.current = null;
    const next: PanelLayout = height === undefined ? { open: true } : { open: true, height: clampPanel(height, minOpen, maxOpen) };
    setLinked(false);
    setLayout(next);
    rememberPanelLayout(next);
  }, [room, tallest, layout, minOpen, maxOpen]);
  const toggleRef = useRef(togglePanel);
  toggleRef.current = togglePanel;
  useLayoutEffect(() => {
    const ws = workspace.current;
    const page = ws?.closest<HTMLElement>(".page");
    const main = page?.parentElement;
    if (!ws || !page || !main) return;
    const measure = () => {
      // The room the window leaves the editor and its panel: the main area less what sits above and
      // below them. Measured from the workspace itself, it would grow with the panel it holds.
      const box = ws.getBoundingClientRect();
      const pageBox = page.getBoundingClientRect();
      const style = getComputedStyle(main);
      const height = main.clientHeight - parseFloat(style.paddingTop) - parseFloat(style.paddingBottom);
      const next = {
        total: Math.max(0, Math.round(height - (box.top - pageBox.top) - (pageBox.bottom - box.bottom))),
        editorMin: parseFloat(getComputedStyle(source.current ?? ws).minHeight) || 0,
        bar: panelBar.current?.offsetHeight ?? 0,
        rem: parseFloat(getComputedStyle(document.documentElement).fontSize) || 16,
      };
      setRoom((was) => (was && was.total === next.total && was.editorMin === next.editorMin && was.bar === next.bar && was.rem === next.rem ? was : next));
      setFitsAtFirst((was) => was ?? next.total - next.editorMin - next.rem / 2 >= next.bar + next.rem * 8);
    };
    measure();
    const observer = new ResizeObserver(measure);
    for (const box of [main, page, ws, panelBar.current]) if (box) observer.observe(box);
    return () => observer.disconnect();
  }, [opened]);
  useEffect(() => {
    if (panelOpen || !holdFocus.current) return;
    holdFocus.current = false;
    panelBar.current?.querySelector<HTMLElement>("button[aria-expanded]")?.focus();
  }, [panelOpen]);
  // Opened, or linked to, in a window too short for it, the panel sits below the fold; bring it up
  // once there's room measured for it.
  useEffect(() => {
    if (!room || !panelOpen || !reveal.current) return;
    reveal.current = false;
    panelBar.current?.closest(".df-panel")?.scrollIntoView({ block: "nearest" });
  }, [room, panelOpen]);

  /** A word in the status row for a moment after a save or a fix, where the eye already is. */
  const [flash, setFlash] = useState<{ text: string; tone: "ok" | "info"; undo?: boolean } | null>(null);
  const flashTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const flashShown = useRef(false);
  const clearFlash = useCallback(() => {
    clearTimeout(flashTimer.current);
    flashShown.current = false;
    setFlash(null);
  }, []);
  // A fix's note offers Undo for the pointer, so it stays long enough to reach.
  const showFlash = useCallback(
    (text: string, tone: "ok" | "info" = "ok", undo = false) => {
      clearTimeout(flashTimer.current);
      flashShown.current = true;
      setFlash({ text, tone, undo });
      flashTimer.current = setTimeout(clearFlash, undo ? 6000 : 2400);
    },
    [clearFlash],
  );
  useEffect(() => () => clearTimeout(flashTimer.current), []);

  /** A check that runs long says so, rather than leaving the last one's counts as if they were current. */
  const [checking, setChecking] = useState(false);
  const slowCheck = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(slowCheck.current), []);

  // Checks the editor's text as typing pauses. Made in an effect, so React's development double run
  // disposes the first one and keeps the second.
  const checkerRef = useRef<TextChecker | null>(null);
  useEffect(() => {
    const made = textChecker({
      text: () => latestText.current,
      run: (now) => {
        setText(now);
        clearTimeout(slowCheck.current);
        slowCheck.current = setTimeout(() => setChecking(true), 400);
        return editorApi.checkText(now, path, context);
      },
      apply: (check, now) => {
        clearTimeout(slowCheck.current);
        setChecking(false);
        setChecked({ check, text: now });
        setCheckError(null);
      },
      fail: (error) => {
        clearTimeout(slowCheck.current);
        setChecking(false);
        setCheckError(toEngineError(error).message);
      },
    });
    checkerRef.current = made;
    return () => {
      made.dispose();
      if (checkerRef.current === made) checkerRef.current = null;
    };
  }, [path, context]);
  const checker = useMemo<Pick<TextChecker, "changed" | "now">>(() => ({ changed: () => checkerRef.current?.changed(), now: () => checkerRef.current?.now() }), []);

  // Say what a check found when that changes, never on each keystroke.
  useEffect(() => {
    if (!checked) return;
    const summary = checkSummary(checked.check.findings, tag, t);
    if (lastSummary.current !== null && lastSummary.current !== summary) announce(summary);
    lastSummary.current = summary;
  }, [checked, tag, t, announce]);

  // Opens the editor once the file is read: on the text kept from earlier this session while it's
  // unsaved, or on the file.
  useEffect(() => {
    if (opened) return;
    const kept = readBuffer(path);
    const unsaved = kept && kept.text !== kept.saved.text;
    if (!file.data && !(file.error && unsaved)) return;
    let next: Opened;
    if (kept && (unsaved || kept.saved.fingerprint === file.data?.fingerprint)) {
      next = { text: kept.text, snapshot: kept.snapshot };
      if (file.data && kept.saved.fingerprint !== file.data.fingerprint) setChanged(file.data);
    } else {
      const disk = fromFile(file.data!.text);
      next = { text: disk.text };
      keepBuffer({ path, text: disk.text, saved: { text: disk.text, fingerprint: file.data!.fingerprint }, format: disk.format, at: Date.now() });
    }
    latestText.current = next.text;
    setText(next.text);
    if (file.data && fromFile(file.data.text).text === next.text) setChecked({ check: { ...file.data, text: next.text }, text: next.text });
    else checker.now();
    performance.mark("df-editor:check");
    setOpened(next);
  }, [file.data, file.error, opened, path, checker]);
  // A new, empty Dockerfile opens ready to type in.
  useEffect(() => {
    if (opened?.text === "") editor.current?.focus();
  }, [opened]);

  // The window came back: read the file again, so a change made elsewhere shows.
  const refetchFile = file.refetch;
  useEffect(() => {
    const onFocus = () => void refetchFile().then(() => checker.now());
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [refetchFile, checker]);
  useEffect(() => {
    const kept = readBuffer(path);
    if (opened && file.data && kept && file.data.fingerprint !== kept.saved.fingerprint) setChanged(file.data);
  }, [file.data, opened, path]);

  const onChange = useCallback(
    (next: string) => {
      latestText.current = next;
      const kept = readBuffer(path);
      if (kept) keepBuffer({ ...kept, text: next, at: Date.now() });
      // What the note said is out of date once the text changes: its Undo would take back something else.
      if (flashShown.current) clearFlash();
      checker.changed();
    },
    [path, checker, clearFlash],
  );

  const target = useMemo<FixTarget>(
    () => ({
      text: () => editor.current?.text() ?? latestText.current,
      apply: (fixed) => {
        editor.current?.replace(fixed.text);
        checker.now();
      },
    }),
    [checker],
  );
  const { review, dialog } = useFixReview(checked?.check, target);

  /** One fix goes straight into the editor, where Undo takes it back; several, or one that writes a .dockerignore, are shown first. */
  const fix = useCallback(
    async (ids: string[]) => {
      if (ids.length !== 1) return review(ids);
      const before = target.text();
      try {
        const fixed = await editorApi.fixText(before, path, context, ids, false);
        if (fixed.files.some((f) => f.path !== path) || target.text() !== before) return review(ids);
        if (fixed.applied.length === 0) {
          notify({ tone: "info", title: t("dockerfileWorkbench.fix.none", "That fix doesn't apply any more"), description: fixed.skipped.join(" ") }, "info");
          return;
        }
        editor.current?.replace(fixed.text);
        announce(t("dockerfileWorkbench.fix.made", "Made the fix. Undo takes it back."));
        showFlash(t("dockerfileWorkbench.status.fixed", "Fixed"), "info", true);
        checker.now();
      } catch (e) {
        notify({ tone: "danger", title: t("dockerfileChecks.fixes.failed", "Couldn't make the fixes"), description: toEngineError(e).message }, "failure");
      }
    },
    [review, target, path, context, notify, t, announce, checker, showFlash],
  );

  /** Saves the editor's text, with the file's line breaks. Resolves to whether it saved. */
  const save = useCallback(
    async (overwrite = false): Promise<boolean> => {
      const kept = readBuffer(path);
      if (!kept || !editor.current) return false;
      let now = editor.current.text();
      if (kept.format.finalNewline && now !== "" && !now.endsWith("\n")) {
        now += "\n";
        editor.current.replace(now);
      }
      setSaving(true);
      try {
        const result = await editorApi.save(path, context, toFile(now, kept.format), kept.saved.fingerprint, overwrite);
        if (result.kind === "conflict") {
          setConflict({ text: result.text, fingerprint: result.fingerprint });
          announce(t("dockerfileWorkbench.conflict.said", "{{name}} changed on disk, so Quayside didn't save. Compare, reload it or overwrite it.", { name }));
          return false;
        }
        keepBuffer({ ...(readBuffer(path) ?? kept), saved: { text: now, fingerprint: result.check.fingerprint }, at: Date.now() });
        setConflict(null);
        setChanged(null);
        queryClient.setQueryData(["craft", "check", path, context ?? null], result.check);
        if (latestText.current === now) setChecked({ check: { ...result.check, text: now }, text: now });
        announce(t("dockerfileWorkbench.saved", "Saved {{name}}.", { name }));
        showFlash(t("dockerfileWorkbench.status.saved", "Saved"));
        return true;
      } catch (e) {
        notify({ tone: "danger", title: t("dockerfileWorkbench.saveFailed", "Couldn't save {{name}}", { name }), description: toEngineError(e).message }, "failure");
        return false;
      } finally {
        setSaving(false);
      }
    },
    [path, context, queryClient, announce, notify, t, name, showFlash],
  );

  /** Puts the file on disk in the editor, as one change Undo takes back. */
  const reload = useCallback(
    (raw: string, fingerprint: string) => {
      const disk = fromFile(raw);
      editor.current?.replace(disk.text);
      latestText.current = disk.text;
      keepBuffer({ ...(readBuffer(path) ?? { path, snapshot: undefined }), text: disk.text, saved: { text: disk.text, fingerprint }, format: disk.format, at: Date.now() });
      setConflict(null);
      setChanged(null);
      announce(t("dockerfileWorkbench.reloaded", "Reloaded {{name}} from disk. Undo brings back what the editor had.", { name }));
      checker.now();
    },
    [path, announce, t, name, checker],
  );

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!(e.ctrlKey || e.metaKey) || e.altKey) return;
      const key = e.key.toLowerCase();
      if (e.shiftKey && key === "m") {
        e.preventDefault();
        toggleRef.current();
        return;
      }
      // Undo and Redo reach the editor's history from the rest of the page, so a fix made from the
      // panel is taken back where the note said it would be. Text fields, the editor itself and
      // dialogs keep their own.
      if (key === "z" || key === "y") {
        const at = e.target instanceof Element ? e.target : null;
        if (e.defaultPrevented || at?.closest("input, textarea, [contenteditable='true'], .cm-editor, [role=dialog], [role=alertdialog]")) return;
        e.preventDefault();
        if (key === "y" || e.shiftKey) editor.current?.redo();
        else editor.current?.undo();
        return;
      }
      if (e.shiftKey || key !== "s") return;
      e.preventDefault();
      if (readBuffer(path) && readBuffer(path)!.text !== readBuffer(path)!.saved.text) void save();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [path, save]);

  // Once a second stage shows the strip, it stays for the file, so typing doesn't move the editor again.
  const [showStages, setShowStages] = useState(false);
  useEffect(() => {
    if ((checked?.check.stages.length ?? 0) > 1) setShowStages(true);
  }, [checked]);

  const data = checked?.check;
  const build = async () => {
    const at = data ?? file.data;
    if (!at || (dirty && !(await save()))) return;
    openBuild({ context: at.context, dockerfile: at.path, tags: [suggestTag(at.context)], buildArgs: [], noCache: false, pull: false }, (id) => navigate(`/builds/${id}`));
  };
  const selectedLine = data?.findings.find((f) => f.id === selected)?.line;
  const counts = data ? findingCounts(data.findings) : null;
  const insights = data ? insightCounts(data) : null;
  // The tab's fixes, reviewed together from the panel's bar, as an IDE puts a view's actions on its tabs.
  const tabFixes = !data ? [] : tab === "findings" ? data.findings.filter((f) => f.fixable).map((f) => f.id) : tab === "optimize" || tab === "security" ? insightFixes(data)[tab] : [];
  const format = readBuffer(path)?.format;
  const insightProps: InsightProps | null = data
    ? { check: data, text, engine, onJump: (line) => editor.current?.jump(line), onFix: (fixes) => void fix(fixes) }
    : null;
  const panelLoading = <SkeletonRows rows={3} label={t("dockerfileWorkbench.panel.loading", "Loading the tab")} />;

  const statusLamp: LampSpec | null = checkError
    ? { tone: "danger", icon: CircleX, label: t("dockerfileWorkbench.status.checkFailed", "Couldn't check the text") }
    : !counts || !data || checking
      ? { tone: "idle", icon: LoaderCircle, spin: true, label: t("dockerfileWorkbench.status.checking", "Checking the text…") }
      : { tone: counts.problems ? "danger" : counts.warnings ? "warn" : "ok", icon: counts.problems ? CircleX : counts.warnings ? TriangleExclamationPoint : CircleCheck, label: checkSummary(data.findings, tag, t) };

  const loading = !opened && file.isPending;
  const failed = !opened && file.error;

  return (
    <div className="page page-detail df-page">
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/builds">{t("dockerfileWorkbench.builds", "Builds")}</Link>
          </Breadcrumb>
          <Breadcrumb>
            <Link aria-current="page">{name}</Link>
          </Breadcrumb>
        </Breadcrumbs>
      </div>
      <DetailHeader
        subject={name}
        title={
          <span className="df-title">
            <FileCode size={20} aria-hidden="true" />
            <span className="mono" translate="no">
              {name}
            </span>
          </span>
        }
        status={
          <>
            <MetaItem title={path}>
              <span className="mono truncate df-path" translate="no">
                {path}
              </span>
              <span className="df-path-actions">
                <CopyButton value={path} label={t("dockerfileWorkbench.copyDockerfilePath", "Copy Dockerfile path")} />
                <IconButton
                  size="sm"
                  icon={FolderOpen}
                  label={t("dockerfileWorkbench.showFolder", "Show in folder")}
                  tooltip={t("dockerfileWorkbench.showFolder", "Show in folder")}
                  onPress={() => void revealItemInDir(path).catch((e: unknown) => notify({ tone: "danger", title: t("dockerfileWorkbench.couldntShowFile", "Couldn't show the file"), description: String(e) }, "failure"))}
                />
              </span>
            </MetaItem>
            {data && data.stages.length > 1 && <MetaItem>{t("dockerfileWorkbench.stages", { one: "{{count}} stage", other: "{{count}} stages" }, { count: data.stages.length })}</MetaItem>}
          </>
        }
        actions={
          <>
            <IconButton icon={RefreshCw} label={t("dockerfileWorkbench.checkAgain", "Check again")} tooltip={t("dockerfileWorkbench.checkAgain", "Check again")} isDisabled={file.isFetching} onPress={() => void file.refetch().then(() => checker.now())} />
            <IconButton
              icon={SquareCode}
              label={t("dockerfileWorkbench.openVsCode", "Open in VS Code")}
              tooltip={t("dockerfileWorkbench.openVsCode", "Open in VS Code")}
              onPress={() => void openUrl(vscodeFileLink(path, selectedLine)).catch((e: unknown) => notify({ tone: "danger", title: t("dockerfileWorkbench.couldntOpenVsCode", "Couldn't open VS Code"), description: String((e as { message?: string })?.message ?? e) }, "failure"))}
            />
            <Button icon={Save} isPending={saving} unavailable={!opened ? t("dockerfileWorkbench.save.loading", "The Dockerfile is still loading") : dirty ? null : t("dockerfileWorkbench.save.none", "No changes to save")} onPress={() => void save()}>
              {t("dockerfileWorkbench.save.button", "Save")}
            </Button>
            <Button variant="primary" icon={Hammer} isDisabled={!data && !file.data} onPress={() => void build()}>
              {t("dockerfileWorkbench.build", "Build…")}
            </Button>
          </>
        }
      />

      {loading ? (
        <SkeletonRows rows={8} label={t("dockerfileWorkbench.checkingDockerfile", "Checking the Dockerfile")} />
      ) : failed ? (
        <Banner tone="danger" icon={TriangleExclamationPoint} title={t("dockerfileWorkbench.couldntCheckDockerfile", "Couldn't check this Dockerfile")} actions={<Button onPress={() => void file.refetch()}>{t("dockerfileWorkbench.tryAgain", "Try Again")}</Button>}>
          {file.error?.message}
        </Banner>
      ) : opened ? (
        <>
          {conflict && (
            <Banner
              tone="warn"
              icon={TriangleExclamationPoint}
              title={conflict.text == null ? t("dockerfileWorkbench.conflict.goneTitle", "{{name}} isn't on disk any more", { name }) : t("dockerfileWorkbench.conflict.title", "{{name}} changed on disk since the editor read it", { name })}
              actions={
                <>
                  <Button icon={FileDiff} onPress={() => setComparing(true)}>
                    {t("dockerfileWorkbench.compare.button", "Compare")}
                  </Button>
                  {conflict.text != null && conflict.fingerprint != null && (
                    <Button icon={RotateCcw} onPress={() => reload(conflict.text!, conflict.fingerprint!)}>
                      {t("dockerfileWorkbench.reloadFromDisk", "Reload From Disk")}
                    </Button>
                  )}
                  <Button variant="danger" icon={Save} onPress={() => void save(true)}>
                    {t("dockerfileWorkbench.overwrite", "Overwrite")}
                  </Button>
                </>
              }
            >
              {t("dockerfileWorkbench.conflict.body", "Quayside didn't save, so nothing on disk changed. Overwrite replaces the file with the editor's text; Reload From Disk replaces the editor's text with the file's.")}
            </Banner>
          )}
          {!conflict && changed && (
            <Banner
              tone="info"
              icon={RotateCcw}
              title={t("dockerfileWorkbench.changed.title", "{{name}} changed on disk", { name })}
              actions={
                dirty ? (
                  <Button icon={FileDiff} onPress={() => setComparing(true)}>
                    {t("dockerfileWorkbench.compare.button", "Compare")}
                  </Button>
                ) : (
                  <Button icon={RotateCcw} onPress={() => reload(changed.text, changed.fingerprint)}>
                    {t("dockerfileWorkbench.reload", "Reload")}
                  </Button>
                )
              }
            >
              {dirty
                ? t("dockerfileWorkbench.changed.unsaved", "The editor has changes of its own, so Save asks before writing over the file.")
                : t("dockerfileWorkbench.changed.saved", "Reload shows the file as it is now. The editor has no changes of its own to lose.")}
            </Banner>
          )}
          {checkError && (
            <Banner tone="danger" icon={TriangleExclamationPoint} title={t("dockerfileWorkbench.checkFailed", "Couldn't check the editor's text")} actions={<Button onPress={() => checker.now()}>{t("dockerfileWorkbench.tryAgain", "Try Again")}</Button>}>
              {checkError}
            </Banner>
          )}
          {file.error && (
            <Banner tone="warn" icon={TriangleExclamationPoint} title={t("dockerfileWorkbench.readFailed", "Couldn't read {{name}}", { name })}>
              {t("dockerfileWorkbench.readFailedBody", "The editor still has your unsaved text. {{error}}", { error: file.error.message })}
            </Banner>
          )}
          {data?.contextTruncated && (
            <Banner tone="info" icon={TriangleExclamationPoint} title={t("dockerfileWorkbench.buildFolderLarge", "The build folder is large")} quiet>
              {t("dockerfileWorkbench.quaysideLookedFirstFew", "Quayside looked at the first few thousand files in {{context}} for what belongs in .dockerignore.", { context: data.context })}
            </Banner>
          )}
          {data && (showStages || data.stages.length > 1) && (
            <StagesStrip
              check={data}
              always
              selected={stage}
              onSelect={(index) => {
                setStage(index);
                editor.current?.showStage(index == null ? null : data.stages[index]?.line ?? null);
              }}
            />
          )}
          <div
            ref={workspace}
            className="df-workspace"
            data-panel={panelOpen ? "open" : "folded"}
            style={{ "--df-panel-height": `${panelHeight}px`, minHeight: room ? Math.ceil(room.editorMin + (panelOpen ? splitter + panelHeight : room.bar)) : undefined } as CSSProperties}
          >
            <div ref={source} className="df-editing-source">
              <DockerfileEditor
                ref={editor}
                label={name}
                initial={opened}
                findings={data?.findings ?? null}
                checked={checked?.text ?? null}
                lineNotes={lineNotes}
                completion={completion}
                status={statusLamp && <Lamp spec={statusLamp} />}
                statusEnd={
                  <>
                    {flash ? (
                      <span className="df-status-flash" data-tone={flash.tone}>
                        {flash.text}
                        {flash.undo && (
                          <Button size="sm" variant="quiet" className="df-status-undo" onPress={() => (editor.current?.undo(), editor.current?.focus())}>
                            {t("dockerfileWorkbench.status.undo", "Undo")}
                          </Button>
                        )}
                      </span>
                    ) : (
                      dirty && <span className="df-status-unsaved">{t("dockerfileWorkbench.status.unsaved", "Unsaved changes")}</span>
                    )}
                    {/* i18n-ignore: line ending names, the same in every language. */}
                    {format && <span translate="no">{format.crlf ? "CRLF" : "LF"}</span>}
                  </>
                }
                onChange={onChange}
                onFix={(ids) => void fix(ids)}
                onExplain={(id) => {
                  setSelected(id);
                  setTab("findings");
                  openPanel();
                  // The explanation and its row come into view, in a short panel too, where they sit under the list.
                  requestAnimationFrame(() =>
                    requestAnimationFrame(() => {
                      document.querySelector(".df-finding-row[data-selected]")?.scrollIntoView({ block: "nearest" });
                      document.querySelector(".df-detail")?.scrollIntoView({ block: "nearest" });
                    }),
                  );
                }}
                onAnnounce={announce}
                onSnapshot={(snapshot) => {
                  const kept = readBuffer(path);
                  if (kept) keepBuffer({ ...kept, snapshot });
                }}
              />
            </div>
            {panelOpen && room && (
              <PanelSplitter height={panelHeight} min={minOpen} max={maxOpen} total={room.total} panelId={panelId} onResize={resizePanel} onCommit={commitPanel} onToggle={togglePanel} />
            )}
            <Tabs
              id={panelId}
              className="tabs df-panel"
              selectedKey={tab}
              onSelectionChange={(key) => {
                setTab(key);
                openPanel();
              }}
            >
              <div ref={panelBar} className="df-panel-bar">
                <TabList className="tab-list" aria-label={t("dockerfileWorkbench.dockerfileViews", "Dockerfile views")}>
                  <Tab id="findings" className="tab">
                    {data?.findings.length ? t("dockerfileWorkbench.findingsCount", "Findings ({{count}})", { count: data.findings.length }) : t("dockerfileWorkbench.findings", "Findings")}
                  </Tab>
                  <Tab id="optimize" className="tab">
                    {insights?.optimize ? t("dockerfileWorkbench.optimizeCount", "Optimize ({{count}})", { count: insights.optimize }) : t("dockerfileWorkbench.optimize", "Optimize")}
                  </Tab>
                  <Tab id="security" className="tab">
                    {insights?.security ? t("dockerfileWorkbench.securityCount", "Security ({{count}})", { count: insights.security }) : t("dockerfileWorkbench.security", "Security")}
                  </Tab>
                  <Tab id="validate" className="tab">
                    {t("dockerfileWorkbench.validate", "Validate")}
                  </Tab>
                  <Tab id="learn" className="tab">
                    {t("dockerfileWorkbench.learn", "Learn")}
                  </Tab>
                </TabList>
                {tabFixes.length > 0 && (
                  <Button size="sm" icon={Wand} onPress={() => review(tabFixes)}>
                    {t("dockerfileChecks.findings.review", { one: "Review {{count}} Fix…", other: "Review {{count}} Fixes…" }, { count: tabFixes.length })}
                  </Button>
                )}
                {canMaximize && (
                  <IconButton
                    size="sm"
                    icon={tallest ? Minimize2 : Maximize2}
                    label={tallest ? t("dockerfileWorkbench.panel.restore", "Restore the Panel") : t("dockerfileWorkbench.panel.maximize", "Maximize the Panel")}
                    tooltip={tallest ? t("dockerfileWorkbench.panel.restore", "Restore the Panel") : t("dockerfileWorkbench.panel.maximize", "Maximize the Panel")}
                    onPress={maximizePanel}
                  />
                )}
                <IconButton
                  size="sm"
                  icon={panelOpen ? ChevronDown : ChevronUp}
                  label={panelOpen ? t("dockerfileWorkbench.panel.hide", "Hide the Panel") : t("dockerfileWorkbench.panel.show", "Show the Panel")}
                  tooltip={
                    panelOpen
                      ? t("dockerfileWorkbench.panel.hideTip", "Hide the panel ({{keys}})", { keys: shortcutText("Ctrl+Shift+M") })
                      : t("dockerfileWorkbench.panel.showTip", "Show the panel ({{keys}})", { keys: shortcutText("Ctrl+Shift+M") })
                  }
                  aria-expanded={panelOpen}
                  aria-controls={panelId}
                  onPress={togglePanel}
                />
              </div>
              <TabPanel id="findings" className="tab-panel df-panel-body">
                {data ? (
                  <FindingsPanel
                    check={data}
                    selected={selected}
                    stale={!!checkError}
                    onSelect={(id) => {
                      setSelected(id);
                      const line = data.findings.find((f) => f.id === id)?.line;
                      if (line) editor.current?.reveal(line);
                    }}
                    onOpen={(id) => {
                      setSelected(id);
                      const line = data.findings.find((f) => f.id === id)?.line;
                      if (line) editor.current?.jump(line);
                    }}
                    onFix={(ids) => void fix(ids)}
                    onSkip={(name) => editor.current?.skip(name)}
                  />
                ) : (
                  <SkeletonRows rows={4} label={t("dockerfileWorkbench.checkingDockerfile", "Checking the Dockerfile")} />
                )}
              </TabPanel>
              <TabPanel id="optimize" className="tab-panel df-panel-body">
                <Suspense fallback={panelLoading}>{insightProps && <OptimizePanel {...insightProps} />}</Suspense>
              </TabPanel>
              <TabPanel id="security" className="tab-panel df-panel-body">
                <Suspense fallback={panelLoading}>{insightProps && <SecurityPanel {...insightProps} />}</Suspense>
              </TabPanel>
              <TabPanel id="validate" className="tab-panel df-panel-body">
                <Suspense fallback={panelLoading}>{insightProps && <ValidatePanel {...insightProps} />}</Suspense>
              </TabPanel>
              <TabPanel id="learn" className="tab-panel df-panel-body">
                <LearnPanel />
              </TabPanel>
            </Tabs>
          </div>
        </>
      ) : null}
      {announcer}
      {dialog}
      {comparing && (conflict || changed) && (
        <CompareDialog
          name={name}
          path={path}
          disk={conflict ? conflict.text : (changed?.text ?? null)}
          mine={editor.current?.text() ?? latestText.current}
          onClose={() => setComparing(false)}
          onReload={
            conflict
              ? conflict.text != null && conflict.fingerprint != null
                ? () => reload(conflict.text!, conflict.fingerprint!)
                : null
              : changed
                ? () => reload(changed.text, changed.fingerprint)
                : null
          }
          onOverwrite={() => void save(true)}
        />
      )}
    </div>
  );
}
