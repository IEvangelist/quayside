import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { openUrl, revealItemInDir } from "@tauri-apps/plugin-opener";
import {
  Boxes,
  Check,
  Circle,
  CircleCheck,
  CircleDot,
  Code,
  Cpu,
  Eye,
  FileCode,
  FilePlus,
  FileText,
  FolderOpen,
  FolderSearch,
  Info,
  ListChecks,
  Network,
  PackageOpen,
  Play,
  RefreshCw,
  RotateCcw,
  Sparkles,
  SquareTerminal,
  TriangleExclamationPoint,
  Undo2,
  type LucideIcon,
} from "lucide-react";
import { lazy, Suspense, useMemo, useState, type ReactNode } from "react";
import { Breadcrumb, Breadcrumbs, Checkbox, Input, Label, Link, Radio, RadioGroup, Tab, TabList, TabPanel, Tabs, Text, TextField, type Key } from "react-aria-components";
import { useNavigate, useSearchParams } from "react-router";
import { ContainerArt } from "../components/art";
import { DiffView } from "../components/ai/DiffView";
import { CopyButton, DetailHeader, Fact, Facts, MetaItem } from "../components/DetailLayout";
import { DockerfileCode, FindingsList, StagesStrip } from "../components/DockerfileChecks";
import { CodeView } from "../components/FilePreview";
import { Lamp, type LampSpec } from "../components/status";
import { Banner, Button, EmptyState, IconButton, Segmented, SkeletonRows } from "../components/ui";
import { useAiOn, type AssistInput } from "../lib/ai";
import { api, engineNames, type EngineErrorPayload, type ProposedWatchRule } from "../lib/api";
import { useActivity } from "../lib/activity";
import { appSubject } from "../lib/apps";
import {
  chooseFolderToContainerize,
  containerizeApi,
  containerizeHref,
  joinNames,
  STATE_WORDS,
  writePlan,
  type Choices as ChoiceSet,
  type Proposal,
  type ProposedFile,
  type Refinement,
  type Review,
  STACK_NAMES,
} from "../lib/containerize";
import { findingCounts, vscodeFileLink, workbenchHref } from "../lib/craft";
import { useActiveKind } from "../lib/engine";
import { T, useT, type Translate } from "../lib/i18n";
import { setWatching } from "../lib/watching";

/** The assistant's panel loads only when Refine with AI is pressed. */
const AssistPanel = lazy(() => import("../components/ai/AssistPanel").then((m) => ({ default: m.AssistPanel })));

const folderName = (path: string) => path.split(/[\\/]/).filter(Boolean).pop() ?? path;

/** A file's name without its extension: Shop.Api for src/Shop.Api/Shop.Api.csproj. */
const fileStem = (path: string) => folderName(path).replace(/\.[^.]+$/, "");

/** A subfolder's full path, written the way the folder's own path is. */
function subfolder(folder: string, relative: string) {
  const sep = folder.includes("\\") ? "\\" : "/";
  return `${folder.replace(/[\\/]+$/, "")}${sep}${relative.split("/").join(sep)}`;
}

/** A drafted file as the page shows it: Quayside's draft, or Refine with AI's when it's used. */
interface Draft extends ProposedFile {
  refined: boolean;
}

/** What changed on this page since the proposal: changes from Refine with AI, and files written. */
interface Edits {
  of: Proposal;
  refined: Record<string, Pick<ProposedFile, "text" | "state" | "current" | "diff">>;
  review: Review | null;
  written: string[] | null;
}

/**
 * Containerize a Folder: Quayside reads a project, says what it found and how it knows, and drafts
 * a Dockerfile, .dockerignore and compose.yaml that pass its own checks. The steps run down one
 * page: what was found, your choices, the files, writing them, then building and running the app
 * with Watch on. Nothing is written until Write Files, and a file already in the folder is
 * replaced only after its changes are shown and ticked.
 */
export function ContainerizePage() {
  const t = useT();
  const [params] = useSearchParams();
  const folder = params.get("path");
  const navigate = useNavigate();
  const choose = () => void chooseFolderToContainerize().then((picked) => picked && navigate(containerizeHref(picked)));
  if (!folder) {
    return (
      <div className="page">
        <EmptyState
          art={<ContainerArt />}
          title={t("containerize.containerizeFolder", "Containerize a folder")}
          actions={
            <>
              <Button onPress={() => navigate("/builds")}>{t("containerize.backBuilds", "Back to Builds")}</Button>
              <Button variant="primary" icon={FolderSearch} onPress={choose}>
                {t("containerize.chooseFolder", "Choose Folder…")}
              </Button>
            </>
          }
        >
          {t("containerize.chooseProjectFolderQuayside", "Choose a project folder. Quayside reads it, says what it found and how it knows, and drafts a Dockerfile, a .dockerignore and a compose.yaml for you to review. Nothing is written until you say so.")}
        </EmptyState>
      </div>
    );
  }
  return <Containerize key={folder} folder={folder} onChoose={choose} />;
}

