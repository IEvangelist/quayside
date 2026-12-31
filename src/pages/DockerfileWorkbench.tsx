import { useQueryClient } from "@tanstack/react-query";
import { openUrl, revealItemInDir } from "@tauri-apps/plugin-opener";
import { BookOpen, CircleCheck, CircleX, ClipboardCheck, Code, FileCode, FileDiff, FolderOpen, Gauge, Hammer, ListChecks, LoaderCircle, RefreshCw, RotateCcw, Save, ShieldCheck, TriangleExclamationPoint } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Breadcrumb, Breadcrumbs, Dialog, Heading, Link, Modal, ModalOverlay, Tab, TabList, TabPanel, Tabs, type Key } from "react-aria-components";
import { useNavigate, useSearchParams } from "react-router";
import { DiffView } from "../components/ai/DiffView";
import { ContainerArt } from "../components/art";
import { suggestTag } from "../components/BuildDialog";
import { CopyButton, DetailHeader, MetaItem } from "../components/DetailLayout";
import { FindingsList, LearnPanel, StagesStrip, useDockerfileCheck, useFixReview, type FixTarget } from "../components/DockerfileChecks";
import { insightCounts, OptimizePanel, SecurityPanel, ValidatePanel, type InsightProps } from "../components/DockerfileInsights";
import { lineDiff } from "../components/dockerfileEditor/diff";
import { DockerfileEditor, type DockerfileEditorHandle } from "../components/dockerfileEditor/DockerfileEditor";
import { Lamp, type LampSpec } from "../components/status";
import { Banner, Button, DialogBody, EmptyState, IconButton, modalClass, SkeletonRows } from "../components/ui";
import { useActivity } from "../lib/activity";
import { toEngineError } from "../lib/api";
import { findingCounts, vscodeFileLink, type DockerfileCheck } from "../lib/craft";
import { dockerfileCompletion } from "../lib/dockerfileCompletion";
import { editorApi, fromFile, keepBuffer, readBuffer, textChecker, toFile, useUnsavedDockerfiles, type TextChecker } from "../lib/dockerfileEditor";
import { useLineNotes } from "../lib/dockerfileInsights";
import { useEngine } from "../lib/engine";
import { useLanguage, useT, type Translate } from "../lib/i18n";
import { useUi } from "../lib/ui";

const parts = (path: string) => path.split(/[\\/]/).filter(Boolean);
/** "api/Dockerfile": the file with its folder, so two Dockerfiles named alike can be told apart. */
const fileName = (path: string) => parts(path).slice(-2).join("/") || path;

const TABS = ["findings", "optimize", "security", "validate", "learn"] as const;
/** The tab in the address; Base Image moved into Optimize, so old links to it land there. */
const tabOf = (value: string | null) => (value === "base" ? "optimize" : TABS.find((tab) => tab === value) ?? "findings");

/** What the checks found, in the words the header and the status row both use. */
function checkSummary(findings: DockerfileCheck["findings"], tag: string, t: Translate) {
  const counts = findingCounts(findings);
  if (counts.problems + counts.warnings === 0) return t("dockerfileWorkbench.noProblemsWarnings", "No problems or warnings");
  return new Intl.ListFormat(tag, { style: "short", type: "unit" }).format(
    [
      counts.problems ? t("dockerfileWorkbench.problems", { one: "{{count}} problem", other: "{{count}} problems" }, { count: counts.problems }) : "",
      counts.warnings ? t("dockerfileWorkbench.warnings", { one: "{{count}} warning", other: "{{count}} warnings" }, { count: counts.warnings }) : "",
    ].filter(Boolean),
  );
}

