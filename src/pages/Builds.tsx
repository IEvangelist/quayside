import { NoResults } from "../components/NoResults";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { open, save } from "@tauri-apps/plugin-dialog";
import {
  ChevronRight,
  CircleCheck,
  ClipboardCheck,
  CircleSlash,
  CircleX,
  Copy,
  Ellipsis,
  Eraser,
  FileCode,
  FilePlus,
  FolderInput,
  FolderOpen,
  GitCompareArrows,
  Hammer,
  Layers,
  LoaderCircle,
  PackageOpen,
  Plus,
  RotateCcw,
  ScrollText,
  SlidersHorizontal,
  Square,
  Tag,
  Timer,
  Trash,
  TriangleExclamationPoint,
  Zap,
} from "lucide-react";
import { lazy, Suspense, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { Button as AriaButton, Breadcrumb, Breadcrumbs, Cell, Link, Row, Tab, Table, TableBody, TableHeader, TabList, TabPanel, Tabs, type Key } from "react-aria-components";
import { useNavigate, useParams, useSearchParams } from "react-router";
import { ContainerArt } from "../components/art";
import { Builders } from "../components/Builders";
import { Collapsible, FocusToggle, useDetailFocus } from "../components/DetailFocus";
import { CopyButton, DetailHeader, Fact, Facts, MetaItem } from "../components/DetailLayout";
import { ListStates } from "../components/ListStates";
import { Lamp, type LampSpec } from "../components/status";
import { ActionMenu, Banner, Button, EmptyState, IconButton, SearchFilter, SkeletonRows } from "../components/ui";
import { api, type BakeOrigin, type BuildProgress, type BuildRecord, type BuildSpec, type BuildStatus, type BuildStep, type CacheOption, type EngineKind } from "../lib/api";
import { useActivity, useJobs } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { formatBytes, formatDateTime } from "../lib/format";
import { T, useLanguage, useT, type Translate } from "../lib/i18n";
import { matches, SortableColumn, sortBy, useListState, TableFrame } from "../lib/list";
import { useUi } from "../lib/ui";
import { CodeView } from "../components/FilePreview";
import { useFileDrop } from "../lib/drop";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";
import { compareHref } from "../lib/compare";
import { previousBuild } from "../lib/efficiency";
import { PageHeading } from "../components/PageHeading";
import { useAssist } from "../components/ai/useAssist";
import { buildFailureRequest } from "../lib/aiAssist";
import { DockerfileCode, FindingsList, useDockerfileCheck } from "../components/DockerfileChecks";
import { findingCounts, forgetDockerfile, recentDockerfiles, rememberDockerfile, workbenchHref, type RecentDockerfile } from "../lib/craft";
import { lastFolder, newDockerfileApi, rememberFolder, splitPath, suggestedPath } from "../lib/newDockerfile";
import { useUnsavedDockerfiles } from "../lib/dockerfileEditor";
import { chooseFolderToContainerize, containerizeHref } from "../lib/containerize";
import { bakeHref, bakeRuns, baseName, buildDuration, buildkitApi, folderOf, isBakeFile, rebakeRequest, sourceKey, useStartBake } from "../lib/buildkit";
import { BakeFiles } from "../components/BakeFiles";
import { BuildkitHistory } from "../components/BuildkitHistory";
import { DocsButton } from "../components/DocsButton";

/** The efficiency card loads with the first finished build you open. */
const BuildEfficiencyCard = lazy(() => import("../components/Efficiency").then((m) => ({ default: m.BuildEfficiencyCard })));

const BUILD_COLUMNS: (ColumnSpec & { id: string; className: string })[] = [
  { id: "name", className: "", min: 160, max: 380, grow: 1 },
  { id: "status", className: "col-status", min: 96, max: 200, keep: true },
  { id: "steps", className: "col-steps", min: 120, max: 260, hide: 2 },
  { id: "duration", className: "col-duration", min: 72, hide: 1, keep: true },
  { id: "started", className: "col-created", min: 96, hide: 3, keep: true },
  { id: "actions", className: "col-actions", fixed: true },
];

/** The builds table's headers. */
const buildColumnLabels = (t: Translate): Record<string, string> => ({
  name: t("builds.column.image", "Image"),
  status: t("builds.column.status", "Status"),
  steps: t("builds.column.steps", "Steps"),
  duration: t("builds.column.duration", "Duration"),
  started: t("builds.column.started", "Started"),
  actions: t("builds.column.actions", "Actions"),
});

const LAMP_LOOKS: Record<BuildStatus, Omit<LampSpec, "label">> = {
  running: { tone: "info", icon: LoaderCircle, spin: true },
  succeeded: { tone: "ok", icon: CircleCheck },
  failed: { tone: "danger", icon: CircleX },
  cancelled: { tone: "idle", icon: CircleSlash },
  interrupted: { tone: "warn", icon: TriangleExclamationPoint },
};

/** A build's lamp: its status as a shape and a word. */
function lampFor(t: Translate, status: BuildStatus): LampSpec {
  const label = {
    running: t("builds.status.running", "Building"),
    succeeded: t("builds.status.succeeded", "Succeeded"),
    failed: t("builds.status.failed", "Failed"),
    cancelled: t("builds.status.cancelled", "Cancelled"),
    interrupted: t("builds.status.interrupted", "Interrupted"),
  }[status];
  return { ...LAMP_LOOKS[status], label };
}

const folderName = (path: string) => path.split(/[\\/]/).filter(Boolean).pop() ?? path;

/** A cache option in a few words: its folder or reference, or that it's in the image. */
const cacheWords = (t: Translate, c: CacheOption) => {
  const where = c.kind === "inline" ? t("builds.cache.inline", "Inside the image") : c.location;
  return c.allStages ? t("builds.cache.everyStage", "{{cache}} (every stage)", { cache: where }) : where;
};

/** What people call a build: its first tag, its Bake target's name, or the folder it was built from. */
export function buildName(t: Translate, spec: BuildSpec, bake?: Pick<BakeOrigin, "target"> | null) {
  return spec.tags[0] || bake?.target || folderName(spec.context) || t("builds.untitled", "Untitled build");
}

function elapsed(r: Pick<BuildRecord, "startedMs" | "finishedMs">, now: number) {
  return Math.max(0, (r.finishedMs ?? now) - r.startedMs);
}

/** Step counts for a build; `total` comes from the engine's "n/N" counters when it reported them. */
export function stepSummary(progress: BuildProgress) {
  const total = Math.max(progress.steps.length, ...progress.steps.map((s) => s.total));
  const cached = progress.steps.filter((s) => s.status === "cached").length;
  return { total, cached };
}

function relative(t: Translate, ms: number, now: number) {
  const s = Math.round((now - ms) / 1000);
  if (s < 45) return t("builds.ago.now", "just now");
  if (s < 3600) return t("builds.ago.minutes", "{{count}} min ago", { count: Math.round(s / 60) });
  if (s < 86_400) return t("builds.ago.hours", { one: "{{count}} hour ago", other: "{{count}} hours ago" }, { count: Math.round(s / 3600) });
  return t("builds.ago.days", { one: "{{count}} day ago", other: "{{count}} days ago" }, { count: Math.round(s / 86_400) });
}

const absolute = (ms: number) => formatDateTime(ms / 1000);

/** Ticks while something is running, so live durations count up. */
function useNow(live: boolean) {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    if (!live) return;
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [live]);
  return live ? now : Date.now();
}

