import { NoResults } from "../components/NoResults";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { open } from "@tauri-apps/plugin-dialog";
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
  FolderInput,
  FolderOpen,
  GitCompareArrows,
  Hammer,
  Layers,
  LoaderCircle,
  PackageOpen,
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
import { useActivity } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { formatBytes, pluralize } from "../lib/format";
import { matches, SortableColumn, sortBy, useListState, TableFrame } from "../lib/list";
import { useUi } from "../lib/ui";
import { CodeView } from "../components/FilePreview";
import { useFileDrop } from "../lib/drop";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";
import { compareHref } from "../lib/compare";
import { previousBuild } from "../lib/efficiency";
import { PageHeading } from "../components/PageHeading";
import { useAssist } from "../components/ai/Assist";
import { buildFailureRequest } from "../lib/ai";
import { DockerfileCode, FindingsList, useDockerfileCheck } from "../components/DockerfileChecks";
import { findingCounts, forgetDockerfile, recentDockerfiles, workbenchHref, type RecentDockerfile } from "../lib/craft";
import { chooseFolderToContainerize, containerizeHref } from "../lib/containerize";
import { bakeHref, bakeRuns, buildDuration, buildkitApi, folderOf, isBakeFile, rebakeRequest, sourceKey, useStartBake } from "../lib/buildkit";
import { BakeFiles } from "../components/BakeFiles";
import { BuildkitHistory } from "../components/BuildkitHistory";

/** The efficiency card loads with the first finished build you open. */
const BuildEfficiencyCard = lazy(() => import("../components/Efficiency").then((m) => ({ default: m.BuildEfficiencyCard })));

const BUILD_COLUMNS: (ColumnSpec & { id: string; label: string; className: string })[] = [
  { id: "name", label: "Image", className: "", min: 160, max: 380, grow: 1 },
  { id: "status", label: "Status", className: "col-status", min: 96, max: 200, keep: true },
  { id: "steps", label: "Steps", className: "col-steps", min: 120, max: 260, hide: 2 },
  { id: "duration", label: "Duration", className: "col-duration", min: 72, hide: 1, keep: true },
  { id: "started", label: "Started", className: "col-created", min: 96, hide: 3, keep: true },
  { id: "actions", label: "Actions", className: "col-actions", fixed: true },
];

const LAMPS: Record<BuildStatus, LampSpec> = {
  running: { tone: "info", label: "Building", icon: LoaderCircle, spin: true },
  succeeded: { tone: "ok", label: "Succeeded", icon: CircleCheck },
  failed: { tone: "danger", label: "Failed", icon: CircleX },
  cancelled: { tone: "idle", label: "Cancelled", icon: CircleSlash },
  interrupted: { tone: "warn", label: "Interrupted", icon: TriangleExclamationPoint },
};

const folderName = (path: string) => path.split(/[\\/]/).filter(Boolean).pop() ?? path;

/** A cache option in a few words: its folder or reference, or that it's in the image. */
const cacheWords = (c: CacheOption) => `${c.kind === "inline" ? "Inside the image" : c.location}${c.allStages ? " (every stage)" : ""}`;