/** A polite live region for what the editor says after a check, a fix or a save. */
function useAnnouncer(): [ReactNode, (message: string) => void] {
  const [message, setMessage] = useState("");
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const announce = useCallback((next: string) => {
    // Cleared first, so the same words said twice are heard twice.
    setMessage("");
    clearTimeout(timer.current);
    timer.current = setTimeout(() => setMessage(next), 60);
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

  // Checks the editor's text as typing pauses. Made in an effect, so React's development double run
  // disposes the first one and keeps the second.
  const checkerRef = useRef<TextChecker | null>(null);
  useEffect(() => {
    const made = textChecker({
      text: () => latestText.current,
      run: (now) => {
        setText(now);
        return editorApi.checkText(now, path, context);
      },
      apply: (check, now) => {
        setChecked({ check, text: now });
        setCheckError(null);
      },
      fail: (error) => setCheckError(toEngineError(error).message),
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
      checker.changed();
    },
    [path, checker],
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
        checker.now();
      } catch (e) {
        notify({ tone: "danger", title: t("dockerfileChecks.fixes.failed", "Couldn't make the fixes"), description: toEngineError(e).message }, "failure");
      }
    },
    [review, target, path, context, notify, t, announce, checker],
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
        return true;
      } catch (e) {
        notify({ tone: "danger", title: t("dockerfileWorkbench.saveFailed", "Couldn't save {{name}}", { name }), description: toEngineError(e).message }, "failure");
        return false;
      } finally {
        setSaving(false);
      }
    },
    [path, context, queryClient, announce, notify, t, name],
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
      if (!(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey || e.key.toLowerCase() !== "s") return;
      e.preventDefault();
      if (readBuffer(path) && readBuffer(path)!.text !== readBuffer(path)!.saved.text) void save();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [path, save]);

  const data = checked?.check;
  const build = async () => {
    const at = data ?? file.data;
    if (!at || (dirty && !(await save()))) return;
    openBuild({ context: at.context, dockerfile: at.path, tags: [suggestTag(at.context)], buildArgs: [], noCache: false, pull: false }, (id) => navigate(`/builds/${id}`));
  };
  const selectedLine = data?.findings.find((f) => f.id === selected)?.line;
  const counts = data ? findingCounts(data.findings) : null;
  const insights = data ? insightCounts(data) : null;
  const format = readBuffer(path)?.format;
  const insightProps: InsightProps | null = data
    ? { check: data, text, engine, onJump: (line) => editor.current?.jump(line), onFix: (fixes) => void fix(fixes) }
    : null;

  const statusLamp: LampSpec | null = checkError
    ? { tone: "danger", icon: CircleX, label: t("dockerfileWorkbench.status.checkFailed", "Couldn't check the text") }
    : !counts || !data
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
            </MetaItem>
            {data && <MetaItem>{checkSummary(data.findings, tag, t)}</MetaItem>}
            {data && data.stages.length > 1 && <MetaItem>{t("dockerfileWorkbench.stages", { one: "{{count}} stage", other: "{{count}} stages" }, { count: data.stages.length })}</MetaItem>}
          </>
        }
        actions={
          <>
            <CopyButton value={path} label={t("dockerfileWorkbench.copyDockerfilePath", "Copy Dockerfile path")} />
            <IconButton icon={FolderOpen} label={t("dockerfileWorkbench.showFolder", "Show in folder")} tooltip={t("dockerfileWorkbench.showFolder", "Show in folder")} onPress={() => void revealItemInDir(path).catch((e: unknown) => notify({ tone: "danger", title: t("dockerfileWorkbench.couldntShowFile", "Couldn't show the file"), description: String(e) }, "failure"))} />
            <IconButton icon={RefreshCw} label={t("dockerfileWorkbench.checkAgain", "Check again")} tooltip={t("dockerfileWorkbench.checkAgain", "Check again")} isDisabled={file.isFetching} onPress={() => void file.refetch().then(() => checker.now())} />
            <Button icon={Code} onPress={() => void openUrl(vscodeFileLink(path, selectedLine)).catch((e: unknown) => notify({ tone: "danger", title: t("dockerfileWorkbench.couldntOpenVsCode", "Couldn't open VS Code"), description: String((e as { message?: string })?.message ?? e) }, "failure"))}>
              {t("dockerfileWorkbench.openVsCode", "Open in VS Code")}
            </Button>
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
          {data && (
            <StagesStrip
              check={data}
              selected={stage}
              onSelect={(index) => {
                setStage(index);
                editor.current?.showStage(index == null ? null : data.stages[index]?.line ?? null);
              }}
            />
          )}
          <div className="df-editing">
            <div className="df-editing-source">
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
                    {dirty && <span className="df-status-unsaved">{t("dockerfileWorkbench.status.unsaved", "Unsaved changes")}</span>}
                    {/* i18n-ignore: line ending names, the same in every language. */}
                    {format && <span translate="no">{format.crlf ? "CRLF" : "LF"}</span>}
                  </>
                }
                onChange={onChange}
                onFix={(ids) => void fix(ids)}
                onExplain={(id) => {
                  setSelected(id);
                  setTab("findings");
                }}
                onAnnounce={announce}
                onSnapshot={(snapshot) => {
                  const kept = readBuffer(path);
                  if (kept) keepBuffer({ ...kept, snapshot });
                }}
              />
            </div>
            <Tabs className="tabs df-editing-side" selectedKey={tab} onSelectionChange={setTab}>
              <TabList className="tab-list" aria-label={t("dockerfileWorkbench.dockerfileViews", "Dockerfile views")}>
                <Tab id="findings" className="tab">
                  <ListChecks size={14} aria-hidden="true" />{" "}
                  {data?.findings.length ? t("dockerfileWorkbench.findingsCount", "Findings ({{count}})", { count: data.findings.length }) : t("dockerfileWorkbench.findings", "Findings")}
                </Tab>
                <Tab id="optimize" className="tab">
                  <Gauge size={14} aria-hidden="true" /> {insights?.optimize ? t("dockerfileWorkbench.optimizeCount", "Optimize ({{count}})", { count: insights.optimize }) : t("dockerfileWorkbench.optimize", "Optimize")}
                </Tab>
                <Tab id="security" className="tab">
                  <ShieldCheck size={14} aria-hidden="true" /> {insights?.security ? t("dockerfileWorkbench.securityCount", "Security ({{count}})", { count: insights.security }) : t("dockerfileWorkbench.security", "Security")}
                </Tab>
                <Tab id="validate" className="tab">
                  <ClipboardCheck size={14} aria-hidden="true" /> {t("dockerfileWorkbench.validate", "Validate")}
                </Tab>
                <Tab id="learn" className="tab">
                  <BookOpen size={14} aria-hidden="true" /> {t("dockerfileWorkbench.learn", "Learn")}
                </Tab>
              </TabList>
              <TabPanel id="findings" className="tab-panel">
                {data ? (
                  <FindingsList
                    check={data}
                    selected={selected}
                    announce={false}
                    onSelect={(id) => {
                      setSelected(id);
                      const line = data.findings.find((f) => f.id === id)?.line;
                      if (line) editor.current?.reveal(line);
                    }}
                    onFix={(ids) => void fix(ids)}
                  />
                ) : (
                  <SkeletonRows rows={4} label={t("dockerfileWorkbench.checkingDockerfile", "Checking the Dockerfile")} />
                )}
              </TabPanel>
              <TabPanel id="optimize" className="tab-panel">
                {insightProps && <OptimizePanel {...insightProps} />}
              </TabPanel>
              <TabPanel id="security" className="tab-panel">
                {insightProps && <SecurityPanel {...insightProps} />}
              </TabPanel>
              <TabPanel id="validate" className="tab-panel">
                {insightProps && <ValidatePanel {...insightProps} />}
              </TabPanel>
              <TabPanel id="learn" className="tab-panel">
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