function Containerize({ folder, onChoose }: { folder: string; onChoose: () => void }) {
  const t = useT();
  const [params, setParams] = useSearchParams();
  const base = params.get("base");
  const portParam = params.get("port");
  const port = portParam && /^\d+$/.test(portParam) ? Number(portParam) : null;
  const project = params.get("project");
  const { notify } = useActivity();
  const proposal = useQuery({
    queryKey: ["containerize", folder, base, port, project],
    queryFn: () => containerizeApi.propose(folder, { base, port, project }),
    placeholderData: keepPreviousData,
    retry: false,
    staleTime: Infinity,
    refetchOnWindowFocus: false,
  });
  const choose = (next: ChoiceSet) =>
    setParams(
      (p) => {
        for (const [key, value] of Object.entries(next)) {
          if (value == null) p.delete(key);
          else p.set(key, String(value));
        }
        return p;
      },
      { replace: true },
    );

  const data = proposal.data;
  const name = folderName(folder);
  return (
    <div className="page page-detail cz-page">
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/builds">{t("containerize.containerize.builds", "Builds")}</Link>
          </Breadcrumb>
          <Breadcrumb>
            <Link aria-current="page">{t("containerize.containerize.containerizeFolder", "Containerize a Folder")}</Link>
          </Breadcrumb>
        </Breadcrumbs>
      </div>
      <DetailHeader
        subject={name}
        title={
          <span className="df-title">
            <PackageOpen size={20} aria-hidden="true" />
            <span>
              <T
                id="containerize.title"
                message="Containerize {{folder}}"
                values={{
                  folder: (
                    <span className="mono" translate="no">
                      {name}
                    </span>
                  ),
                }}
              />
            </span>
          </span>
        }
        status={
          <>
            <MetaItem title={folder}>
              <span className="mono truncate df-path" translate="no">
                {folder}
              </span>
            </MetaItem>
            {data && (
              <MetaItem>
                {t("containerize.containerize.read", { one: "Read {{count}} file in {{ms}} ms", other: "Read {{count}} files in {{ms}} ms" }, { count: data.scanned, ms: data.tookMs })}
              </MetaItem>
            )}
          </>
        }
        actions={
          <>
            <CopyButton value={folder} label={t("containerize.containerize.copyFolderPath", "Copy folder path")} />
            <IconButton
              icon={FolderOpen}
              label={t("containerize.containerize.showFolder", "Show in folder")}
              tooltip={t("containerize.containerize.showFolder", "Show in folder")}
              onPress={() => void revealItemInDir(folder).catch((e: unknown) => notify({ tone: "danger", title: t("containerize.containerize.couldntShowFolder", "Couldn't show the folder"), description: String(e) }, "failure"))}
            />
            <IconButton icon={RefreshCw} label={t("containerize.containerize.readFolderAgain", "Read the folder again")} tooltip={t("containerize.containerize.readAgain", "Read again")} isDisabled={proposal.isFetching} onPress={() => void proposal.refetch()} />
            <Button icon={FolderSearch} onPress={onChoose}>
              {t("containerize.containerize.chooseAnotherFolder", "Choose Another Folder…")}
            </Button>
          </>
        }
      />

      {proposal.isPending ? (
        <SkeletonRows rows={8} label={t("containerize.containerize.readingFolder", "Reading the folder")} />
      ) : proposal.error ? (
        <Banner
          tone="danger"
          icon={TriangleExclamationPoint}
          title={t("containerize.containerize.couldntReadFolder", "Couldn't read this folder")}
          actions={
            <>
              <Button size="sm" onPress={() => void proposal.refetch()}>
                {t("containerize.containerize.tryAgain", "Try Again")}
              </Button>
              <Button size="sm" onPress={onChoose}>
                {t("containerize.containerize.chooseAnotherFolder", "Choose Another Folder…")}
              </Button>
            </>
          }
        >
          {proposal.error.message}
        </Banner>
      ) : data && !data.report ? (
        <NoProject proposal={data} onChoose={onChoose} />
      ) : data ? (
        <Steps proposal={data} updating={proposal.isPlaceholderData} onChoose={choose} />
      ) : null}
    </div>
  );
}