function useBuilds(engine: EngineKind) {
  return useQuery({
    queryKey: ["builds", engine],
    queryFn: () => api.builds(engine),
    staleTime: 0,
    refetchInterval: (q) => (q.state.data?.some((b) => b.status === "running") ? 1000 : false),
  });
}

/** Build again, edit and build again, cancel and delete, shared by the list and the detail page. A Bake target runs again through Bake. */
function useBuildActions() {
  const t = useT();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const { build, cancel, notify } = useActivity();
  const { openBuild, confirm } = useUi();
  const startBake = useStartBake();
  const refresh = () => void queryClient.invalidateQueries({ queryKey: ["builds"] });
  return {
    again: (r: BuildRecord) => {
      if (!r.bake) return navigate(`/builds/${build(r.engine, r.spec)}`);
      startBake(r.engine, rebakeRequest(r));
      navigate(bakeHref({ folder: r.bake.folder, files: r.bake.files }, [r.bake.target]));
    },
    edit: (r: BuildRecord) => (r.bake ? navigate(bakeHref({ folder: r.bake.folder, files: r.bake.files }, [r.bake.target])) : openBuild(r.spec, (id) => navigate(`/builds/${id}`))),
    // A Bake target's build is one part of its run, so Cancel stops the run.
    cancel: (r: BuildRecord) => {
      if (!r.bake) return cancel(r.id);
      const run = bakeRuns.get(sourceKey({ folder: r.bake.folder, files: r.bake.files }));
      if (run?.status === "running") cancel(run.jobId);
    },
    remove: async (r: BuildRecord, after?: () => void) => {
      const ok = await confirm({
        title: t("builds.buildActions.deleteTitle", "Delete this build of {{name}}?", { name: buildName(t, r.spec, r.bake) }),
        body: t("builds.buildActions.recordLogRemovedQuaysides", "Its record and log are removed from Quayside's history. The image it built isn't touched."),
        confirmLabel: t("builds.buildActions.deleteBuild", "Delete Build"),
      });
      if (!ok) return;
      await api.buildDelete(r.id).then(
        () => (refresh(), after?.()),
        (e: { message: string }) => notify({ tone: "danger", title: t("builds.buildActions.couldntDeleteBuild", "Couldn't delete the build"), description: e.message }, "failure"),
      );
    },
  };
}

function CacheMeter({ total, cached }: { total: number; cached: number }) {
  const t = useT();
  if (total === 0) return <span className="subtle">—</span>;
  return (
    <span className="cache-meter" title={t("builds.cacheMeter.fromCache", { one: "{{cached}} of {{count}} step came from the cache", other: "{{cached}} of {{count}} steps came from the cache" }, { cached, count: total })}>
      <span className="cache-bar" aria-hidden="true">
        <span style={{ width: `${(cached / total) * 100}%` }} />
      </span>
      <span className="num">
        {t("builds.cacheMeter.steps", { one: "{{count}} step", other: "{{count}} steps" }, { count: total })}
        {cached > 0 && <span className="subtle"> {t("builds.cacheMeter.cached", "· {{count}} cached", { count: cached })}</span>}
      </span>
    </span>
  );
}