/** What people call a build: its first tag, its Bake target's name, or the folder it was built from. */
export function buildName(spec: BuildSpec, bake?: Pick<BakeOrigin, "target"> | null) {
  return spec.tags[0] || bake?.target || folderName(spec.context) || "Untitled build";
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

function relative(ms: number, now: number) {
  const s = Math.round((now - ms) / 1000);
  if (s < 45) return "just now";
  if (s < 3600) return `${Math.round(s / 60)} min ago`;
  if (s < 86_400) return pluralize(Math.round(s / 3600), "hour") + " ago";
  return pluralize(Math.round(s / 86_400), "day") + " ago";
}

const absolute = (ms: number) => new Date(ms).toLocaleString();

/** Ticks while something is running, so live durations count up. */
function useNow(live: boolean) {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    if (!live) return;
    const t = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(t);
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
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const { build, cancel, notify } = useActivity();
  const { openBuild, confirm } = useUi();
  const startBake = useStartBake();
  const refresh = () => void queryClient.invalidateQueries({ queryKey: ["builds"] });
  return {
    again: (r: BuildRecord) => {
      if (!r.bake) return navigate(`/builds/${build(r.engine, r.spec)}`);
      startBake(r.engine, rebakeRequest(r), r.bake.target);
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
        title: `Delete this build of ${buildName(r.spec, r.bake)}?`,
        body: "Its record and log are removed from Quayside's history. The image it built isn't touched.",
        confirmLabel: "Delete Build",
      });
      if (!ok) return;
      await api.buildDelete(r.id).then(
        () => (refresh(), after?.()),
        (e: { message: string }) => notify({ tone: "danger", title: "Couldn't delete the build", description: e.message }, "failure"),
      );
    },
  };
}

function CacheMeter({ total, cached }: { total: number; cached: number }) {
  if (total === 0) return <span className="subtle">—</span>;
  return (
    <span className="cache-meter" title={`${cached} of ${pluralize(total, "step")} came from the cache`}>
      <span className="cache-bar" aria-hidden="true">
        <span style={{ width: `${(cached / total) * 100}%` }} />
      </span>
      <span className="num">
        {pluralize(total, "step")}
        {cached > 0 && <span className="subtle"> · {cached} cached</span>}
      </span>
    </span>
  );
}