/** A folder Quayside found no project in: the projects in its subfolders, or what it looks for. */
function NoProject({ proposal, onChoose }: { proposal: Proposal; onChoose: () => void }) {
  const t = useT();
  const navigate = useNavigate();
  if (proposal.subprojects.length > 0) {
    return (
      <section className="cz-subprojects" aria-labelledby="cz-sub-title">
        <h2 id="cz-sub-title" className="cz-sub-title">
          {t("containerize.noProject.holds", { one: "{{folder}} holds {{count}} project", other: "{{folder}} holds {{count}} projects" }, { folder: proposal.name, count: proposal.subprojects.length })}
        </h2>
        <p className="subtle">{t("containerize.noProject.eachOneGetsOwn", "Each one gets its own Dockerfile. Choose one to containerize; come back for the others.")}</p>
        <ul className="cz-sub-list">
          {proposal.subprojects.map((s) => (
            <li key={s.folder} className="cz-sub">
              <Boxes size={16} aria-hidden="true" className="cz-sub-icon" />
              <span className="cz-sub-text">
                <span className="mono" translate="no">
                  {s.folder}
                </span>
                <span className="subtle">{STACK_NAMES[s.stack]}</span>
              </span>
              <Button size="sm" icon={PackageOpen} onPress={() => navigate(containerizeHref(subfolder(proposal.folder, s.folder)))} aria-label={t("containerize.noProject.containerize", "Containerize {{folder}}", { folder: s.folder })}>
                {t("containerize.noProject.containerizeButton", "Containerize")}
              </Button>
            </li>
          ))}
        </ul>
      </section>
    );
  }
  return (
    <EmptyState
      art={<ContainerArt />}
      title={t("containerize.noProject.noProjectQuaysideKnows", "No project Quayside knows here")}
      actions={
        <Button variant="primary" icon={FolderSearch} onPress={onChoose}>
          {t("containerize.noProject.chooseAnotherFolder", "Choose Another Folder…")}
        </Button>
      }
    >
      {t(
        "containerize.noProject.looksFor",
        "Quayside looks for package.json, requirements.txt or pyproject.toml, go.mod, a .csproj or a file-based C# app, pom.xml or build.gradle, Cargo.toml, composer.json, or a Gemfile in the folder or in the folders just below it. Choose the folder that holds one.",
      )}
    </EmptyState>
  );
}

type StepState = "done" | "current" | "waiting";

const STEP_MARK: Record<StepState, LucideIcon> = { done: CircleCheck, current: CircleDot, waiting: Circle };

/** A step's state in words, for screen readers. */
function stepWord(t: Translate, state: StepState) {
  switch (state) {
    case "done":
      return t("containerize.step.done", "Done");
    case "current":
      return t("containerize.step.current", "Next");
    case "waiting":
      return t("containerize.step.waiting", "Not yet");
  }
}

/** One step on the page's spine: its state as a mark and a word, a title, a one-line result, and what it holds. */
function Step({ id, state, title, result, actions, children }: { id: string; state: StepState; title: string; result?: ReactNode; actions?: ReactNode; children: ReactNode }) {
  const t = useT();
  const Mark = STEP_MARK[state];
  return (
    <li className="cz-step" data-state={state}>
      <span className="cz-step-mark" aria-hidden="true">
        <Mark size={18} strokeWidth={2.25} />
      </span>
      <div className="cz-step-body">
        <div className="cz-step-head">
          <h2 id={`${id}-title`} className="cz-step-title">
            <span className="visually-hidden">{stepWord(t, state)}: </span>
            {title}
          </h2>
          {result && <span className="cz-step-result">{result}</span>}
          {actions && <span className="cz-step-actions">{actions}</span>}
        </div>
        {children}
      </div>
    </li>
  );
}