export function BuildsPage() {
  const t = useT();
  const engine = useActiveKind();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const { openBuild, confirm } = useUi();
  const { notify } = useActivity();
  const actions = useBuildActions();
  const { data, isPending, error, refetch, isRefetching } = useBuilds(engine);
  const all = data ?? [];
  const now = useNow(all.some((b) => b.status === "running"));
  const list = useListState<"status" | "name" | "steps" | "duration" | "started">({ sort: "started", direction: "descending" });
  const startBuild = (spec?: BuildSpec) => openBuild(spec, (id) => navigate(`/builds/${id}`));

  // New Dockerfile asks where with the system's Save dialog, writes an empty file there and opens
  // it in the editor. The command palette's opens Builds with ?new=1.
  const newDockerfile = async () => {
    const picked = await save({ title: t("builds.newDockerfilePicker", "Save the new Dockerfile"), defaultPath: suggestedPath(lastFolder()) });
    if (!picked) return;
    const { folder, name } = splitPath(picked);
    try {
      const created = await newDockerfileApi.create(folder, name);
      rememberFolder(folder);
      if (created.kind === "exists") {
        notify({ tone: "info", title: t("builds.newDockerfileExists", "{{folder}} has {{name}} already, so Quayside opened it", { folder: folderName(folder), name }) }, "info");
        return navigate(workbenchHref(created.path));
      }
      rememberDockerfile(created.check);
      navigate(workbenchHref(created.check.path));
    } catch (e) {
      notify({ tone: "danger", title: t("builds.newDockerfileFailed", "Couldn't create {{name}}", { name }), description: (e as { message: string }).message }, "failure");
    }
  };
  const [params, setParams] = useSearchParams();
  const asked = useRef(false);
  useEffect(() => {
    if (params.get("new") !== "1") return void (asked.current = false);
    setParams((p) => (p.delete("new"), p), { replace: true });
    if (asked.current) return;
    asked.current = true;
    void newDockerfile();
  }, [params, setParams]);

  // Drop (or choose) a Dockerfile or a project folder to open it in the Dockerfile workbench. A
  // folder without one can be containerized instead, or baked when it has a Bake file.
  const openDockerfile = (path: string) => {
    if (isBakeFile(path)) return navigate(bakeHref({ folder: folderOf(path), files: [path] }));
    return api.buildResolveDrop(path).then(
      (target) => navigate(workbenchHref(target.file, target.context)),
      async (e: { message: string }) => {
        // i18n-ignore: the engine's message, which stays English
        const noDockerfile = e.message.startsWith("There's no Dockerfile in");
        const bakeFolder = noDockerfile ? await buildkitApi.bakeFiles(path).catch(() => null) : null;
        if (bakeFolder?.files.length) return navigate(bakeHref({ folder: bakeFolder.folder, files: [] }));
        notify(
          {
            tone: "danger",
            title: t("builds.isntDockerfile", "That isn't a Dockerfile"),
            description: e.message,
            action: noDockerfile ? { label: t("builds.containerizeFolder", "Containerize This Folder"), href: containerizeHref(path) } : undefined,
          },
          "failure",
        );
      },
    );
  };
  const dragging = useFileDrop((path) => void openDockerfile(path));
  const choose = async (directory: boolean) => {
    const picked = await open({ directory, multiple: false, title: directory ? t("builds.chooseFolderDockerfile", "Choose a folder with a Dockerfile") : t("builds.chooseDockerfile", "Choose a Dockerfile") });
    if (typeof picked === "string") void openDockerfile(picked);
  };
  const containerize = () => void chooseFolderToContainerize().then((picked) => picked && navigate(containerizeHref(picked)));

  const visible = useMemo(
    () =>
      sortBy(
        all.filter((b) => matches(list.query, buildName(t, b.spec, b.bake), b.spec.context, lampFor(t, b.status).label)),
        list.sort,
        {
          status: (b) => b.status,
          name: (b) => buildName(t, b.spec, b.bake),
          steps: (b) => stepSummary(b.progress).total,
          duration: (b) => elapsed(b, now),
          started: (b) => b.startedMs,
        },
      ),
    [all, list.query, list.sort, now, t],
  );

  const clearHistory = async () => {
    const ok = await confirm({
      title: t("builds.clearBuildHistory", "Clear build history?"),
      body: t("builds.everyFinishedBuildLog", "Every finished build and its log is removed from Quayside. Running builds and the images you built are kept."),
      confirmLabel: t("builds.clearHistory", "Clear History"),
    });
    if (!ok) return;
    try {
      const removed = await api.buildsClear(engine);
      notify({ tone: "ok", title: t("builds.cleared", { one: "Cleared {{count}} build", other: "Cleared {{count}} builds" }, { count: removed }) }, "info");
    } catch (e) {
      notify({ tone: "danger", title: t("builds.couldntClearBuildHistory", "Couldn't clear the build history"), description: (e as { message: string }).message }, "failure");
    } finally {
      void queryClient.invalidateQueries({ queryKey: ["builds"] });
    }
  };

  const labels = useMemo(() => buildColumnLabels(t), [t]);
  const layout = useColumnLayout("builds", BUILD_COLUMNS, visible);
  const columns = layout.columns;
  return (
    <div className="page builds-page">
      {dragging && (
        <div className="drop-zone" aria-hidden="true">
          <span className="drop-zone-card">
            <Hammer size={28} />
            <strong>{t("builds.dropCheckBuild", "Drop to check and build")}</strong>
            <span>{t("builds.dockerfileBakeFileFolder", "A Dockerfile, a Bake file, or a folder with one in it.")}</span>
          </span>
        </div>
      )}
      <header className="page-header">
        <div className="page-title">
          <PageHeading icon="builds">{t("builds.title", "Builds")}</PageHeading>
          {data && <span className="page-meta">{t("builds.count", { one: "{{count}} build", other: "{{count}} builds" }, { count: all.length })}</span>}
        </div>
        <div className="header-actions">
          <DocsButton />
          <Button variant="quiet" icon={Eraser} isDisabled={!all.some((b) => b.status !== "running")} onPress={() => void clearHistory()}>
            {t("builds.clearHistory", "Clear History")}
          </Button>
          <IconButton variant="default" icon={Plus} label={t("builds.newDockerfile", "New Dockerfile")} onPress={() => void newDockerfile()} />
          <Button icon={PackageOpen} onPress={containerize}>
            {t("builds.containerizeAFolder", "Containerize a Folder…")}
          </Button>
          <Button variant="primary" icon={Hammer} onPress={() => startBuild()}>
            {t("builds.build", "Build…")}
          </Button>
        </div>
      </header>

      <RecentDockerfiles onOpen={(r) => navigate(workbenchHref(r.path, r.context))} onChoose={(dir) => void choose(dir)} onNew={() => void newDockerfile()} />
      <BakeFiles />

      {all.length > 0 && (
        <div className="toolbar" role="search">
          <SearchFilter label={t("builds.filterBuilds", "Filter builds")} value={list.query} onChange={list.setQuery} placeholder={t("builds.filterImageFolderStatus", "Filter by image, folder or status…")} />
        </div>
      )}

      <div ref={layout.ref} style={{ minWidth: 0 }}>
        <ListStates
          what="builds"
          loading={t("builds.list.loading", "Loading builds")}
          failed={(engine) => t("builds.list.failed", { named: "Couldn't list builds from {{engine}}", other: "Couldn't list builds from the engine" }, { select: engine ? "named" : "other", engine: engine ?? "" })}
          fact={list.query.trim() ? <T id="builds.list.noResults.query" message="No builds match “{{query}}”." values={{ query: <span className="no-results-query">{list.query.trim()}</span> }} /> : t("builds.list.noResults.filters", "No builds match these filters.")}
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
              title={t("builds.noBuildsYet", "No builds yet")}
              actions={
                <>
                  <Button icon={PackageOpen} onPress={containerize}>
                    {t("builds.containerizeAFolder", "Containerize a Folder…")}
                  </Button>
                  <Button variant="primary" icon={Hammer} onPress={() => startBuild()}>
                    {t("builds.build", "Build…")}
                  </Button>
                </>
              }
            >
              {t("builds.buildImageFolderDockerfile", "Build an image from a folder with a Dockerfile. Every build you run shows up here with its steps, timings and full log, ready to run again. No Dockerfile yet? Containerize the folder and Quayside drafts one.")}
            </EmptyState>
          }
        >
          <TableFrame {...layout.containerProps} rows={visible.length}>
            <Table aria-label={t("builds.table", "Builds")} className="table builds-table" sortDescriptor={list.sort} onSortChange={list.setSort} onRowAction={(key) => navigate(`/builds/${key}`)}>
              <TableHeader columns={columns} dependencies={[layout.columnProps, labels]}>
                {(col) => (
                  <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className} allowsSorting={col.id !== "actions"} isRowHeader={col.id === "name"}>
                    {col.id === "actions" ? <span className="visually-hidden">{labels.actions}</span> : labels[col.id]}
                  </SortableColumn>
                )}
              </TableHeader>
              <TableBody items={visible} dependencies={[columns, now, t]}>
                {(b) => {
                  const name = buildName(t, b.spec, b.bake);
                  const steps = stepSummary(b.progress);
                  const running = b.status === "running";
                  return (
                    // React Aria keeps a row's cells until its build or the clock changes, and running builds count up.
                    <Row id={b.id} columns={columns} className="react-aria-Row row-enter" dependencies={[now, t]}>
                      {(col) => {
                        switch (col.id) {
                          case "name":
                            return (
                              <Cell textValue={name}>
                                <span className="build-cell">
                                  <span className="build-name-line">
                                    <Link className="cell-title cell-link mono" href={`/builds/${b.id}`} translate="no">
                                      <span title={name}>{name}</span>
                                    </Link>
                                    {b.bake && (
                                      <span className="tag" title={t("builds.targetBakeRun", "The {{target}} target of a Bake run", { target: b.bake.target })}>
                                        {t("builds.bake", "Bake")}
                                      </span>
                                    )}
                                  </span>
                                  <span className="build-context mono" title={b.spec.context} translate="no">
                                    {b.spec.context}
                                  </span>
                                </span>
                              </Cell>
                            );
                          case "status":
                            return (
                              <Cell textValue={lampFor(t, b.status).label}>
                                <Lamp spec={lampFor(t, b.status)} />
                              </Cell>
                            );
                          case "steps":
                            return (
                              <Cell textValue={t("builds.cacheMeter.steps", { one: "{{count}} step", other: "{{count}} steps" }, { count: steps.total })}>
                                <CacheMeter {...steps} />
                              </Cell>
                            );
                          case "duration":
                            return (
                              <Cell>
                                <span className="num muted">{buildDuration(elapsed(b, now))}</span>
                              </Cell>
                            );
                          case "started":
                            return (
                              <Cell textValue={absolute(b.startedMs)}>
                                <span className="num muted" title={absolute(b.startedMs)}>
                                  {relative(t, b.startedMs, now)}
                                </span>
                              </Cell>
                            );
                          default:
                            return (
                              <Cell>
                                <span className="cell-actions">
                                  <ActionMenu
                                    label={t("builds.actions", "Actions for {{name}}", { name })}
                                    actions={[
                                      running
                                        ? { id: "cancel", label: b.bake ? t("builds.cancelBake", "Cancel Bake") : t("builds.cancelBuild", "Cancel Build"), icon: Square }
                                        : { id: "again", label: b.bake ? t("builds.bakeAgain", "Bake Again") : t("builds.buildAgain", "Build Again"), icon: RotateCcw },
                                      { id: "edit", label: b.bake ? t("builds.openBake", "Open in Bake") : t("builds.editBuildAgain", "Edit and Build Again…"), icon: SlidersHorizontal },
                                      { id: "log", label: t("builds.viewLog", "View Log"), icon: ScrollText },
                                      { id: "copy", label: t("builds.copyFolderPath", "Copy Folder Path"), icon: Copy },
                                      { id: "delete", label: t("builds.delete", "Delete…"), icon: Trash, danger: true, separatorBefore: true, disabled: running },
                                    ]}
                                    onAction={(id) => {
                                      if (id === "again") actions.again(b);
                                      else if (id === "cancel") actions.cancel(b);
                                      else if (id === "edit") actions.edit(b);
                                      else if (id === "log") navigate(`/builds/${b.id}?tab=log`);
                                      else if (id === "copy") void navigator.clipboard.writeText(b.spec.context).then(() => notify({ tone: "ok", title: t("builds.copiedFolderPath", "Copied folder path") }, "info"));
                                      else void actions.remove(b);
                                    }}
                                    trigger={
                                      <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={t("builds.moreActions", "More actions for {{name}}", { name })}>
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
        </ListStates>
      </div>

      {!isPending && !error && (
        <div className="drop-hint" data-active={dragging || undefined}>
          <FolderInput className="drop-hint-icon" size={20} aria-hidden="true" />
          <span className="drop-hint-text">
            <strong>{t("builds.dropDockerfileProjectFolder", "Drop a Dockerfile or project folder anywhere on this page")}</strong>
            <span>{t("builds.quaysideChecksDockerfileShows", "Quayside checks the Dockerfile and shows what to fix, then you build from there.")}</span>
          </span>
          <span className="drop-hint-actions">
            <Button size="sm" variant="quiet" onPress={() => void choose(false)}>
              {t("builds.chooseDockerfileButton", "Choose Dockerfile…")}
            </Button>
            <Button size="sm" onPress={() => void choose(true)}>
              {t("builds.chooseFolder", "Choose Folder…")}
            </Button>
          </span>
        </div>
      )}

      <Builders />
      <BuildkitHistory />
    </div>
  );
}

/** Dockerfiles opened in the workbench, newest first, each with what its last check found. */
function RecentDockerfiles({ onOpen, onChoose, onNew }: { onOpen: (r: RecentDockerfile) => void; onChoose: (directory: boolean) => void; onNew: () => void }) {
  const t = useT();
  const [list, setList] = useState(recentDockerfiles);
  const unsaved = useUnsavedDockerfiles();
  return (
    <section className="df-recent" aria-labelledby="df-recent-title">
      <div className="df-recent-head">
        <h2 id="df-recent-title" className="df-recent-title">
          {t("builds.recentDockerfiles.dockerfiles", "Dockerfiles")}
        </h2>
        <span className="subtle df-recent-lede">{t("builds.recentDockerfiles.checkDockerfileProblemsLearn", "Check a Dockerfile for problems, learn what each instruction does, and fix it before you build.")}</span>
        <span className="df-recent-actions">
          {list.length > 0 && (
            <Button size="sm" icon={FilePlus} onPress={onNew}>
              {t("builds.recentDockerfiles.newDockerfile", "New Dockerfile…")}
            </Button>
          )}
          <Button size="sm" icon={FileCode} onPress={() => onChoose(false)}>
            {t("builds.recentDockerfiles.openDockerfile", "Open Dockerfile…")}
          </Button>
          <Button size="sm" icon={FolderOpen} onPress={() => onChoose(true)}>
            {t("builds.recentDockerfiles.openFolder", "Open Folder…")}
          </Button>
        </span>
      </div>
      {list.length === 0 && (
        <div className="df-recent-empty">
          <span className="subtle">{t("builds.recentDockerfiles.empty", "Dockerfiles you open or create are listed here with what Quayside's checks found.")}</span>
          <Button size="sm" icon={FilePlus} onPress={onNew}>
            {t("builds.recentDockerfiles.newDockerfile", "New Dockerfile…")}
          </Button>
        </div>
      )}
      {list.length > 0 && (
        <ul className="df-recent-list">
          {list.map((r) => (
            <li key={r.path} className="df-recent-item">
              <Link className="df-recent-link" onPress={() => onOpen(r)}>
                <FileCode size={16} aria-hidden="true" />
                <span className="df-recent-text">
                  <span className="df-recent-name mono" translate="no">
                    {folderName(r.path)}
                  </span>
                  <span className="df-recent-folder mono truncate subtle" title={r.path} translate="no">
                    {r.context}
                  </span>
                </span>
                <span className="df-recent-counts">
                  {unsaved.has(r.path) && (
                    <span className="tag" data-tone="warn">
                      {t("builds.recentDockerfiles.unsaved", "Unsaved")}
                    </span>
                  )}
                  {r.problems > 0 && <Lamp spec={{ tone: "danger", label: t("builds.problems", { one: "{{count}} problem", other: "{{count}} problems" }, { count: r.problems }), icon: CircleX }} />}
                  {r.warnings > 0 && <Lamp spec={{ tone: "warn", label: t("builds.warnings", { one: "{{count}} warning", other: "{{count}} warnings" }, { count: r.warnings }), icon: TriangleExclamationPoint }} />}
                  {r.problems + r.warnings === 0 && <Lamp spec={{ tone: "ok", label: t("builds.recentDockerfiles.noWarnings", "No warnings"), icon: CircleCheck }} />}
                </span>
              </Link>
              <IconButton
                size="sm"
                icon={Eraser}
                label={t("builds.recentDockerfiles.removeFromList", "Remove {{name}} from this list", { name: folderName(r.path) })}
                tooltip={t("builds.recentDockerfiles.removeListTooltip", "Remove from list")}
                onPress={() => {
                  forgetDockerfile(r.path);
                  setList(recentDockerfiles());
                }}
              />
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

/** A Dockerfile instruction with its keyword (FROM, RUN, COPY…) set apart, as in an editor. */
function Instruction({ text }: { text: string }) {
  const m = /^([A-Za-z]+)(\s.*)?$/.exec(text);
  if (!m || m[1] !== m[1].toUpperCase()) return <>{text}</>;
  return (
    <>
      <span className="step-keyword">{m[1]}</span>
      {m[2]}
    </>
  );
}

const squash = (s: string) => s.replace(/\\\s*$/, "").replace(/\s+/g, " ").trim();

/** The Dockerfile line a failed step came from, matched by its instruction text. */
export function failingLine(dockerfile: string, instruction: string | undefined) {
  if (!instruction) return null;
  const target = squash(instruction);
  const keyword = target.split(" ")[0].toUpperCase();
  const lines = dockerfile.split("\n");
  for (let i = 0; i < lines.length; i++) {
    const line = squash(lines[i]);
    if (line && line.split(" ")[0].toUpperCase() === keyword && target.startsWith(line.slice(0, 60))) return i + 1;
  }
  return null;
}

function DockerfileView({ record }: { record: BuildRecord }) {
  const t = useT();
  const { tag } = useLanguage();
  const navigate = useNavigate();
  const file = useQuery({ queryKey: ["builds", "dockerfile", record.id], queryFn: () => api.buildDockerfile(record.id), staleTime: 5_000, retry: false });
  // An inline Dockerfile lives in the Bake file, which the checks can't read as one.
  const check = useDockerfileCheck(file.data && !file.data.inline ? file.data.path : null, record.spec.context);
  const [selected, setSelected] = useState<string | null>(null);
  const failed = record.progress.steps.find((s) => s.status === "failed")?.instruction;
  if (file.isPending) return <SkeletonRows rows={6} label={t("builds.dockerfileView.loadingDockerfile", "Loading the Dockerfile")} />;
  if (file.error) return <Banner tone="warn" icon={TriangleExclamationPoint} title={t("builds.dockerfileView.couldntShowDockerfile", "Couldn't show the Dockerfile")}>{file.error.message}</Banner>;
  const mark = failingLine(file.data.text, failed);
  const counts = check.data ? findingCounts(check.data.findings) : null;
  if (file.data.inline) {
    return (
      <div className="build-dockerfile">
        <div className="build-log-bar">
          <span className="subtle truncate" title={file.data.path}>
            <T id="builds.dockerfileView.writtenInline" message="Written inline in {{file}}" values={{ file: <span className="mono">{folderName(file.data.path)}</span> }} />
          </span>
          {mark && <span className="tag tag-danger">{t("builds.dockerfileView.failedOnLine", "Failed on line {{line}}", { line: String(mark) })}</span>}
          <span className="toolbar-spacer" />
          <CopyButton value={file.data.text} label={t("builds.dockerfileView.copyDockerfile", "Copy the Dockerfile")} />
        </div>
        <div className="build-dockerfile-body" tabIndex={0} role="region" aria-label={baseName(file.data.path)}>
          <CodeView text={file.data.text.replace(/\r?\n$/, "")} lang="docker" mark={mark} />
        </div>
      </div>
    );
  }
  return (
    <div className="build-dockerfile">
      <div className="build-log-bar">
        <span className="mono subtle truncate" title={file.data.path} translate="no">
          {file.data.path}
        </span>
        {mark && <span className="tag tag-danger">{t("builds.dockerfileView.failedOnLine", "Failed on line {{line}}", { line: String(mark) })}</span>}
        {counts && counts.problems + counts.warnings > 0 && (
          <span className="subtle">
            {new Intl.ListFormat(tag, { style: "short", type: "unit" }).format(
              [
                counts.problems ? t("builds.problems", { one: "{{count}} problem", other: "{{count}} problems" }, { count: counts.problems }) : "",
                counts.warnings ? t("builds.warnings", { one: "{{count}} warning", other: "{{count}} warnings" }, { count: counts.warnings }) : "",
              ].filter(Boolean),
            )}
          </span>
        )}
        <span className="toolbar-spacer" />
        <CopyButton value={file.data.path} label={t("builds.dockerfileView.copyDockerfilePath", "Copy Dockerfile path")} />
        <Button size="sm" icon={ClipboardCheck} onPress={() => navigate(workbenchHref(file.data.path, record.spec.context))}>
          {t("builds.dockerfileView.openWorkbench", "Open in Workbench")}
        </Button>
      </div>
      {check.data ? (
        <>
          {check.data.text !== file.data.text && (
            <Banner tone="info" icon={TriangleExclamationPoint} title={t("builds.dockerfileView.dockerfileChangedSinceBuild", "The Dockerfile changed since this build")} quiet>
              {t("builds.dockerfileView.checksBelowFileNow", "The checks below are for the file as it is now.")}
            </Banner>
          )}
          <div className="df-workbench df-workbench-compact">
            <div className="df-source">
              <DockerfileCode check={check.data} selected={selected} onSelect={setSelected} failedLine={check.data.text === file.data.text ? mark : null} />
            </div>
            <div className="df-side">
              <FindingsList check={check.data} selected={selected} onSelect={setSelected} />
            </div>
          </div>
        </>
      ) : (
        <div className="build-dockerfile-body" tabIndex={0} role="region" aria-label={baseName(file.data.path)}>
          <CodeView text={file.data.text.replace(/\r?\n$/, "")} lang="docker" mark={mark} />
        </div>
      )}
    </div>
  );
}

/** A step's identity: its number repeats in each stage of a multi-stage build. */
const stepKey = (s: BuildStep) => `${s.stage ?? ""}:${s.index}`;

/** One step: its status, instruction and timing; steps with output expand to show it. */
function StepRow({ step, now, open, onToggle }: { step: BuildStep; now: number; open: boolean; onToggle: () => void }) {
  const t = useT();
  const lamp: LampSpec =
    step.status === "running"
      ? lampFor(t, "running")
      : step.status === "failed"
        ? lampFor(t, "failed")
        : step.status === "cancelled"
          ? { tone: "idle", label: t("builds.stepRow.stopped", "Stopped"), icon: CircleSlash }
          : step.status === "cached"
            ? { tone: "info", label: t("builds.stepRow.cached", "Cached"), icon: Zap }
            : { tone: "ok", label: t("builds.stepRow.done", "Done"), icon: CircleCheck };
  const ms = step.startedMs ? (step.finishedMs ?? now) - step.startedMs : null;
  const hasOutput = step.output.length > 0;
  const body = (
    <>
      <Lamp spec={lamp} hideLabel />
      <span className="step-index num">
        {step.stage && <span className="step-stage mono" translate="no">{step.stage}</span>}
        {step.index}/{step.total}
      </span>
      <span className="step-instruction mono truncate" title={step.instruction} translate="no">
        <Instruction text={step.instruction} />
      </span>
      {step.status === "cached" && <span className="tag">{t("builds.stepRow.cached", "Cached")}</span>}
      <span className="step-time num">{ms != null && step.status !== "cached" ? buildDuration(ms) : ""}</span>
      <ChevronRight size={14} className="step-chevron" aria-hidden="true" data-hidden={!hasOutput || undefined} />
    </>
  );
  return (
    <li className="step" data-status={step.status} data-open={open || undefined}>
      {hasOutput ? (
        <AriaButton className="step-row" aria-expanded={open} onPress={onToggle}>
          {body}
        </AriaButton>
      ) : (
        <div className="step-row">{body}</div>
      )}
      {open && hasOutput && (
        <pre className="step-output mono" translate="no">
          {step.output.join("\n")}
        </pre>
      )}
    </li>
  );
}

const LOG_LINES = 10_000;
/** How much log text the viewer keeps; older text is dropped and counted so line numbers stay right. */
const LOG_KEEP = 4 * 1024 * 1024;

interface FollowedLog {
  text: string;
  /** Lines dropped from the front to stay under LOG_KEEP. */
  dropped: number;
  next: number;
}

/** Appends a newly read chunk, trimming whole lines from the front once the text gets too long. */
export function appendLog(log: FollowedLog, chunk: { text: string; next: number }): FollowedLog {
  // The file shrank, so it was replaced and this chunk starts it again.
  if (chunk.next < log.next) return { text: chunk.text, dropped: 0, next: chunk.next };
  let text = log.text + chunk.text;
  let dropped = log.dropped;
  if (text.length > LOG_KEEP) {
    const cut = text.indexOf("\n", text.length - LOG_KEEP);
    if (cut >= 0) {
      for (let i = text.indexOf("\n"); i >= 0 && i <= cut; i = text.indexOf("\n", i + 1)) dropped++;
      text = text.slice(cut + 1);
    }
  }
  return { text, dropped, next: chunk.next };
}

/** Follows a build's log: a running build streams what it writes; a finished one is read once, in chunks. */
function useBuildLog(id: string, running: boolean) {
  const [log, setLog] = useState<FollowedLog>({ text: "", dropped: 0, next: 0 });
  const [streamed, setStreamed] = useState(false);
  const [streamError, setStreamError] = useState<Error | null>(null);
  const next = useRef(0);
  useEffect(() => {
    next.current = 0;
    setLog({ text: "", dropped: 0, next: 0 });
    setStreamed(false);
    setStreamError(null);
  }, [id]);
  useEffect(() => {
    if (!running) return;
    const jobId = crypto.randomUUID();
    let disposed = false;
    api
      .followBuildLog(id, next.current, jobId, (chunk) => {
        if (disposed) return;
        if (chunk.next !== next.current || chunk.text) setLog((current) => appendLog(current, chunk));
        next.current = chunk.next;
        setStreamed(true);
      })
      .catch((e: { message: string }) => !disposed && setStreamError(new Error(e.message)));
    return () => {
      disposed = true;
      void api.cancelJob(jobId);
    };
  }, [id, running]);
  const query = useQuery({
    queryKey: ["builds", "log", id],
    queryFn: async ({ signal }) => {
      // A long log arrives in a few chunks; read until caught up.
      for (let i = 0; i < 16; i++) {
        const chunk = await api.buildLog(id, next.current);
        // Another build was opened while this read was in flight; its log is no longer ours to write.
        if (signal.aborted) break;
        const done = chunk.next === next.current || chunk.text === "";
        if (chunk.next !== next.current || chunk.text) setLog((current) => appendLog(current, chunk));
        next.current = chunk.next;
        if (done) break;
      }
      return next.current;
    },
    // Once the build ends, this reads anything the stream didn't get to.
    enabled: !running,
    staleTime: 0,
    gcTime: 0,
  });
  const error = running ? streamError : query.error;
  return { ...log, isPending: !streamed && !error && (running || query.isPending), error };
}

function BuildLogView({ id, running }: { id: string; running: boolean }) {
  const t = useT();
  const { notify } = useActivity();
  const [query, setQuery] = useState("");
  const log = useBuildLog(id, running);
  const lines = useMemo(() => (log.text ?? "").replace(/\n$/, "").split("\n"), [log.text]);
  const offset = Math.max(0, lines.length - LOG_LINES);
  const shown = useMemo(() => {
    const tail = lines.slice(offset).map((text, i) => ({ n: log.dropped + offset + i + 1, text }));
    const q = query.trim().toLowerCase();
    return q ? tail.filter((l) => l.text.toLowerCase().includes(q)) : tail;
  }, [lines, offset, query, log.dropped]);

  // Follow the end of the log while the build runs, unless you've scrolled up to read.
  const ref = useRef<HTMLDivElement>(null);
  const pinned = useRef(true);
  useLayoutEffect(() => {
    const el = ref.current;
    if (el && running && pinned.current && !query) el.scrollTop = el.scrollHeight;
  }, [shown, running, query]);

  if (log.isPending) return <SkeletonRows rows={6} label={t("builds.buildLogView.loadingLog", "Loading the log")} />;
  if (log.error) return <Banner tone="danger" icon={TriangleExclamationPoint} title={t("builds.buildLogView.couldntReadLog", "Couldn't read the log")}>{log.error.message}</Banner>;
  if (!log.text) return <EmptyState title={t("builds.buildLogView.noOutputYet", "No output yet")}>{running ? t("builds.buildLogView.logFillsBuildPrints", "The log fills in as the build prints.") : t("builds.buildLogView.buildDidntPrintAnything", "This build didn't print anything.")}</EmptyState>;
  return (
    <div className="build-log">
      <div className="build-log-bar">
        <SearchFilter label={t("builds.buildLogView.filterLog", "Filter the log")} value={query} onChange={setQuery} placeholder={t("builds.buildLogView.filterLines", "Filter lines…")} />
        <span className="subtle num">
          {query
            ? t("builds.buildLogView.linesMatch", { one: "{{count}} line match", other: "{{count}} lines match" }, { count: shown.length })
            : log.dropped + offset > 0
              ? t("builds.buildLogView.linesShowingLast", { one: "{{count}} line · showing the last {{shown}}", other: "{{count}} lines · showing the last {{shown}}" }, { count: log.dropped + lines.length, shown: Math.min(lines.length, LOG_LINES) })
              : t("builds.buildLogView.lines", { one: "{{count}} line", other: "{{count}} lines" }, { count: log.dropped + lines.length })}
        </span>
        <span className="toolbar-spacer" />
        <Button size="sm" icon={Copy} onPress={() => void navigator.clipboard.writeText(log.text).then(() => notify({ tone: "ok", title: t("builds.buildLogView.copiedBuildLog", "Copied the build log") }, "info"))}>
          {t("builds.buildLogView.copyLog", "Copy Log")}
        </Button>
      </div>
      <div
        className="build-log-body mono"
        ref={ref}
        tabIndex={0}
        aria-label={t("builds.buildLogView.buildLog", "Build log")}
        onScroll={(e) => {
          const el = e.currentTarget;
          pinned.current = el.scrollHeight - el.scrollTop - el.clientHeight < 24;
        }}
      >
        {shown.length === 0 && query && (
          <div className="logs-no-results">
            <NoResults
              what="lines"
              fact={query.trim() ? <T id="builds.buildLogView.noResults.query" message="No lines match “{{query}}”." values={{ query: <span className="no-results-query">{query.trim()}</span> }} /> : t("builds.buildLogView.noResults.filters", "No lines match these filters.")}
              query={query}
              onClear={() => setQuery("")}
              clearLabel={t("builds.buildLogView.clearFilter", "Clear Filter")}
            />
          </div>
        )}
        {shown.map((l) => (
          <div key={l.n} className="build-log-line" data-error={/\b(error|failed)\b/i.test(l.text) || undefined}>
            <span className="build-log-n" aria-hidden="true">
              {l.n}
            </span>
            <span translate="no">{l.text || " "}</span>
          </div>
        ))}
      </div>
    </div>
  );
}

/** The failure, with Diagnose beside it when AI is on. */
function BuildFailedBanner({ record }: { record: BuildRecord }) {
  const t = useT();
  const explain = useAssist(buildFailureRequest(record));
  return (
    <>
      <Banner tone="danger" icon={CircleX} title={t("builds.buildFailedBanner.buildFailed", "The build failed")} actions={explain.button}>
        {record.error}
      </Banner>
      {explain.panel}
    </>
  );
}

/** Keyed by id so a different build starts with a fresh log, open steps and so on. */
export function BuildDetailPage() {
  const { id = "" } = useParams();
  return <BuildDetail key={id} id={id} />;
}

function BuildDetail({ id }: { id: string }) {
  const t = useT();
  const [params, setParams] = useSearchParams();
  const navigate = useNavigate();
  const actions = useBuildActions();
  const focus = useDetailFocus("steps");
  // A build you just started may not be on disk for a moment; keep looking while it runs.
  const starting = useJobs((jobs) => jobs.some((j) => j.id === id && j.status === "running"));
  const record = useQuery({
    queryKey: ["builds", "one", id],
    queryFn: () => api.buildGet(id),
    staleTime: 0,
    refetchInterval: (q) => (q.state.data?.status === "running" ? 1000 : !q.state.data && starting ? 300 : false),
    retry: false,
  });
  const r = record.data;
  const running = r?.status === "running";
  const now = useNow(running);
  const tab = params.get("tab") ?? "steps";
  const [openSteps, setOpenSteps] = useState<Set<string>>(new Set());
  const engine = useActiveKind();
  // The build before this one of the same tag, when both recorded the image they made.
  const history = useQuery({ queryKey: ["builds", r?.engine ?? engine], queryFn: () => api.builds(r?.engine ?? engine), staleTime: 30_000, enabled: r?.status === "succeeded" });
  const previous = r && history.data ? previousBuild(history.data, r) : null;
  const compareWith = r?.status === "succeeded" && r.engine === engine && r.imageId && previous?.imageId && previous.imageId !== r.imageId ? previous.imageId : null;
  // Smaller, faster images: offered once a build has finished on the engine in use.
  const optimize = useAssist({
    label: t("builds.buildDetail.optimizeDockerfile", "Optimize Dockerfile"),
    subject: r ? buildName(t, r.spec, r.bake) : "",
    enabled: !!r && r.status !== "running" && r.engine === engine,
    input: () => ({ assist: "dockerfile", engine: r!.engine, build: r!.id }),
  });

  // Failed steps open on their own; that's where the answer is.
  const failedStep = r?.progress.steps.find((s) => s.status === "failed");
  const failedIndex = failedStep ? stepKey(failedStep) : null;
  useEffect(() => {
    if (failedIndex != null) setOpenSteps((s) => new Set([...s, failedIndex]));
  }, [failedIndex]);

  if (record.isPending || (!record.data && starting)) {
    return (
      <div className="page">
        <SkeletonRows rows={3} label={t("builds.buildDetail.loadingBuild", "Loading build")} />
      </div>
    );
  }
  if (!r) {
    return (
      <div className="page">
        <EmptyState
          art={<ContainerArt />}
          title={t("builds.buildDetail.buildNoLongerHistory", "This build is no longer in the history")}
          actions={
            <Button variant="primary" onPress={() => navigate("/builds")}>
              {t("builds.buildDetail.backBuilds", "Back to Builds")}
            </Button>
          }
        >
          {t("builds.buildDetail.mayHaveBeenDeleted", "It may have been deleted, or cleared with the rest of the history.")}
        </EmptyState>
      </div>
    );
  }

  const name = buildName(t, r.spec, r.bake);
  const steps = stepSummary(r.progress);
  const imageHref = r.status === "succeeded" && r.spec.tags[0] ? `/images/${encodeURIComponent(r.spec.tags[0])}` : null;
  const runningStep = r.progress.steps.find((s) => s.status === "running");

  return (
    <div className="page page-detail" data-focus={focus.expanded || undefined}>
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/builds">{t("builds.buildDetail.builds", "Builds")}</Link>
          </Breadcrumb>
          <Breadcrumb>
            <Link aria-current="page">{name}</Link>
          </Breadcrumb>
        </Breadcrumbs>
      </div>

      <Collapsible collapsed={focus.expanded}>
        <DetailHeader
          title={name}
          status={
            <>
              <Lamp spec={lampFor(t, r.status)} />
              {running && runningStep && <MetaItem>{t("builds.buildDetail.step", "Step {{step}} of {{count}}", { step: runningStep.index, count: runningStep.total })}</MetaItem>}
              <MetaItem>{running ? t("builds.buildDetail.soFar", "{{duration}} so far", { duration: buildDuration(elapsed(r, now)) }) : t("builds.buildDetail.took", "Took {{duration}}", { duration: buildDuration(elapsed(r, now)) })}</MetaItem>
              <MetaItem title={absolute(r.startedMs)}>{t("builds.buildDetail.started", "Started {{when}}", { when: relative(t, r.startedMs, now) })}</MetaItem>
              {optimize.button}
            </>
          }
          actions={
            <>
              <IconButton icon={Trash} label={t("builds.buildDetail.deleteBuildLabel", "Delete this build of {{name}}", { name })} tooltip={running ? t("builds.buildDetail.cancelBuildDelete", "Cancel the build to delete it") : t("builds.buildDetail.deleteBuild", "Delete build")} isDisabled={running} onPress={() => void actions.remove(r, () => navigate("/builds"))} />
              {compareWith && (
                <Button icon={GitCompareArrows} onPress={() => navigate(compareHref({ kind: "local", ref: compareWith }, { kind: "local", ref: r.imageId! }))}>
                  {t("builds.buildDetail.comparePreviousBuild", "Compare with Previous Build")}
                </Button>
              )}
              {imageHref && r.engine === engine && (
                <Button icon={ClipboardCheck} onPress={() => navigate(`${imageHref}?tab=readiness`)}>
                  {t("builds.buildDetail.checkReadiness", "Check Readiness")}
                </Button>
              )}
              <Button icon={r.bake ? Layers : SlidersHorizontal} onPress={() => actions.edit(r)}>
                {r.bake ? t("builds.buildDetail.openBake", "Open in Bake") : t("builds.buildDetail.editBuildAgain", "Edit and Build Again…")}
              </Button>
              {running ? (
                <Button icon={Square} onPress={() => actions.cancel(r)}>
                  {r.bake ? t("builds.buildDetail.cancelBake", "Cancel Bake") : t("builds.buildDetail.cancelBuild", "Cancel Build")}
                </Button>
              ) : (
                <Button variant="primary" icon={RotateCcw} onPress={() => actions.again(r)}>
                  {r.bake ? t("builds.buildDetail.bakeAgain", "Bake {{target}} Again", { target: r.bake.target }) : t("builds.buildDetail.buildAgain", "Build Again")}
                </Button>
              )}
            </>
          }
        />
        {optimize.panel}
        <Facts
          fold
          label={t("builds.buildDetail.aboutBuild", "About this build of {{name}}", { name })}
          after={
            r.status === "succeeded" ? (
              <Suspense fallback={null}>
                <BuildEfficiencyCard record={r} />
              </Suspense>
            ) : null
          }
        >
          <Fact icon={FolderOpen} label={t("builds.buildDetail.folder", "Folder")} wide action={<CopyButton value={r.spec.context} label={t("builds.buildDetail.copyFolderPath", "Copy folder path")} />}>
            <span className="mono truncate fact-line" title={r.spec.context} translate="no">
              {r.spec.context}
            </span>
          </Fact>
          <Fact icon={FileCode} label={t("builds.buildDetail.dockerfile", "Dockerfile")}>
            {r.spec.dockerfile ? (
              <span className="mono truncate fact-line" title={r.spec.dockerfile} translate="no">
                {folderName(r.spec.dockerfile)}
              </span>
            ) : (
              <span className="subtle">{t("builds.buildDetail.oneFolder", "The one in the folder")}</span>
            )}
          </Fact>
          <Fact icon={Tag} label={t("builds.buildDetail.image", "Image")}>
            {r.spec.tags[0] ? (
              imageHref ? (
                <Link className="cell-link mono" href={imageHref} translate="no">
                  {r.spec.tags[0]}
                </Link>
              ) : (
                <span className="mono" translate="no">
                  {r.spec.tags[0]}
                </span>
              )
            ) : (
              <span className="subtle">{t("builds.buildDetail.untagged", "Untagged")}</span>
            )}
          </Fact>
          <Fact icon={Zap} label={t("builds.buildDetail.cache", "Cache")}>
            {r.spec.noCache
              ? t("builds.buildDetail.turnedOff", "Turned off")
              : steps.total
                ? t("builds.buildDetail.cached", { one: "{{cached}} of {{count}} step cached", other: "{{cached}} of {{count}} steps cached" }, { cached: steps.cached, count: steps.total })
                : "—"}
          </Fact>
          {r.spec.target && (
            <Fact icon={Layers} label={t("builds.buildDetail.targetStage", "Target stage")}>
              <span className="mono">{r.spec.target}</span>
            </Fact>
          )}
          {r.spec.buildArgs.length > 0 && (
            <Fact icon={SlidersHorizontal} label={t("builds.buildDetail.buildArguments", "Build arguments")}>
              <span className="mono truncate fact-line" title={r.spec.buildArgs.map((a) => `${a.key}=${a.value}`).join("\n")} translate="no">
                {r.spec.buildArgs.map((a) => a.key).join(", ")}
              </span>
            </Fact>
          )}
          {r.bake && (
            <Fact icon={Layers} label={t("builds.buildDetail.bakeTarget", "Bake target")}>
              <span className="fact-line truncate">
                <Link className="cell-link mono" href={bakeHref({ folder: r.bake.folder, files: r.bake.files }, [r.bake.target])} translate="no">
                  {r.bake.target}
                </Link>
                <span className="subtle"> {t("builds.buildDetail.inFiles", "in {{files}}", { files: r.bake.files.length ? r.bake.files.map(folderName).join(", ") : folderName(r.bake.folder) })}</span>
              </span>
            </Fact>
          )}
          {(r.spec.builder || r.bake?.builder) && (
            <Fact icon={Hammer} label={t("builds.buildDetail.builder", "Builder")}>
              <span className="mono truncate fact-line" translate="no">
                {r.spec.builder ?? r.bake?.builder}
              </span>
            </Fact>
          )}
          {(r.spec.cacheFrom?.length ?? 0) > 0 && (
            <Fact icon={Zap} label={t("builds.buildDetail.cacheRead", "Cache read from")}>
              <span className="mono truncate fact-line" title={r.spec.cacheFrom!.map((c) => cacheWords(t, c)).join("\n")} translate="no">
                {r.spec.cacheFrom!.map((c) => cacheWords(t, c)).join(", ")}
              </span>
            </Fact>
          )}
          {r.spec.cacheTo && (
            <Fact icon={Zap} label={t("builds.buildDetail.cacheSaved", "Cache saved to")}>
              <span className="mono truncate fact-line" title={cacheWords(t, r.spec.cacheTo)} translate="no">
                {cacheWords(t, r.spec.cacheTo)}
              </span>
            </Fact>
          )}
          <Fact icon={Timer} label={t("builds.buildDetail.duration", "Duration")}>
            <span className="num">{buildDuration(elapsed(r, now))}</span>
          </Fact>
        </Facts>
      </Collapsible>

      {r.status === "failed" && r.error && <BuildFailedBanner record={r} />}
      {r.status === "interrupted" && (
        <Banner tone="warn" icon={TriangleExclamationPoint} title={t("builds.buildDetail.buildWasCutShort", "This build was cut short")}>
          {t("builds.buildDetail.quaysideClosedWhileWas", "Quayside closed while it was running, so it never finished. Build it again to get the image.")}
        </Banner>
      )}

      <Tabs className="tabs" selectedKey={tab} onSelectionChange={(k: Key) => setParams((p) => (p.set("tab", String(k)), p), { replace: true })}>
        <div className="tabs-bar">
          <TabList className="tab-list" aria-label={t("builds.buildDetail.buildViews", "Build views")}>
            <Tab id="steps" className="tab">
              {steps.total ? t("builds.buildDetail.tab.stepsCount", "Steps ({{count}})", { count: steps.total }) : t("builds.buildDetail.tab.steps", "Steps")}
            </Tab>
            <Tab id="dockerfile" className="tab">
              {t("builds.buildDetail.dockerfile", "Dockerfile")}
            </Tab>
            <Tab id="log" className="tab">
              {r.logBytes ? t("builds.buildDetail.tab.logSize", "Log · {{size}}", { size: formatBytes(r.logBytes) }) : t("builds.buildDetail.tab.log", "Log")}
            </Tab>
          </TabList>
          <FocusToggle expanded={focus.expanded} onToggle={focus.toggle} />
        </div>
        <TabPanel id="steps" className="tab-panel">
          {r.progress.steps.length === 0 ? (
            <EmptyState title={running ? t("builds.buildDetail.waitingFirstStep", "Waiting for the first step") : t("builds.buildDetail.noStepsWereReported", "No steps were reported")}>
              {running ? t("builds.buildDetail.stepsAppearHereEngine", "Steps appear here as the engine reaches them.") : t("builds.buildDetail.engineStoppedBeforeReaching", "The engine stopped before reaching a step. The log has what it printed.")}
            </EmptyState>
          ) : (
            <ol className="steps">
              {r.progress.steps.map((s) => (
                <StepRow
                  key={stepKey(s)}
                  step={s}
                  now={now}
                  open={openSteps.has(stepKey(s)) || s.status === "running"}
                  onToggle={() =>
                    setOpenSteps((set) => {
                      const next = new Set(set);
                      if (next.has(stepKey(s))) next.delete(stepKey(s));
                      else next.add(stepKey(s));
                      return next;
                    })
                  }
                />
              ))}
              {r.progress.exporting && (
                <li className="step" data-status="running">
                  <div className="step-row">
                    <Lamp spec={lampFor(t, "running")} hideLabel />
                    <span className="step-index" />
                    <span className="step-instruction">{t("builds.buildDetail.savingImage", "Saving the image…")}</span>
                  </div>
                </li>
              )}
            </ol>
          )}
        </TabPanel>
        <TabPanel id="dockerfile" className="tab-panel">
          <DockerfileView record={r} />
        </TabPanel>
        <TabPanel id="log" className="tab-panel">
          <BuildLogView id={r.id} running={running} />
        </TabPanel>
      </Tabs>
    </div>
  );
}