export function BuildsPage() {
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

  // Drop (or choose) a Dockerfile or a project folder to open it in the Dockerfile workbench. A
  // folder without one can be containerized instead, or baked when it has a Bake file.
  const openDockerfile = (path: string) => {
    if (isBakeFile(path)) return navigate(bakeHref({ folder: folderOf(path), files: [path] }));
    return api.buildResolveDrop(path).then(
      (t) => navigate(workbenchHref(t.file, t.context)),
      async (e: { message: string }) => {
        const noDockerfile = e.message.startsWith("There's no Dockerfile in");
        const bakeFolder = noDockerfile ? await buildkitApi.bakeFiles(path).catch(() => null) : null;
        if (bakeFolder?.files.length) return navigate(bakeHref({ folder: bakeFolder.folder, files: [] }));
        notify(
          {
            tone: "danger",
            title: "That isn't a Dockerfile",
            description: e.message,
            action: noDockerfile ? { label: "Containerize This Folder", href: containerizeHref(path) } : undefined,
          },
          "failure",
        );
      },
    );
  };
  const dragging = useFileDrop((path) => void openDockerfile(path));
  const choose = async (directory: boolean) => {
    const picked = await open({ directory, multiple: false, title: directory ? "Choose a folder with a Dockerfile" : "Choose a Dockerfile" });
    if (typeof picked === "string") void openDockerfile(picked);
  };
  const containerize = () => void chooseFolderToContainerize().then((picked) => picked && navigate(containerizeHref(picked)));

  const visible = useMemo(
    () =>
      sortBy(
        all.filter((b) => matches(list.query, buildName(b.spec, b.bake), b.spec.context, LAMPS[b.status].label)),
        list.sort,
        {
          status: (b) => b.status,
          name: (b) => buildName(b.spec, b.bake),
          steps: (b) => stepSummary(b.progress).total,
          duration: (b) => elapsed(b, now),
          started: (b) => b.startedMs,
        },
      ),
    [all, list.query, list.sort, now],
  );

  const clearHistory = async () => {
    const ok = await confirm({
      title: "Clear build history?",
      body: "Every finished build and its log is removed from Quayside. Running builds and the images you built are kept.",
      confirmLabel: "Clear History",
    });
    if (!ok) return;
    try {
      const removed = await api.buildsClear(engine);
      notify({ tone: "ok", title: `Cleared ${pluralize(removed, "build")}` }, "info");
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't clear the build history", description: (e as { message: string }).message }, "failure");
    } finally {
      void queryClient.invalidateQueries({ queryKey: ["builds"] });
    }
  };

  const layout = useColumnLayout("builds", BUILD_COLUMNS, visible);
  const columns = layout.columns;
  return (
    <div className="page builds-page">
      {dragging && (
        <div className="drop-zone" aria-hidden="true">
          <span className="drop-zone-card">
            <Hammer size={28} />
            <strong>Drop to check and build</strong>
            <span>A Dockerfile, a Bake file, or a folder with one in it.</span>
          </span>
        </div>
      )}
      <header className="page-header">
        <div className="page-title">
          <PageHeading>Builds</PageHeading>
          {data && <span className="page-meta">{pluralize(all.length, "build")}</span>}
        </div>
        <div className="header-actions">
          <Button variant="quiet" icon={Eraser} isDisabled={!all.some((b) => b.status !== "running")} onPress={() => void clearHistory()}>
            Clear History
          </Button>
          <Button icon={PackageOpen} onPress={containerize}>
            Containerize a Folder…
          </Button>
          <Button variant="primary" icon={Hammer} onPress={() => startBuild()}>
            Build…
          </Button>
        </div>
      </header>

      <RecentDockerfiles onOpen={(r) => navigate(workbenchHref(r.path, r.context))} onChoose={(dir) => void choose(dir)} />
      <BakeFiles />

      {all.length > 0 && (
        <div className="toolbar" role="search">
          <SearchFilter label="Filter builds" value={list.query} onChange={list.setQuery} placeholder="Filter by image, folder or status…" />
        </div>
      )}

      <div ref={layout.ref} style={{ minWidth: 0 }}>
        <ListStates
          noun="builds"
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
              title="No builds yet"
              actions={
                <>
                  <Button icon={PackageOpen} onPress={containerize}>
                    Containerize a Folder…
                  </Button>
                  <Button variant="primary" icon={Hammer} onPress={() => startBuild()}>
                    Build…
                  </Button>
                </>
              }
            >
              Build an image from a folder with a Dockerfile. Every build you run shows up here with its steps, timings and full log, ready to run again. No Dockerfile yet? Containerize the
              folder and Quayside drafts one.
            </EmptyState>
          }
        >
          <TableFrame {...layout.containerProps}>
            <Table aria-label="Builds" className="table builds-table" sortDescriptor={list.sort} onSortChange={list.setSort} onRowAction={(key) => navigate(`/builds/${key}`)}>
              <TableHeader columns={columns} dependencies={[layout.columnProps]}>
                {(col) => (
                  <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className} allowsSorting={col.id !== "actions"} isRowHeader={col.id === "name"}>
                    {col.id === "actions" ? <span className="visually-hidden">{col.label}</span> : col.label}
                  </SortableColumn>
                )}
              </TableHeader>
              <TableBody items={visible} dependencies={[columns, now]}>
                {(b) => {
                  const name = buildName(b.spec, b.bake);
                  const steps = stepSummary(b.progress);
                  const running = b.status === "running";
                  return (
                    // React Aria keeps a row's cells until its build or the clock changes, and running builds count up.
                    <Row id={b.id} columns={columns} className="react-aria-Row row-enter" dependencies={[now]}>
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
                                      <span className="tag" title={`The ${b.bake.target} target of a Bake run`}>
                                        Bake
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
                              <Cell textValue={LAMPS[b.status].label}>
                                <Lamp spec={LAMPS[b.status]} />
                              </Cell>
                            );
                          case "steps":
                            return (
                              <Cell textValue={`${steps.total} steps`}>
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
                                  {relative(b.startedMs, now)}
                                </span>
                              </Cell>
                            );
                          default:
                            return (
                              <Cell>
                                <span className="cell-actions">
                                  <ActionMenu
                                    label={`Actions for ${name}`}
                                    actions={[
                                      running
                                        ? { id: "cancel", label: b.bake ? "Cancel Bake" : "Cancel Build", icon: Square }
                                        : { id: "again", label: b.bake ? "Bake Again" : "Build Again", icon: RotateCcw },
                                      { id: "edit", label: b.bake ? "Open in Bake" : "Edit and Build Again…", icon: SlidersHorizontal },
                                      { id: "log", label: "View Log", icon: ScrollText },
                                      { id: "copy", label: "Copy Folder Path", icon: Copy },
                                      { id: "delete", label: "Delete…", icon: Trash, danger: true, separatorBefore: true, disabled: running },
                                    ]}
                                    onAction={(id) => {
                                      if (id === "again") actions.again(b);
                                      else if (id === "cancel") actions.cancel(b);
                                      else if (id === "edit") actions.edit(b);
                                      else if (id === "log") navigate(`/builds/${b.id}?tab=log`);
                                      else if (id === "copy") void navigator.clipboard.writeText(b.spec.context).then(() => notify({ tone: "ok", title: "Copied folder path" }, "info"));
                                      else void actions.remove(b);
                                    }}
                                    trigger={
                                      <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={`More actions for ${name}`}>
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
            <strong>Drop a Dockerfile or project folder anywhere on this page</strong>
            <span>Quayside checks the Dockerfile and shows what to fix, then you build from there.</span>
          </span>
          <span className="drop-hint-actions">
            <Button size="sm" variant="quiet" onPress={() => void choose(false)}>
              Choose Dockerfile…
            </Button>
            <Button size="sm" onPress={() => void choose(true)}>
              Choose Folder…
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
function RecentDockerfiles({ onOpen, onChoose }: { onOpen: (r: RecentDockerfile) => void; onChoose: (directory: boolean) => void }) {
  const [list, setList] = useState(recentDockerfiles);
  return (
    <section className="df-recent" aria-labelledby="df-recent-title">
      <div className="df-recent-head">
        <h2 id="df-recent-title" className="df-recent-title">
          Dockerfiles
        </h2>
        <span className="subtle">Check a Dockerfile for problems, learn what each instruction does, and fix it before you build.</span>
        <span className="toolbar-spacer" />
        <Button size="sm" icon={FileCode} onPress={() => onChoose(false)}>
          Open Dockerfile…
        </Button>
        <Button size="sm" icon={FolderOpen} onPress={() => onChoose(true)}>
          Open Folder…
        </Button>
      </div>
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
                  {r.problems > 0 && <Lamp spec={{ tone: "danger", label: pluralize(r.problems, "problem"), icon: CircleX }} />}
                  {r.warnings > 0 && <Lamp spec={{ tone: "warn", label: pluralize(r.warnings, "warning"), icon: TriangleExclamationPoint }} />}
                  {r.problems + r.warnings === 0 && <Lamp spec={{ tone: "ok", label: "No warnings", icon: CircleCheck }} />}
                </span>
              </Link>
              <IconButton
                size="sm"
                icon={Eraser}
                label={`Remove ${folderName(r.path)} from this list`}
                tooltip="Remove from list"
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
  const navigate = useNavigate();
  const file = useQuery({ queryKey: ["builds", "dockerfile", record.id], queryFn: () => api.buildDockerfile(record.id), staleTime: 5_000, retry: false });
  // An inline Dockerfile lives in the Bake file, which the checks can't read as one.
  const check = useDockerfileCheck(file.data && !file.data.inline ? file.data.path : null, record.spec.context);
  const [selected, setSelected] = useState<string | null>(null);
  const failed = record.progress.steps.find((s) => s.status === "failed")?.instruction;
  if (file.isPending) return <SkeletonRows rows={6} label="Loading the Dockerfile" />;
  if (file.error) return <Banner tone="warn" icon={TriangleExclamationPoint} title="Couldn't show the Dockerfile">{file.error.message}</Banner>;
  const mark = failingLine(file.data.text, failed);
  const counts = check.data ? findingCounts(check.data.findings) : null;
  if (file.data.inline) {
    return (
      <div className="build-dockerfile">
        <div className="build-log-bar">
          <span className="subtle truncate" title={file.data.path}>
            Written inline in <span className="mono">{folderName(file.data.path)}</span>
          </span>
          {mark && <span className="tag tag-danger">Failed on line {mark}</span>}
          <span className="toolbar-spacer" />
          <CopyButton value={file.data.text} label="Copy the Dockerfile" />
        </div>
        <div className="build-dockerfile-body">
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
        {mark && <span className="tag tag-danger">Failed on line {mark}</span>}
        {counts && counts.problems + counts.warnings > 0 && (
          <span className="subtle">{[counts.problems && pluralize(counts.problems, "problem"), counts.warnings && pluralize(counts.warnings, "warning")].filter(Boolean).join(", ")}</span>
        )}
        <span className="toolbar-spacer" />
        <CopyButton value={file.data.path} label="Copy Dockerfile path" />
        <Button size="sm" icon={ClipboardCheck} onPress={() => navigate(workbenchHref(file.data.path, record.spec.context))}>
          Open in Workbench
        </Button>
      </div>
      {check.data ? (
        <>
          {check.data.text !== file.data.text && (
            <Banner tone="info" icon={TriangleExclamationPoint} title="The Dockerfile changed since this build" quiet>
              The checks below are for the file as it is now.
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
        <div className="build-dockerfile-body">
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
  const lamp: LampSpec =
    step.status === "running"
      ? LAMPS.running
      : step.status === "failed"
        ? LAMPS.failed
        : step.status === "cancelled"
          ? { tone: "idle", label: "Stopped", icon: CircleSlash }
          : step.status === "cached"
            ? { tone: "info", label: "Cached", icon: Zap }
            : { tone: "ok", label: "Done", icon: CircleCheck };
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
      {step.status === "cached" && <span className="tag">Cached</span>}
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

  if (log.isPending) return <SkeletonRows rows={6} label="Loading the log" />;
  if (log.error) return <Banner tone="danger" icon={TriangleExclamationPoint} title="Couldn't read the log">{log.error.message}</Banner>;
  if (!log.text) return <EmptyState title="No output yet">{running ? "The log fills in as the build prints." : "This build didn't print anything."}</EmptyState>;
  return (
    <div className="build-log">
      <div className="build-log-bar">
        <SearchFilter label="Filter the log" value={query} onChange={setQuery} placeholder="Filter lines…" />
        <span className="subtle num">
          {query ? `${pluralize(shown.length, "line")} match` : pluralize(log.dropped + lines.length, "line")}
          {log.dropped + offset > 0 && !query && ` · showing the last ${Math.min(lines.length, LOG_LINES).toLocaleString()}`}
        </span>
        <span className="toolbar-spacer" />
        <Button size="sm" icon={Copy} onPress={() => void navigator.clipboard.writeText(log.text).then(() => notify({ tone: "ok", title: "Copied the build log" }, "info"))}>
          Copy Log
        </Button>
      </div>
      <div
        className="build-log-body mono"
        ref={ref}
        tabIndex={0}
        aria-label="Build log"
        onScroll={(e) => {
          const el = e.currentTarget;
          pinned.current = el.scrollHeight - el.scrollTop - el.clientHeight < 24;
        }}
      >
        {shown.length === 0 && query && (
          <div className="logs-no-results">
            <NoResults what="lines" query={query} onClear={() => setQuery("")} clearLabel="Clear Filter" />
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
  const explain = useAssist(buildFailureRequest(record));
  return (
    <>
      <Banner tone="danger" icon={CircleX} title="The build failed" actions={explain.button}>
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
  const [params, setParams] = useSearchParams();
  const navigate = useNavigate();
  const actions = useBuildActions();
  const focus = useDetailFocus();
  const { jobs } = useActivity();
  // A build you just started may not be on disk for a moment; keep looking while it runs.
  const starting = jobs.some((j) => j.id === id && j.status === "running");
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
    label: "Optimize Dockerfile",
    subject: r ? buildName(r.spec, r.bake) : "",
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
        <SkeletonRows rows={3} label="Loading build" />
      </div>
    );
  }
  if (!r) {
    return (
      <div className="page">
        <EmptyState
          art={<ContainerArt />}
          title="This build is no longer in the history"
          actions={
            <Button variant="primary" onPress={() => navigate("/builds")}>
              Back to Builds
            </Button>
          }
        >
          It may have been deleted, or cleared with the rest of the history.
        </EmptyState>
      </div>
    );
  }

  const name = buildName(r.spec, r.bake);
  const steps = stepSummary(r.progress);
  const imageHref = r.status === "succeeded" && r.spec.tags[0] ? `/images/${encodeURIComponent(r.spec.tags[0])}` : null;
  const runningStep = r.progress.steps.find((s) => s.status === "running");

  return (
    <div className="page page-detail" data-focus={focus.expanded || undefined}>
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/builds">Builds</Link>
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
              <Lamp spec={LAMPS[r.status]} />
              {running && runningStep && <MetaItem>Step {runningStep.index} of {runningStep.total}</MetaItem>}
              <MetaItem>{running ? `${buildDuration(elapsed(r, now))} so far` : `Took ${buildDuration(elapsed(r, now))}`}</MetaItem>
              <MetaItem title={absolute(r.startedMs)}>Started {relative(r.startedMs, now)}</MetaItem>
              {optimize.button}
            </>
          }
          actions={
            <>
              <IconButton icon={Trash} label={`Delete this build of ${name}`} tooltip={running ? "Cancel the build to delete it" : "Delete build"} isDisabled={running} onPress={() => void actions.remove(r, () => navigate("/builds"))} />
              {compareWith && (
                <Button icon={GitCompareArrows} onPress={() => navigate(compareHref({ kind: "local", ref: compareWith }, { kind: "local", ref: r.imageId! }))}>
                  Compare with Previous Build
                </Button>
              )}
              {imageHref && r.engine === engine && (
                <Button icon={ClipboardCheck} onPress={() => navigate(`${imageHref}?tab=readiness`)}>
                  Check Readiness
                </Button>
              )}
              <Button icon={r.bake ? Layers : SlidersHorizontal} onPress={() => actions.edit(r)}>
                {r.bake ? "Open in Bake" : "Edit and Build Again…"}
              </Button>
              {running ? (
                <Button icon={Square} onPress={() => actions.cancel(r)}>
                  {r.bake ? "Cancel Bake" : "Cancel Build"}
                </Button>
              ) : (
                <Button variant="primary" icon={RotateCcw} onPress={() => actions.again(r)}>
                  {r.bake ? `Bake ${r.bake.target} Again` : "Build Again"}
                </Button>
              )}
            </>
          }
        />
        {optimize.panel}
        <Facts label={`About this build of ${name}`}>
          <Fact icon={FolderOpen} label="Folder" wide action={<CopyButton value={r.spec.context} label="Copy folder path" />}>
            <span className="mono truncate fact-line" title={r.spec.context} translate="no">
              {r.spec.context}
            </span>
          </Fact>
          <Fact icon={FileCode} label="Dockerfile">
            {r.spec.dockerfile ? (
              <span className="mono truncate fact-line" title={r.spec.dockerfile} translate="no">
                {folderName(r.spec.dockerfile)}
              </span>
            ) : (
              <span className="subtle">The one in the folder</span>
            )}
          </Fact>
          <Fact icon={Tag} label="Image">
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
              <span className="subtle">Untagged</span>
            )}
          </Fact>
          <Fact icon={Zap} label="Cache">
            {r.spec.noCache ? "Turned off" : steps.total ? `${steps.cached} of ${pluralize(steps.total, "step")} cached` : "—"}
          </Fact>
          {r.spec.target && (
            <Fact icon={Layers} label="Target stage">
              <span className="mono">{r.spec.target}</span>
            </Fact>
          )}
          {r.spec.buildArgs.length > 0 && (
            <Fact icon={SlidersHorizontal} label="Build arguments">
              <span className="mono truncate fact-line" title={r.spec.buildArgs.map((a) => `${a.key}=${a.value}`).join("\n")} translate="no">
                {r.spec.buildArgs.map((a) => a.key).join(", ")}
              </span>
            </Fact>
          )}
          {r.bake && (
            <Fact icon={Layers} label="Bake target">
              <span className="fact-line truncate">
                <Link className="cell-link mono" href={bakeHref({ folder: r.bake.folder, files: r.bake.files }, [r.bake.target])} translate="no">
                  {r.bake.target}
                </Link>
                <span className="subtle"> in {r.bake.files.length ? r.bake.files.map(folderName).join(", ") : folderName(r.bake.folder)}</span>
              </span>
            </Fact>
          )}
          {(r.spec.builder || r.bake?.builder) && (
            <Fact icon={Hammer} label="Builder">
              <span className="mono truncate fact-line" translate="no">
                {r.spec.builder ?? r.bake?.builder}
              </span>
            </Fact>
          )}
          {(r.spec.cacheFrom?.length ?? 0) > 0 && (
            <Fact icon={Zap} label="Cache read from">
              <span className="mono truncate fact-line" title={r.spec.cacheFrom!.map(cacheWords).join("\n")} translate="no">
                {r.spec.cacheFrom!.map(cacheWords).join(", ")}
              </span>
            </Fact>
          )}
          {r.spec.cacheTo && (
            <Fact icon={Zap} label="Cache saved to">
              <span className="mono truncate fact-line" title={cacheWords(r.spec.cacheTo)} translate="no">
                {cacheWords(r.spec.cacheTo)}
              </span>
            </Fact>
          )}
          <Fact icon={Timer} label="Duration">
            <span className="num">{buildDuration(elapsed(r, now))}</span>
          </Fact>
        </Facts>
      </Collapsible>

      {r.status === "failed" && r.error && <BuildFailedBanner record={r} />}
      {r.status === "interrupted" && (
        <Banner tone="warn" icon={TriangleExclamationPoint} title="This build was cut short">
          Quayside closed while it was running, so it never finished. Build it again to get the image.
        </Banner>
      )}
      {r.status === "succeeded" && (
        <Suspense fallback={null}>
          <BuildEfficiencyCard record={r} />
        </Suspense>
      )}

      <Tabs className="tabs" selectedKey={tab} onSelectionChange={(k: Key) => setParams((p) => (p.set("tab", String(k)), p), { replace: true })}>
        <div className="tabs-bar">
          <TabList className="tab-list" aria-label="Build views">
            <Tab id="steps" className="tab">
              Steps{steps.total ? ` (${steps.total})` : ""}
            </Tab>
            <Tab id="dockerfile" className="tab">
              Dockerfile
            </Tab>
            <Tab id="log" className="tab">
              Log{r.logBytes ? ` · ${formatBytes(r.logBytes)}` : ""}
            </Tab>
          </TabList>
          <FocusToggle expanded={focus.expanded} onToggle={focus.toggle} />
        </div>
        <TabPanel id="steps" className="tab-panel">
          {r.progress.steps.length === 0 ? (
            <EmptyState title={running ? "Waiting for the first step" : "No steps were reported"}>
              {running ? "Steps appear here as the engine reaches them." : "The engine stopped before reaching a step. The log has what it printed."}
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
                    <Lamp spec={LAMPS.running} hideLabel />
                    <span className="step-index" />
                    <span className="step-instruction">Saving the image…</span>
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