function Steps({ proposal, updating, onChoose }: { proposal: Proposal; updating: boolean; onChoose: (next: ChoiceSet) => void }) {
  const t = useT();
  const engine = useActiveKind();
  const aiOn = useAiOn();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const { notify, runTask } = useActivity();
  const [edits, setEdits] = useState<Edits | null>(null);
  const mine = edits?.of === proposal ? edits : null;
  const [replace, setReplace] = useState<Set<string>>(() => new Set());
  const [refining, setRefining] = useState<{ input: AssistInput; key: number } | null>(null);
  const report = proposal.report!;

  const files: Draft[] = useMemo(
    () =>
      proposal.files.map((f) => {
        const refined = mine?.refined[f.name];
        const draft: Draft = refined ? { ...f, ...refined, refined: true } : { ...f, refined: false };
        return mine?.written?.includes(f.name) ? { ...draft, state: "same", diff: [] } : draft;
      }),
    [proposal, mine],
  );
  const review = mine?.review ?? proposal.review;
  const dockerfile = files.find((f) => f.name === "Dockerfile" || f.name === "Containerfile") ?? files[0];
  const compose = files.find((f) => /compose\.ya?ml$/.test(f.name));
  const plan = writePlan(files);
  const chosen = plan.replace.filter((n) => replace.has(n));
  const toWrite = [...plan.create, ...chosen];
  const onDisk = (f: Draft | undefined) => !!f && f.state !== "new";
  const canRun = onDisk(dockerfile) && onDisk(compose);
  const counts = review ? findingCounts(review.findings) : null;

  const write = useMutation({
    mutationFn: (names: string[]) =>
      containerizeApi.write(
        proposal.folder,
        files.filter((f) => names.includes(f.name)).map((f) => ({ name: f.name, text: f.text, current: f.current })),
      ),
    onSuccess: (written, names) => {
      setEdits({ of: proposal, refined: mine?.refined ?? {}, review: mine?.review ?? null, written: [...(mine?.written ?? []), ...names] });
      setReplace(new Set());
      void queryClient.invalidateQueries({ queryKey: ["craft"] });
      notify({ tone: "ok", title: t("containerize.steps.wrote", "Wrote {{files}}", { files: joinNames(names) }), description: written.folder }, "success");
    },
    onError: (e: EngineErrorPayload) => notify({ tone: "danger", title: t("containerize.steps.couldntWriteFiles", "Couldn't write the files"), description: e.message }, "failure"),
  });

  const applyRefinement = (r: Refinement) => {
    const refined = { ...(mine?.refined ?? {}) };
    for (const f of r.files) refined[f.name] = { text: f.text, state: f.state, current: f.current, diff: f.replaces };
    setEdits({ of: proposal, refined, review: r.review ?? mine?.review ?? null, written: (mine?.written ?? []).filter((n) => !refined[n]) });
    notify({ tone: "ok", title: t("containerize.steps.usingChanges", "Using the changes to {{files}}", { files: joinNames(r.files.map((f) => f.name)) }) }, "info");
  };
  const undoRefinement = () => setEdits(mine ? { ...mine, refined: {}, review: null } : null);

  const buildAndRun = async () => {
    if (!compose) return;
    try {
      const project = await api.appOpen(engine, compose.path);
      void queryClient.invalidateQueries({ queryKey: [engine, "apps"] });
      const app = { name: project.name, file: project.file };
      const href = `/apps/${encodeURIComponent(app.name)}`;
      // As the Apps page starts an app, so the app shows it's busy there too.
      runTask(
        engine,
        t("apps.task.start", "Start {{app}}", { app: app.name }),
        (id, onOutput) => api.appJob(engine, { action: "up", name: app.name, file: app.file, removeVolumes: false }, id, onOutput),
        {
          title: t("apps.task.started", "Started {{app}}", { app: app.name }),
          action: { label: t("containerize.steps.viewApp", "View App"), href },
          invalidate: ["apps", "containers", "networks", "volumes", "images", "preflight", "mounts"],
          after: () => void setWatching(engine, app, true, { notify, queryClient }),
        },
        { of: appSubject(app.name), action: "up" },
      );
      navigate(href);
    } catch (e) {
      notify({ tone: "danger", title: t("containerize.steps.quaysideCantOpenApp", "Quayside can't open that as an app"), description: (e as EngineErrorPayload).message }, "failure");
    }
  };

  const refinedNames = files.filter((f) => f.refined).map((f) => f.name);
  // Once a refined file is written, the folder holds it; going back would need its diff against Quayside's draft.
  const canUndo = !refinedNames.some((n) => mine?.written?.includes(n));
  const stackLine = report.framework ? `${report.label} · ${report.framework}` : report.label;
  const baseLabel = proposal.bases.find((b) => b.id === proposal.base)?.label ?? proposal.base ?? "";
  const appLabel = proposal.project ? `${fileStem(proposal.project)} · ` : "";
  const filesLamp: LampSpec | null = counts
    ? counts.problems + counts.warnings === 0
      ? { tone: "ok", label: t("containerize.steps.noProblemsWarnings", "No problems or warnings"), icon: CircleCheck }
      : counts.problems
        ? { tone: "danger", label: t("containerize.steps.problems", { one: "{{count}} problem", other: "{{count}} problems" }, { count: counts.problems }), icon: TriangleExclamationPoint }
        : { tone: "warn", label: t("containerize.steps.warnings", { one: "{{count}} warning", other: "{{count}} warnings" }, { count: counts.warnings }), icon: TriangleExclamationPoint }
    : null;
  const written = (mine?.written?.length ?? 0) > 0;
  const allThere = plan.create.length === 0 && plan.replace.length === 0;

  return (
    <ol className="cz-steps" aria-busy={updating || undefined}>
      <Step id="cz-found" state="done" title={t("containerize.steps.project", "The project")} result={<Lamp spec={{ tone: "ok", label: stackLine, icon: CircleCheck }} />}>
        <Found proposal={proposal} />
      </Step>

      <Step id="cz-choices" state="done" title={t("containerize.steps.choices", "Your choices")} result={<span className="subtle">{appLabel}{proposal.port ? t("containerize.steps.basePort", "{{base}} · port {{port}}", { base: baseLabel, port: String(proposal.port) }) : baseLabel}</span>}>
        <Choices proposal={proposal} onChoose={onChoose} />
      </Step>

      <Step
        id="cz-files"
        state="done"
        title={t("containerize.steps.files", "The files")}
        result={filesLamp && <Lamp spec={filesLamp} />}
        actions={
          aiOn && (
            <Button
              size="sm"
              variant="quiet"
              icon={Sparkles}
              className="assist-trigger"
              aria-expanded={refining !== null}
              onPress={() => setRefining((r) => (r ? null : { input: { assist: "containerize", engine, folder: proposal.folder, files: files.map((f) => ({ name: f.name, text: f.text })) }, key: Date.now() }))}
            >
              {t("containerize.steps.refineAi", "Refine with AI")}
            </Button>
          )
        }
      >
        {refinedNames.length > 0 && (
          <Banner
            tone="info"
            icon={Sparkles}
            title={t("containerize.steps.usingRefined", "Using Refine with AI's changes to {{files}}", { files: joinNames(refinedNames) })}
            quiet
            actions={
              canUndo && (
                <Button size="sm" icon={Undo2} onPress={undoRefinement}>
                  {t("containerize.steps.backQuaysidesDraft", "Back to Quayside's Draft")}
                </Button>
              )
            }
          >
            {t("containerize.steps.quaysideCheckedChangedDockerfile", "Quayside checked the changed Dockerfile again; its findings are below.")}
          </Banner>
        )}
        <FileTabs files={files} review={review} watch={proposal.watch} service={proposal.service} />
        {refining && (
          <Suspense fallback={<div className="assist assist-loading" aria-hidden="true" />}>
            <AssistPanel key={refining.key} title={t("containerize.steps.refineAi", "Refine with AI")} subject={proposal.name} input={refining.input} onClose={() => setRefining(null)} onRefine={applyRefinement} />
          </Suspense>
        )}
      </Step>

      <Step
        id="cz-write"
        state={allThere ? "done" : "current"}
        title={t("containerize.steps.writeFiles", "Write the files")}
        result={
          written ? (
            <Lamp spec={{ tone: "ok", label: t("containerize.steps.written", "Written"), icon: CircleCheck }} />
          ) : allThere ? (
            <Lamp spec={{ tone: "ok", label: t("containerize.steps.alreadyFolder", "Already in the folder"), icon: CircleCheck }} />
          ) : (
            <Lamp spec={{ tone: "idle", label: t("containerize.steps.notWrittenYet", "Not written yet"), icon: Circle }} />
          )
        }
      >
        <WritePlan files={files} replace={replace} onReplace={setReplace} />
        <div className="cz-step-foot">
          {(toWrite.length > 0 || plan.replace.length > 0) && (
            <Button variant="primary" icon={FilePlus} isDisabled={toWrite.length === 0 || updating} isPending={write.isPending} onPress={() => write.mutate(toWrite)}>
              {t("containerize.steps.writeFilesButton", "Write Files")}
            </Button>
          )}
          <span className="subtle cz-foot-note" role="status">
            {toWrite.length > 0
              ? t("containerize.steps.writes", "Writes {{files}} into {{folder}}.", { files: joinNames(toWrite), folder: proposal.name })
              : plan.replace.length > 0
                ? t("containerize.steps.tickFileReplaceKeep", "Tick a file to replace it, or keep yours.")
                : written
                  ? t("containerize.steps.wroteFiles", "Wrote the files into {{folder}}.", { folder: proposal.name })
                  : t("containerize.steps.nothingToWrite", "Nothing to write: {{folder}} already has these files.", { folder: proposal.name })}
          </span>
          {written && dockerfile && (
            <>
              <Button size="sm" variant="quiet" icon={Code} onPress={() => void openUrl(vscodeFileLink(dockerfile.path)).catch(() => undefined)}>
                {t("containerize.steps.openVsCode", "Open in VS Code")}
              </Button>
              <Button size="sm" variant="quiet" icon={ListChecks} onPress={() => navigate(workbenchHref(dockerfile.path, proposal.folder))}>
                {t("containerize.steps.openWorkbench", "Open in the Workbench")}
              </Button>
            </>
          )}
        </div>
      </Step>

      <Step
        id="cz-run"
        state={canRun ? "current" : "waiting"}
        title={t("containerize.steps.buildRun", "Build and run")}
        result={canRun ? <span className="subtle">{t("containerize.steps.onEngine", "On {{engine}}", { engine: engineNames[engine] })}</span> : <Lamp spec={{ tone: "idle", label: t("containerize.steps.waitingFiles", "Waiting for the files"), icon: Circle }} />}
      >
        <p className="cz-run-text">{runText(t, { file: compose?.name ?? "compose.yaml", service: proposal.service, port: proposal.port, folder: proposal.name })}</p>
        <div className="cz-step-foot">
          <Button variant="primary" icon={Play} isDisabled={!canRun || updating} onPress={() => void buildAndRun()}>
            {t("containerize.steps.buildAndRun", "Build and Run")}
          </Button>
          {!canRun && <span className="subtle cz-foot-note">{t("containerize.steps.writeDockerfileComposeYaml", "Write the Dockerfile and compose.yaml first.")}</span>}
        </div>
      </Step>
    </ol>
  );
}

/** What Build and Run does, as one sentence for each case. */
function runText(t: Translate, { file, service, port, folder }: { file: string; service: string | null; port: number | null; folder: string }) {
  if (service && port)
    return t("containerize.run.servicePort", "Opens {{file}} as an app, builds the image, starts {{service}} on http://localhost:{{port}} and turns on Watch, so saving a file in {{folder}} updates the running container.", { file, service, port: String(port), folder });
  if (service) return t("containerize.run.service", "Opens {{file}} as an app, builds the image, starts {{service}} and turns on Watch, so saving a file in {{folder}} updates the running container.", { file, service, folder });
  if (port)
    return t("containerize.run.appPort", "Opens {{file}} as an app, builds the image, starts the app on http://localhost:{{port}} and turns on Watch, so saving a file in {{folder}} updates the running container.", { file, port: String(port), folder });
  return t("containerize.run.app", "Opens {{file}} as an app, builds the image, starts the app and turns on Watch, so saving a file in {{folder}} updates the running container.", { file, folder });
}

/** A fact and where it came from: a file, or Quayside's default. */
function FactValue({ value, from, mono = false }: { value: string; from: string | null; mono?: boolean }) {
  const t = useT();
  return (
    <span className="cz-fact">
      <span className={mono ? "mono cz-fact-value" : "cz-fact-value"} translate={mono ? "no" : undefined}>
        {value}
      </span>
      <span className="cz-fact-from">
        {from ? (
          <>
            <T
              id="containerize.factValue.from"
              message="from {{file}}"
              values={{
                file: (
                  <span className="mono" translate="no">
                    {from}
                  </span>
                ),
              }}
            />
          </>
        ) : (
          t("containerize.factValue.quaysidesDefault", "Quayside's default")
        )}
      </span>
    </span>
  );
}

function Found({ proposal }: { proposal: Proposal }) {
  const t = useT();
  const r = proposal.report!;
  return (
    <div className="cz-found">
      <Facts label={t("containerize.found.project", "The project")}>
        <Fact icon={Boxes} label={t("containerize.found.stack", "Stack")}>
          <FactValue value={r.framework ? t("containerize.found.frameworkOn", "{{framework}} on {{runtime}}", { framework: r.framework, runtime: r.label }) : r.label} from={r.evidence[0]?.file ?? null} />
        </Fact>
        <Fact icon={Cpu} label={t("containerize.found.runtime", "Runtime")}>
          <FactValue value={`${r.label} ${r.version.value}`} from={r.version.from} />
        </Fact>
        <Fact icon={PackageOpen} label={t("containerize.found.installs", "Installs with")}>
          <FactValue value={r.tool.value} from={r.tool.from} />
        </Fact>
        <Fact icon={SquareTerminal} label={t("containerize.found.runs", "Runs")}>
          {r.entry ? <FactValue value={r.entry.value} from={r.entry.from} mono /> : <span className="subtle">{t("containerize.found.noEntryPointFound", "No entry point found")}</span>}
        </Fact>
        <Fact icon={Network} label={t("containerize.found.port", "Port")}>
          {r.port ? <FactValue value={r.port.value} from={r.port.from} mono /> : <span className="subtle">{t("containerize.found.noneFoundSetOne", "None found; set one below if the app serves one")}</span>}
        </Fact>
      </Facts>
      {r.evidence.length > 0 && (
        <div className="cz-evidence">
          <h3 className="cz-subhead">{t("containerize.found.evidence", "Evidence")}</h3>
          <ul className="cz-evidence-list">
            {r.evidence.map((e) => (
              <li key={`${e.file}:${e.says}`} className="cz-evidence-item">
                <FileText size={14} aria-hidden="true" />
                <span className="mono" translate="no">
                  {e.file}
                </span>
                <span className="cz-evidence-says">{e.says}</span>
              </li>
            ))}
          </ul>
        </div>
      )}
      {r.notes.map((n) => (
        <Banner key={n} tone="info" icon={Info} title={n} quiet />
      ))}
      {proposal.truncated && (
        <Banner tone="info" icon={Info} title={t("containerize.found.folderLarge", "This folder is large")} quiet>
          {t(
            "containerize.found.readFirst",
            { one: "Quayside read the first {{count}} entry. If it holds several projects, choose the project's own folder.", other: "Quayside read the first {{count}} entries. If it holds several projects, choose the project's own folder." },
            { count: proposal.scanned },
          )}
        </Banner>
      )}
    </div>
  );
}

function Choices({ proposal, onChoose }: { proposal: Proposal; onChoose: (next: ChoiceSet) => void }) {
  const t = useT();
  const apps = proposal.report?.apps ?? [];
  const detected = proposal.report?.port ? Number(proposal.report.port.value) : null;
  const [portText, setPortText] = useState(proposal.port ? String(proposal.port) : "");
  const [shown, setShown] = useState(proposal.port);
  if (shown !== proposal.port) {
    setShown(proposal.port);
    setPortText(proposal.port ? String(proposal.port) : "");
  }
  const parsed = /^\d{1,5}$/.test(portText.trim()) ? Number(portText.trim()) : null;
  const invalid = portText.trim() !== "" && (parsed == null || parsed < 1 || parsed > 65535);
  const apply = () => {
    if (invalid || parsed === proposal.port) return;
    onChoose({ port: parsed == null || parsed === detected ? null : parsed });
  };
  return (
    <div className="cz-choices">
      {apps.length > 1 && (
        <RadioGroup className="cz-bases cz-apps" value={proposal.project ?? undefined} onChange={(path) => onChoose({ project: path === apps[0]?.path ? null : path })}>
          <Label className="field-label">{t("containerize.choices.app", "App")}</Label>
          <div className="cz-base-list">
            {apps.map((a) => (
              <Radio key={a.path} value={a.path} className="cz-base">
                <span className="cz-base-mark" aria-hidden="true" />
                <span className="cz-base-body">
                  <span className="cz-base-name">{fileStem(a.path)}</span>
                  <span className="cz-base-image mono" translate="no">
                    {a.path}
                  </span>
                  <span className="cz-base-detail">{a.detail}</span>
                </span>
              </Radio>
            ))}
          </div>
        </RadioGroup>
      )}
      <RadioGroup className="cz-bases" value={proposal.base ?? undefined} onChange={(id) => onChoose({ base: id === proposal.bases[0]?.id ? null : id })}>
        <Label className="field-label">{t("containerize.choices.baseImage", "Base image")}</Label>
        <div className="cz-base-list">
          {proposal.bases.map((b) => (
            <Radio key={b.id} value={b.id} className="cz-base">
              <span className="cz-base-mark" aria-hidden="true" />
              <span className="cz-base-body">
                <span className="cz-base-name">{b.label}</span>
                <span className="cz-base-image mono" translate="no">
                  {b.image}
                </span>
                <span className="cz-base-detail">{b.detail}</span>
              </span>
            </Radio>
          ))}
        </div>
      </RadioGroup>
      <form
        className="cz-port"
        onSubmit={(e) => {
          e.preventDefault();
          apply();
        }}
      >
        <TextField className="field" value={portText} onChange={setPortText} onBlur={apply} isInvalid={invalid} name="port">
          <Label className="field-label">{t("containerize.choices.port", "Port")}</Label>
          <Input className="input mono" inputMode="numeric" placeholder={t("containerize.choices.none", "None")} spellCheck={false} autoComplete="off" />
          <Text slot="description" className="field-description">
            {detected
              ? proposal.report?.port?.from
                ? t("containerize.choices.listensFrom", "The app listens on {{port}}, from {{file}}.", { port: String(detected), file: proposal.report.port.from })
                : t("containerize.choices.listensFromCode", "The app listens on {{port}}, from its code.", { port: String(detected) })
              : t("containerize.choices.noPort", "Quayside found no port. Leave it empty for a worker.")}
          </Text>
          {invalid && <p className="field-error">{t("containerize.choices.portRange", "Choose a port from 1 to 65535.")}</p>}
        </TextField>
        {proposal.port !== detected && detected != null && (
          <Button size="sm" variant="quiet" icon={RotateCcw} onPress={() => onChoose({ port: null })}>
            {t("containerize.choices.usePort", "Use {{port}}", { port: String(detected) })}
          </Button>
        )}
      </form>
    </div>
  );
}

function FileTabs({ files, review, watch, service }: { files: Draft[]; review: Review | null; watch: ProposedWatchRule[]; service: string | null }) {
  const t = useT();
  const [tab, setTab] = useState<Key>(files[0]?.name ?? "");
  return (
    <Tabs className="tabs cz-files" selectedKey={tab} onSelectionChange={setTab}>
      <TabList className="tab-list" aria-label={t("containerize.fileTabs.draftedFiles", "Drafted files")}>
        {files.map((f) => (
          <Tab key={f.name} id={f.name} className="tab">
            <FileCode size={14} aria-hidden="true" />
            <span className="mono" translate="no">
              {f.name}
            </span>
            <span className="tag" data-tone={f.state === "changed" ? "warn" : undefined}>
              {STATE_WORDS[f.state]}
            </span>
            {f.refined && (
              <span className="tag">
                <Sparkles size={12} aria-hidden="true" /> {t("containerize.fileTabs.refined", "Refined")}
              </span>
            )}
          </Tab>
        ))}
      </TabList>
      {files.map((f) => (
        <TabPanel key={f.name} id={f.name} className="tab-panel">
          <FilePanel file={f} review={/^(Docker|Container)file$/.test(f.name) ? review : null} watch={/compose\.ya?ml$/.test(f.name) ? watch : []} service={service} />
        </TabPanel>
      ))}
    </Tabs>
  );
}

function FilePanel({ file, review, watch, service }: { file: Draft; review: Review | null; watch: ProposedWatchRule[]; service: string | null }) {
  const t = useT();
  const [view, setView] = useState<"draft" | "changes">("draft");
  const [selected, setSelected] = useState<string | null>(null);
  const showChanges = file.state === "changed" && view === "changes";
  return (
    <div className="cz-file">
      <div className="cz-file-bar">
        <span className="subtle">{fileAbout(t, file.name) ?? fileAbout(t, file.name.replace(/^docker-/, "")) ?? ""}</span>
        {file.state === "changed" && (
          <Segmented
            label={t("containerize.filePanel.show", "Show {{file}}", { file: file.name })}
            value={view}
            onChange={setView}
            options={[
              { id: "draft", label: t("containerize.filePanel.draft", "Draft") },
              { id: "changes", label: t("containerize.filePanel.changes", "Changes") },
            ]}
          />
        )}
      </div>
      {file.state === "changed" && <p className="subtle cz-file-note">{t("containerize.filePanel.differs", "{{file}} is already in the folder and differs. Write Files replaces it only if you tick it.", { file: file.name })}</p>}
      {showChanges ? (
        <DiffView file={file.path} diff={file.diff} />
      ) : review ? (
        <>
          <StagesStrip check={review} />
          <div className="df-workbench df-workbench-compact">
            <div className="df-source">
              <DockerfileCode check={{ text: file.text, findings: review.findings, instructions: review.instructions }} selected={selected} onSelect={setSelected} />
            </div>
            <div className="df-side">
              <FindingsList check={review} selected={selected} onSelect={setSelected} empty={t("containerize.filePanel.quaysidesChecksFindNothing", "Quayside's checks find nothing in this draft.")} />
            </div>
          </div>
        </>
      ) : (
        <div className="cz-code" tabIndex={0} role="region" aria-label={file.name}>
          <CodeView text={file.text.replace(/\n$/, "")} lang={/\.ya?ml$/.test(file.name) ? "yaml" : undefined} />
        </div>
      )}
      {watch.length > 0 && !showChanges && <WatchRules rules={watch} service={service} />}
    </div>
  );
}

/** What a drafted file is for, by its name. */
function fileAbout(t: Translate, name: string): string | undefined {
  switch (name) {
    case "Dockerfile":
    case "Containerfile":
      return t("containerize.file.dockerfile", "How the image is built: dependencies in their own cached stage, the app run by a user that isn't root.");
    case ".dockerignore":
      return t("containerize.file.dockerignore", "What stays out of the build: dependencies, build output, Git history and secrets like .env.");
    case "compose.yaml":
    case "compose.yml":
      return t("containerize.file.compose", "How the app runs: its port, an optional .env file, and the watch rules that keep it up to date.");
  }
}

/** What a watch rule does when a file under its path changes: one sentence for each action, with or without the service. */
function watchAction(t: Translate, action: ProposedWatchRule["action"], service: string | null): string {
  switch (action) {
    case "sync":
      return service ? t("containerize.watch.syncService", "Copies the change in {{service}}", { service }) : t("containerize.watch.sync", "Copies the change in");
    case "rebuild":
      return t("containerize.watch.rebuild", "Rebuilds the image");
    case "restart":
      return service ? t("containerize.watch.restartService", "Restarts {{service}}", { service }) : t("containerize.watch.restart", "Restarts");
    case "sync+restart":
      return service ? t("containerize.watch.syncRestartService", "Copies in, then restarts {{service}}", { service }) : t("containerize.watch.syncRestart", "Copies in, then restarts");
    case "sync+exec":
      return service ? t("containerize.watch.syncExecService", "Copies in, then runs a command {{service}}", { service }) : t("containerize.watch.syncExec", "Copies in, then runs a command");
  }
}

function WatchRules({ rules, service }: { rules: ProposedWatchRule[]; service: string | null }) {
  const t = useT();
  return (
    <div className="cz-watch">
      <h3 className="cz-subhead">
        <Eye size={14} aria-hidden="true" /> {t("containerize.watchRules.title", "Watch rules")}
      </h3>
      <ul className="cz-watch-list">
        {rules.map((r) => (
          <li key={`${r.action}:${r.path}`} className="cz-watch-rule">
            <span className="mono cz-watch-path" translate="no">
              {r.path}
            </span>
            <span className="cz-watch-action">
              {watchAction(t, r.action, service)}
              {r.target ? (
                <>
                  {" "}
                  <T
                    id="containerize.watchRules.at"
                    message="at {{target}}"
                    values={{
                      target: (
                        <span className="mono" translate="no">
                          {r.target}
                        </span>
                      ),
                    }}
                  />
                </>
              ) : null}
            </span>
            <span className="cz-watch-why subtle">{r.why}</span>
          </li>
        ))}
      </ul>
    </div>
  );
}

/** What Write Files does with each file; a file already in the folder shows its changes beside the box that replaces it. */
function WritePlan({ files, replace, onReplace }: { files: Draft[]; replace: Set<string>; onReplace: (next: Set<string>) => void }) {
  return (
    <ul className="cz-plan">
      {files.map((f) => (
        <li key={f.name} className="cz-plan-item" data-state={f.state}>
          {f.state === "changed" ? (
            <>
              <Checkbox
                className="checkbox"
                isSelected={replace.has(f.name)}
                onChange={(on) => {
                  const next = new Set(replace);
                  if (on) next.add(f.name);
                  else next.delete(f.name);
                  onReplace(next);
                }}
              >
                {({ isSelected }) => (
                  <>
                    <span className="checkbox-box" aria-hidden="true">
                      {isSelected && <Check size={12} strokeWidth={3} />}
                    </span>
                    <span>
                      <T
                        id="containerize.writePlan.replace"
                        message="Replace {{file}} {{#rest}}with the draft. Its changes:{{/rest}}"
                        values={{
                          file: (
                            <span className="mono" translate="no">
                              {f.name}
                            </span>
                          ),
                          rest: (text) => <span className="subtle">{text}</span>,
                        }}
                      />
                    </span>
                  </>
                )}
              </Checkbox>
              <DiffView file={f.path} diff={f.diff} />
            </>
          ) : (
            <span className="cz-plan-line">
              {f.state === "new" ? <FilePlus size={14} aria-hidden="true" /> : <Check size={14} aria-hidden="true" />}
              <span>
                <T
                  id="containerize.writePlan.file"
                  message={{ new: "Creates {{file}}.", same: "{{file}} is in the folder as drafted.", other: "{{file}}." }}
                  values={{
                    select: f.state,
                    file: (
                      <span className="mono" translate="no">
                        {f.name}
                      </span>
                    ),
                  }}
                />
              </span>
            </span>
          )}
        </li>
      ))}
    </ul>
  );
}
