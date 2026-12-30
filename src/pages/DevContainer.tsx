import { useQuery } from "@tanstack/react-query";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import {
  Boxes,
  Box,
  Check,
  CircleCheck,
  CircleX,
  Container as ContainerIcon,
  Download,
  FileBraces,
  FolderOpen,
  Hammer,
  Info,
  Laptop,
  Layers,
  Plug,
  Puzzle,
  RefreshCw,
  SquareCode,
  Trash,
  TriangleExclamationPoint,
  Workflow,
  type LucideIcon,
} from "lucide-react";
import { lazy, Suspense, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Breadcrumb, Breadcrumbs, Button as AriaButton, Checkbox, Dialog, Heading, Link, Modal, ModalOverlay, Tab, TabList, TabPanel, Tabs, type Key } from "react-aria-components";
import { useNavigate, useParams, useSearchParams } from "react-router";
import { ContainerArt } from "../components/art";
import { Collapsible, FocusToggle, useDetailFocus } from "../components/DetailFocus";
import { CopyButton, DetailHeader, Endpoints, Fact, Facts, MetaItem } from "../components/DetailLayout";
import { canRebuild, DevChip, RunSteps, ToolChecks } from "../components/DevContainerParts";
import { CodeView } from "../components/FilePreview";
import { Logs } from "../components/LogViewer";
import { Section } from "../components/Section";
import { Lamp } from "../components/status";
import { ContainerTerminal } from "../components/Terminal";
import { Banner, Button, ButtonGroup, DialogBody, EmptyState, IconButton, PlayIcon, SkeletonRows, StopIcon } from "../components/ui";
import { useActivity } from "../lib/activity";
import { engineNames, type AppContainer } from "../lib/api";
import { appContainers, baseName } from "../lib/apps";
import {
  busyLamp,
  devcontainersApi,
  devLamp,
  featureName,
  relativeTo,
  runStore,
  shortImage,
  useDevActions,
  useDevContainers,
  useDevRun,
  useDevTools,
  type ConfigProblem,
  type DevConfig,
  type DevContainerApp,
  type DevRun,
} from "../lib/devcontainers";
import { useActiveKind } from "../lib/engine";
import { useFeature } from "../lib/features";
import { T, useT, type Translate } from "../lib/i18n";
import type { AlertTarget } from "../lib/logalerts";
import { useConfirmedMissing } from "../lib/queries";
import { ServicesTable } from "./Apps";

// Loaded on first open, so the page pays nothing for the change timeline until it's asked for.
const TimelinePanel = lazy(() => import("../components/Timeline").then((m) => ({ default: m.TimelinePanel })));

/** The container a terminal opens in: Compose's service, or the running and newest one. */
function mainContainer(dev: DevContainerApp): AppContainer | undefined {
  const all = dev.workloads.flatMap((w) => w.containers).filter((c) => c.containerId);
  const service = dev.devcontainer.service;
  return (service ? dev.workloads.find((w) => w.name === service)?.containers.find((c) => c.containerId) : undefined) ?? all.find((c) => c.state === "running") ?? all[0];
}

export function DevContainerPage() {
  const t = useT();
  const { key: raw = "" } = useParams();
  const key = decodeURIComponent(raw);
  const navigate = useNavigate();
  const [params, setParams] = useSearchParams();
  const focus = useDetailFocus();
  const engine = useActiveKind();
  const list = useDevContainers();
  const dev = list.data?.find((d) => d.devcontainer.key === key);
  const missing = useConfirmedMissing(list, !!dev, `${engine}/devcontainer/${key}`);
  const actions = useDevActions();
  const run = useDevRun(key);
  const tab = params.get("tab") ?? "overview";
  // The tab shows while the flag is on, and for a link straight to it, which explains how to turn it on.
  const timeline = useFeature("change-timeline") || tab === "timeline";
  // Rebuild… in the Apps list comes here with ?rebuild=1. "run" opens on the last Rebuild's steps.
  const [rebuilding, setRebuilding] = useState<false | "plan" | "run">(() => (params.get("rebuild") === "1" ? "plan" : false));
  useEffect(() => {
    if (params.get("rebuild") === "1") setParams((p) => (p.delete("rebuild"), p), { replace: true });
  }, []); // eslint-disable-line react-hooks/exhaustive-deps
  const services = useMemo(() => (dev ? appContainers(dev) : []), [dev]);
  const setTab = (next: string) => setParams((p) => (p.set("tab", next), p), { replace: true });

  if (missing === "checking") {
    return (
      <div className="page">
        <SkeletonRows rows={3} label={t("devContainer.loadingDevContainer", "Loading dev container")} />
      </div>
    );
  }
  if (!dev) {
    return (
      <div className="page">
        <EmptyState
          art={<ContainerArt />}
          title={t("devContainer.devContainerIsntHere", "This dev container isn't here anymore")}
          actions={
            <>
              <Button icon={FolderOpen} onPress={() => void actions.openFolder()}>
                {t("devContainer.openDevContainer", "Open Dev Container…")}
              </Button>
              <Button variant="primary" onPress={() => navigate("/apps")}>
                {t("devContainer.backApps", "Back to Apps")}
              </Button>
            </>
          }
        >
          {t("devContainer.containerWasRemovedQuayside", "Its container was removed, and Quayside doesn't have its folder. Open the folder to list it again.")}
        </EmptyState>
      </div>
    );
  }

  const info = dev.devcontainer;
  const compose = !!info.composeProject;
  const busy = run?.status === "running";
  const lamp = busyLamp(run) ?? devLamp(dev);
  const created = services.some((s) => s.containerId);
  const main = mainContainer(dev);
  const published = services.flatMap((s) => s.ports.filter((p) => p.hostPort != null));
  const title = info.config?.name && info.config.name !== dev.name ? info.config.name : null;
  const live = services.flatMap((s) => (s.containerId && s.containerName ? [{ name: s.containerName, id: s.containerId }] : []));

  return (
    <div className="page page-detail" data-focus={focus.expanded || undefined}>
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/apps">{t("devContainer.apps", "Apps")}</Link>
          </Breadcrumb>
          <Breadcrumb>
            <Link aria-current="page">{dev.name}</Link>
          </Breadcrumb>
        </Breadcrumbs>
      </div>

      <Collapsible collapsed={focus.expanded}>
        <DetailHeader
          title={dev.name}
          status={
            <>
              <Lamp spec={lamp} />
              <MetaItem>
                <DevChip />
              </MetaItem>
              {title && <MetaItem>{title}</MetaItem>}
            </>
          }
          actions={
            <>
              {created ? (
                <IconButton
                  icon={Trash}
                  label={t("devContainer.remove", "Remove {{name}}", { name: dev.name })}
                  tooltip={compose ? t("devContainer.removeContainers", "Remove containers") : t("devContainer.removeContainer", "Remove container")}
                  isDisabled={busy}
                  onPress={() => void actions.remove(dev, info.openedMs == null ? () => navigate("/apps") : undefined)}
                />
              ) : (
                info.openedMs != null && <IconButton icon={Trash} label={t("devContainer.forget", "Forget {{name}}", { name: dev.name })} tooltip={t("devContainer.forgetFolder", "Forget this folder")} isDisabled={busy} onPress={() => void actions.forget(dev).then(() => navigate("/apps"))} />
              )}
              <ButtonGroup label={t("devContainer.devContainerActions", "Dev container actions")}>
                {created &&
                  (dev.running > 0 ? (
                    <Button icon={StopIcon} isDisabled={busy} onPress={() => actions.run(dev, "stop")}>
                      {t("devContainer.stop", "Stop")}
                    </Button>
                  ) : (
                    <Button icon={PlayIcon} isDisabled={busy} onPress={() => actions.run(dev, "start")}>
                      {t("devContainer.start", "Start")}
                    </Button>
                  ))}
                <Button icon={Hammer} isDisabled={busy || !info.config} onPress={() => setRebuilding("plan")}>
                  {t("devContainer.rebuild", "Rebuild…")}
                </Button>
              </ButtonGroup>
              <Button variant="primary" icon={SquareCode} isDisabled={info.configMissing || busy} onPress={() => void actions.openInVsCode(dev)}>
                {t("devContainer.openVsCode", "Open in VS Code")}
              </Button>
            </>
          }
        />
        <Facts label={t("devContainer.about", "About {{name}}", { name: dev.name })}>
          <Fact icon={FolderOpen} label={t("devContainer.folder", "Folder")} wide action={<CopyButton value={info.folder} label={t("devContainer.copyFoldersPath", "Copy the folder's path")} />}>
            <span className="mono truncate fact-line" title={info.folder} translate="no">
              {info.folder}
            </span>
          </Fact>
          <Fact icon={FileBraces} label={t("devContainer.configuration", "Configuration")}>
            <span className="mono truncate fact-line" title={info.configFile} translate="no">
              {relativeTo(info.folder, info.configFile)}
            </span>
          </Fact>
          <SourceFact dev={dev} />
          <Fact icon={Box} label={t("devContainer.workspace", "Workspace")}>
            <span className="mono truncate fact-line" title={t("devContainer.inside", "{{folder}} is at {{workspaceFolder}} inside", { folder: info.folder, workspaceFolder: info.workspaceFolder })} translate="no">
              {info.workspaceFolder}
            </span>
          </Fact>
          {main?.containerId && (
            <Fact icon={ContainerIcon} label={t("devContainer.container", "Container")}>
              <Link className="link mono truncate fact-line" href={`/containers/${encodeURIComponent(main.containerId)}`} translate="no">
                {main.containerName ?? main.name}
              </Link>
            </Fact>
          )}
          {published.length > 0 && (
            <Fact icon={Plug} label={t("devContainer.endpoints", "Endpoints")} wide>
              <Endpoints ports={published} running={dev.running > 0} />
            </Fact>
          )}
        </Facts>
      </Collapsible>

      {info.problem && <ProblemBanner problem={info.problem} onShow={() => setTab("file")} />}
      {info.configMissing && (
        <Banner tone="warn" icon={TriangleExclamationPoint} title={t("devContainer.devcontainerJsonIsntThere", "Its devcontainer.json isn't there anymore")}>
          <T id="devContainer.lastFoundAt" message="Quayside last found it at {{file}}." values={{ file: <span className="mono">{info.configFile}</span> }} />{" "}
          {created ? t("devContainer.containerStillWorks", "The container still works; Rebuild and Open in VS Code need the file.") : t("devContainer.putBackOrForget", "Put it back, or forget this folder.")}
        </Banner>
      )}
      {info.unreadable && (
        <Banner tone="warn" icon={TriangleExclamationPoint} title={t("devContainer.quaysideCantReadDevcontainer", "Quayside can't read its devcontainer.json")}>
          {info.unreadable}
        </Banner>
      )}
      {run?.action === "rebuild" && !rebuilding && <RunLine run={run} onShow={() => setRebuilding("run")} />}

      <Tabs className="tabs" selectedKey={tab} onSelectionChange={(k: Key) => setTab(String(k))}>
        <div className="tabs-bar">
          <TabList className="tab-list" aria-label={t("devContainer.devContainerViews", "Dev container views")}>
            <Tab id="overview" className="tab">
              {t("devContainer.tab.overview", "Overview")}
            </Tab>
            {compose && (
              <Tab id="services" className="tab">
                {t("devContainer.tab.services", "Services ({{count}})", { count: services.length })}
              </Tab>
            )}
            <Tab id="logs" className="tab">
              {t("devContainer.tab.logs", "Logs")}
            </Tab>
            <Tab id="terminal" className="tab">
              {t("devContainer.tab.terminal", "Terminal")}
            </Tab>
            {timeline && (
              <Tab id="timeline" className="tab">
                {t("devContainer.tab.timeline", "Timeline")}
              </Tab>
            )}
            <Tab id="file" className="tab">
              {t("devContainer.tab.configFile", "Config File")}
            </Tab>
          </TabList>
          <FocusToggle expanded={focus.expanded} onToggle={focus.toggle} />
        </div>
        <TabPanel id="overview" className="tab-panel">
          <Overview dev={dev} />
        </TabPanel>
        {compose && (
          <TabPanel id="services" className="tab-panel">
            <ServicesTable app={dev} services={services} />
          </TabPanel>
        )}
        <TabPanel id="logs" className="tab-panel">
          <DevLogs dev={dev} services={services} />
        </TabPanel>
        <TabPanel id="terminal" className="tab-panel" shouldForceMount>
          {main?.containerId && main.state ? (
            <ContainerTerminal
              key={main.containerId}
              containerId={main.containerId}
              containerName={main.containerName ?? main.name}
              state={main.state}
              isVisible={tab === "terminal"}
              onStart={() => actions.run(dev, "start")}
              open={(sessionId, cols, rows, onEvent) => devcontainersApi.terminalOpen(engine, main.containerId!, sessionId, cols, rows, onEvent)}
            />
          ) : (
            <EmptyState title={t("devContainer.noContainerYet", "No container yet")}>
              {remoteUser(info.config)
                ? t("devContainer.terminalAsUser", "Rebuild it, or open it in VS Code, and its terminal opens here as {{user}} in {{folder}}, as in VS Code.", { user: remoteUser(info.config)!, folder: info.workspaceFolder })
                : t("devContainer.terminalHere", "Rebuild it, or open it in VS Code, and its terminal opens here in {{folder}}, as in VS Code.", { folder: info.workspaceFolder })}
            </EmptyState>
          )}
        </TabPanel>
        {timeline && (
          <TabPanel id="timeline" className="tab-panel">
            <Suspense fallback={<SkeletonRows rows={4} label={t("devContainer.loadingTimeline", "Loading the timeline")} />}>
              <TimelinePanel
                subject={{ kind: "app", name: info.timelineApp }}
                label={dev.name}
                live={live}
                diagnose={(e) =>
                  info.composeProject
                    ? { assist: "app", engine, name: info.composeProject, at: e.at }
                    : main?.containerId
                      ? { assist: "container", engine, id: main.containerId, trouble: e.kind === "health" ? "unhealthy" : "stopped", at: e.at }
                      : null
                }
              />
            </Suspense>
          </TabPanel>
        )}
        <TabPanel id="file" className="tab-panel">
          <ConfigFile dev={dev} />
        </TabPanel>
      </Tabs>
      {rebuilding && <RebuildDialog dev={dev} showRun={rebuilding === "run"} onClose={() => setRebuilding(false)} />}
    </div>
  );
}

/** Who the terminal opens as, when the configuration says. */
const remoteUser = (config: DevConfig | null) => config?.remoteUser ?? config?.containerUser ?? null;

function SourceFact({ dev }: { dev: DevContainerApp }) {
  const t = useT();
  const info = dev.devcontainer;
  const source = info.config?.source;
  switch (source?.kind) {
    case "image":
      return (
        <Fact icon={Layers} label={t("devContainer.sourceFact.image", "Image")}>
          <span className="mono truncate fact-line" title={source.image} translate="no">
            {shortImage(source.image)}
          </span>
        </Fact>
      );
    case "dockerfile":
      return (
        <Fact icon={Hammer} label={t("devContainer.sourceFact.dockerfile", "Dockerfile")}>
          <span className="mono truncate fact-line" title={source.dockerfile} translate="no">
            {relativeTo(info.folder, source.dockerfile)}
            {source.target && <span className="subtle"> · {source.target}</span>}
          </span>
        </Fact>
      );
    case "compose":
      return (
        <Fact icon={Boxes} label={t("devContainer.sourceFact.compose", "Compose")}>
          <span className="mono truncate fact-line" title={source.files.join("\n")} translate="no">
            {source.files.map((f) => relativeTo(info.folder, f)).join(", ")}
            {source.service && <span className="subtle"> · {source.service}</span>}
          </span>
        </Fact>
      );
    default:
      return null;
  }
}

/** Where a devcontainer.json stops being valid: the line, a caret under the spot, and the lines around it. */
function ProblemBanner({ problem, onShow }: { problem: ConfigProblem; onShow: () => void }) {
  const t = useT();
  return (
    <Banner
      tone="danger"
      icon={CircleX}
      title={t("devContainer.problemBanner.title", "devcontainer.json has a mistake on line {{line}}", { line: String(problem.line) })}
      actions={
        <Button size="sm" icon={FileBraces} onPress={onShow}>
          {t("devContainer.problemBanner.showFile", "Show the File")}
        </Button>
      }
    >
      <p className="devc-problem-message">
        {t("devContainer.problemBanner.lineColumn", "Line {{line}}, column {{column}}: {{message}}", { line: String(problem.line), column: String(problem.column), message: problem.message })}
      </p>
      <Excerpt problem={problem} />
    </Banner>
  );
}

function Excerpt({ problem }: { problem: ConfigProblem }) {
  const t = useT();
  return (
    <pre className="devc-excerpt" aria-label={t("devContainer.excerpt.label", "devcontainer.json around line {{line}}", { line: String(problem.line) })}>
      {problem.excerpt.map((l) => {
        const marked = l.number === problem.line;
        // Tabs stay tabs, so the caret lands under the same character however wide a tab shows.
        const lead = l.text.slice(0, Math.max(0, problem.column - 1)).replace(/[^\t]/g, " ");
        return (
          <span key={l.number} className="devc-excerpt-row" data-mark={marked || undefined}>
            <span className="devc-excerpt-number" aria-hidden="true">
              {l.number}
            </span>
            <span className="devc-excerpt-text">
              {l.text || " "}
              {marked && (
                <span className="devc-excerpt-caret" aria-hidden="true">
                  {"\n"}
                  {lead}^
                </span>
              )}
            </span>
          </span>
        );
      })}
    </pre>
  );
}

/** A Rebuild that's running or just ended, while its dialog is closed. */
function RunLine({ run, onShow }: { run: DevRun; onShow: () => void }) {
  const t = useT();
  const current = run.steps.find((s) => s.status === "running");
  const done = run.steps.filter((s) => s.status === "done" || s.status === "skipped").length;
  if (run.status === "running") {
    return (
      <Banner tone="info" icon={Hammer} title={t("devContainer.runLine.rebuilding", "Rebuilding {{name}}", { name: run.name })} quiet actions={<Button size="sm" onPress={onShow}>{t("devContainer.runLine.showProgress", "Show Progress")}</Button>}>
        {current ? `${current.title}… ` : ""}
        {run.steps.length > 0 && t("devContainer.runLine.step", "Step {{step}} of {{count}}.", { step: Math.min(done + 1, run.steps.length), count: run.steps.length })}
      </Banner>
    );
  }
  if (run.status === "succeeded") return null;
  return (
    <Banner
      tone={run.status === "cancelled" ? "info" : "danger"}
      icon={run.status === "cancelled" ? Info : CircleX}
      title={run.status === "cancelled" ? t("devContainer.runLine.rebuildingWasCancelled", "Rebuilding {{name}} was cancelled", { name: run.name }) : t("devContainer.runLine.didntRebuild", "{{name}} didn't rebuild", { name: run.name })}
      actions={
        <>
          <Button size="sm" onPress={onShow}>
            {t("devContainer.runLine.showWhatHappened", "Show What Happened")}
          </Button>
          <Button size="sm" variant="quiet" onPress={() => runStore.dismiss(run.key)}>
            {t("devContainer.runLine.dismiss", "Dismiss")}
          </Button>
        </>
      }
    >
      {run.error && run.status !== "cancelled" ? run.error.message : t("devContainer.runLine.devContainerCliStopped", "The Dev Container CLI stopped. Rebuild again to finish.")}
    </Banner>
  );
}

// ───────────── Overview ─────────────

/** When a lifecycle command runs. */
function hookWhen(t: Translate, hook: string): string {
  switch (hook) {
    case "initializeCommand":
      return t("devContainer.hook.initialize", "On this computer, each time before it's created or started");
    case "onCreateCommand":
      return t("devContainer.hook.onCreate", "Once, when it's first created");
    case "updateContentCommand":
      return t("devContainer.hook.updateContent", "Once it's created, and again when the content changes");
    case "postCreateCommand":
      return t("devContainer.hook.postCreate", "Once, after it's created");
    case "postStartCommand":
      return t("devContainer.hook.postStart", "Each time it starts");
    case "postAttachCommand":
      return t("devContainer.hook.postAttach", "Each time VS Code connects");
    default:
      return "";
  }
}

/** What happens to the container when VS Code closes; the setting's own value when Quayside doesn't know it. */
function shutdownWord(t: Translate, action: string): string {
  switch (action) {
    case "none":
      return t("devContainer.shutdown.none", "Keeps running");
    case "stopContainer":
      return t("devContainer.shutdown.stopContainer", "Stops");
    case "stopCompose":
      return t("devContainer.shutdown.stopCompose", "Compose stops it");
    default:
      return action;
  }
}

function Overview({ dev }: { dev: DevContainerApp }) {
  const t = useT();
  const info = dev.devcontainer;
  const c = info.config;
  if (!c) {
    return (
      <EmptyState art={<FileBraces size={22} aria-hidden="true" />} title={t("devContainer.overview.nothingReadYet", "Nothing to read yet")}>
        {info.problem
          ? t("devContainer.overview.onceDevcontainerJsonValid", "Once devcontainer.json is valid again, what it builds, the features it adds and the commands it runs show here.")
          : t("devContainer.overview.quaysideReadsWhatDev", "Quayside reads what the dev container is made of from its devcontainer.json, which it can't read right now.")}
      </EmptyState>
    );
  }
  const hooks = c.lifecycle.length;
  const ports = c.forwardPorts.length + c.appPorts.length;
  const shutdown = c.shutdownAction ?? (info.composeProject ? "stopCompose" : "stopContainer");
  const fields: [string, ReactNode][] = [
    [t("devContainer.overview.folderInside", "Folder inside"), <code className="mono">{info.workspaceFolder}</code>],
    [t("devContainer.overview.works", "Works as"), c.remoteUser ?? c.containerUser ? <code className="mono">{c.remoteUser ?? c.containerUser}</code> : t("devContainer.overview.imagesUser", "The image's user")],
    [t("devContainer.overview.whenVsCodeCloses", "When VS Code closes"), shutdownWord(t, shutdown)],
  ];
  if (c.remoteUser && c.containerUser && c.remoteUser !== c.containerUser) fields.push([t("devContainer.overview.containerRuns", "Container runs as"), <code className="mono">{c.containerUser}</code>]);
  if (c.env.length) fields.push([t("devContainer.overview.environment", "Environment"), <code className="mono">{c.env.join(", ")}</code>]);
  if (c.mounts.length) fields.push([t("devContainer.overview.mounts", "Mounts"), <code className="mono">{c.mounts.join("\n")}</code>]);
  if (c.runArgs.length) fields.push([t("devContainer.overview.runArguments", "Run arguments"), <code className="mono">{c.runArgs.join(" ")}</code>]);
  if (c.hostRequirements.length) fields.push([t("devContainer.overview.needs", "Needs"), c.hostRequirements.map((r) => `${r.name} ${r.value}`).join(", ")]);
  if (c.source.kind === "dockerfile" && c.source.args.length) fields.push([t("devContainer.overview.buildArguments", "Build arguments"), <code className="mono">{c.source.args.join(", ")}</code>]);
  if (c.source.kind === "compose" && c.source.runServices.length) fields.push([t("devContainer.overview.alsoStarts", "Also starts"), <code className="mono">{c.source.runServices.join(", ")}</code>]);

  return (
    <div className="summary devc-overview">
      <Section id="devc-features" title={t("devContainer.overview.features", "Features")} count={c.features.length}>
        {c.features.length === 0 ? (
          <p className="summary-empty">{t("devContainer.overview.noFeaturesFeaturesAdd", "No features. Features add tools such as Node.js or the Docker CLI to the image, and Rebuild installs them.")}</p>
        ) : (
          <table className="kv">
            <thead className="visually-hidden">
              <tr>
                <th>{t("devContainer.overview.feature", "Feature")}</th>
                <th>{t("devContainer.overview.options", "Options")}</th>
              </tr>
            </thead>
            <tbody>
              {c.features.map((f) => (
                <tr key={f.id}>
                  <th scope="row">
                    <span className="kv-key mono" translate="no">
                      {featureName(f.id)}
                    </span>
                    <span className="kv-key devc-feature-id mono" title={f.id} translate="no">
                      {f.id}
                    </span>
                  </th>
                  <td>
                    {f.options.length ? (
                      <span className="devc-tags">
                        {f.options.map((o) => (
                          <span key={o.name} className="tag mono" translate="no">
                            {o.name}: {o.value}
                          </span>
                        ))}
                      </span>
                    ) : (
                      <span className="subtle">{t("devContainer.overview.defaults", "Its defaults")}</span>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </Section>

      <Section id="devc-lifecycle" title={t("devContainer.overview.lifecycleCommands", "Lifecycle commands")} count={hooks}>
        {hooks === 0 ? (
          <p className="summary-empty">{t("devContainer.overview.noneDevcontainerJsonCan", "None. A devcontainer.json can run commands when the container is created, each time it starts, and when VS Code connects.")}</p>
        ) : (
          <ol className="devc-hooks">
            {c.lifecycle.map((h) => (
              <li key={h.hook} className="devc-hook">
                <span className="devc-hook-head">
                  <code className="mono devc-hook-name">{h.hook}</code>
                  {h.onHost && (
                    <span className="tag" data-tone="warn">
                      <Laptop size={12} aria-hidden="true" /> {t("devContainer.overview.computer", "This computer")}
                    </span>
                  )}
                  <span className="subtle">{hookWhen(t, h.hook)}</span>
                </span>
                {h.commands.map((cmd, i) => (
                  <span key={i} className="devc-hook-command">
                    {cmd.name && <span className="devc-hook-label">{cmd.name}</span>}
                    <code className="mono" translate="no">
                      {cmd.command}
                    </code>
                  </span>
                ))}
              </li>
            ))}
          </ol>
        )}
      </Section>

      <Section id="devc-ports" title={t("devContainer.overview.ports", "Ports")} count={ports}>
        {ports === 0 ? (
          <p className="summary-empty">{t("devContainer.overview.noneForwardportsListsPorts", "None. forwardPorts lists the ports VS Code forwards to this computer while it's connected.")}</p>
        ) : (
          <table className="kv">
            <thead className="visually-hidden">
              <tr>
                <th>{t("devContainer.overview.port", "Port")}</th>
                <th>{t("devContainer.overview.label", "Label")}</th>
                <th>{t("devContainer.overview.how", "How")}</th>
              </tr>
            </thead>
            <tbody>
              {c.forwardPorts.map((p) => (
                <tr key={`f-${p.host ?? ""}:${p.port}`}>
                  <th scope="row" className="mono" translate="no">
                    {p.host ? `${p.host}:${p.port}` : p.port}
                  </th>
                  <td>{p.label ?? <span className="subtle">{t("devContainer.overview.noLabel", "No label")}</span>}</td>
                  <td className="kv-action">
                    <span className="tag">{p.protocol ? t("devContainer.overview.forwardedProtocol", "Forwarded by VS Code, {{protocol}}", { protocol: p.protocol }) : t("devContainer.overview.forwarded", "Forwarded by VS Code")}</span>
                  </td>
                </tr>
              ))}
              {c.appPorts.map((p) => (
                <tr key={`a-${p}`}>
                  <th scope="row" className="mono" translate="no">
                    {p}
                  </th>
                  <td>
                    <span className="subtle">{t("devContainer.overview.noLabel", "No label")}</span>
                  </td>
                  <td className="kv-action">
                    <span className="tag">{t("devContainer.overview.published", "Published")}</span>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </Section>

      {c.extensions.length > 0 && (
        <Section id="devc-extensions" title={t("devContainer.overview.vsCodeExtensions", "VS Code extensions")} count={c.extensions.length}>
          <span className="devc-tags">
            {c.extensions.map((x) => (
              <span key={x} className="tag mono" translate="no">
                {x}
              </span>
            ))}
          </span>
        </Section>
      )}

      <Section id="devc-container" title={t("devContainer.overview.container", "Container")}>
        <dl className="summary-grid">
          {fields.map(([label, value]) => (
            <div key={label} className="summary-field">
              <dt>{label}</dt>
              <dd>{value}</dd>
            </div>
          ))}
        </dl>
      </Section>
    </div>
  );
}

function DevLogs({ dev, services }: { dev: DevContainerApp; services: AppContainer[] }) {
  const t = useT();
  const sources = useMemo(() => services.flatMap((s, i) => (s.containerId ? [{ id: s.containerId, name: s.containerName ?? s.name, state: s.state, color: i % 8 }] : [])), [services]);
  // By its name rather than its container's, which every rebuild changes.
  const saved = useMemo(() => ({ kind: "app" as const, name: dev.name }), [dev.name]);
  // A rule names the dev container's folder and configuration, so it follows each container a rebuild makes.
  const info = dev.devcontainer;
  const names = sources.map((s) => s.name).join("\n");
  const rules = useMemo<AlertTarget>(
    () => ({ kind: "devContainer", name: dev.name, folder: info.folder, config: info.configFile, key: info.key, containers: names ? names.split("\n") : [] }),
    [dev.name, info.folder, info.configFile, info.key, names],
  );
  if (sources.length === 0) return <EmptyState title={t("devContainer.devLogs.nothingShowYet", "Nothing to show yet")}>{t("devContainer.devLogs.rebuildOpenVsCode", "Rebuild it, or open it in VS Code, and its container's output streams here.")}</EmptyState>;
  return <Logs sources={sources} label={dev.name} initialTail={300} emptyText={t("devContainer.devLogs.waitingOutput", "Waiting for output…")} saved={saved} alerts={rules} />;
}

function ConfigFile({ dev }: { dev: DevContainerApp }) {
  const t = useT();
  const info = dev.devcontainer;
  const text = useQuery({ queryKey: ["devcontainers", "config", info.configFile], queryFn: () => devcontainersApi.configText(info.configFile), enabled: !info.configMissing, staleTime: 0, retry: false });
  if (info.configMissing) {
    return (
      <EmptyState art={<FileBraces size={22} aria-hidden="true" />} title={t("devContainer.configFile.theresNoDevcontainerJson", "There's no devcontainer.json to show")}>
        {t("devContainer.configFile.lastFoundAt", "Quayside last found it at {{file}}.", { file: info.configFile })}
      </EmptyState>
    );
  }
  return (
    <div className="build-dockerfile">
      <div className="build-log-bar">
        <span className="mono subtle truncate" title={info.configFile} translate="no">
          {info.configFile}
        </span>
        <span className="toolbar-spacer" />
        <CopyButton value={info.configFile} label={t("devContainer.configFile.copyDevcontainerJsonPath", "Copy the devcontainer.json path")} />
        <Button size="sm" icon={FolderOpen} onPress={() => void revealItemInDir(info.configFile)}>
          {t("devContainer.configFile.showFolder", "Show in Folder")}
        </Button>
      </div>
      {text.error ? (
        <Banner tone="warn" icon={TriangleExclamationPoint} title={t("devContainer.configFile.quaysideCantShowFile", "Quayside can't show this file")}>
          {text.error.message}
        </Banner>
      ) : text.data == null ? (
        <SkeletonRows rows={6} label={t("devContainer.configFile.loadingDevcontainerJson", "Loading devcontainer.json")} />
      ) : (
        <div className="build-dockerfile-body" tabIndex={0} role="region" aria-label={baseName(info.configFile)}>
          <CodeView text={text.data.replace(/\r\n/g, "\n").replace(/\n$/, "")} lang="jsonc" mark={info.problem?.line ?? null} />
        </div>
      )}
    </div>
  );
}

// ───────────── Rebuild ─────────────

interface PlanItem {
  icon: LucideIcon;
  text: ReactNode;
  tone?: "warn" | "ok";
}

function planItems(t: Translate, dev: DevContainerApp, created: boolean, noCache: boolean): PlanItem[] {
  const info = dev.devcontainer;
  const c = info.config;
  const items: PlanItem[] = [];
  const initialize = c?.lifecycle.find((h) => h.onHost);
  if (initialize) {
    items.push({
      icon: Laptop,
      tone: "warn",
      text: (
        <T
          id="devContainer.plan.initialize"
          message="Runs {{hook}} on this computer first: {{command}}"
          values={{
            hook: "initializeCommand",
            command: (
              <code className="mono" translate="no">
                {initialize.commands.map((x) => x.command).join(" && ")}
              </code>
            ),
          }}
        />
      ),
    });
  }
  if (created) {
    items.push({
      icon: Trash,
      text: info.composeProject
        ? t("devContainer.plan.removesContainers", "Removes {{name}}'s containers. Volumes keep their data.", { name: dev.name })
        : t("devContainer.plan.removesContainer", "Removes its container, with anything changed inside it outside {{folder}}.", { folder: info.workspaceFolder }),
    });
  }
  const source = c?.source;
  if (source?.kind === "image") {
    items.push({ icon: Download, text: <T id="devContainer.plan.uses" message="Uses {{image}}, pulling it if the engine doesn't have it." values={{ image: <code className="mono">{shortImage(source.image)}</code> }} /> });
  } else if (source?.kind === "dockerfile") {
    const dockerfile = <code className="mono">{relativeTo(info.folder, source.dockerfile)}</code>;
    items.push({
      icon: Hammer,
      text: noCache ? <T id="devContainer.plan.buildsNoCache" message="Builds {{dockerfile}} without the cache." values={{ dockerfile }} /> : <T id="devContainer.plan.builds" message="Builds {{dockerfile}}." values={{ dockerfile }} />,
    });
  } else if (source?.kind === "compose") {
    const files = <code className="mono">{source.files.map((f) => relativeTo(info.folder, f)).join(", ")}</code>;
    items.push({
      icon: Boxes,
      text: source.service ? (
        <T id="devContainer.plan.startsThenOpens" message="Starts {{files}} with Compose, then opens {{service}}." values={{ files, service: <code className="mono">{source.service}</code> }} />
      ) : (
        <T id="devContainer.plan.starts" message="Starts {{files}} with Compose." values={{ files }} />
      ),
    });
  }
  if (c?.features.length) {
    items.push({
      icon: Puzzle,
      text: t("devContainer.plan.adds", { one: "Adds {{count}} feature: {{features}}.", other: "Adds {{count}} features: {{features}}." }, { count: c.features.length, features: c.features.map((f) => featureName(f.id)).join(", ") }),
    });
  }
  const inside = c?.lifecycle.filter((h) => !h.onHost && h.hook !== "postAttachCommand") ?? [];
  if (inside.length) {
    const names = inside.map((h) => h.hook);
    const hooks = names.length > 1 ? t("devContainer.plan.and", "{{rest}} and {{last}}", { rest: names.slice(0, -1).join(", "), last: names[names.length - 1] }) : names[0];
    items.push({ icon: Workflow, text: t("devContainer.plan.runs", "Runs {{hooks}} in the new container.", { hooks }) });
  }
  items.push({ icon: FolderOpen, tone: "ok", text: t("devContainer.plan.leavesFolder", "Leaves your folder as it is.") });
  return items;
}

function RebuildDialog({ dev, showRun, onClose }: { dev: DevContainerApp; showRun: boolean; onClose: () => void }) {
  const t = useT();
  const info = dev.devcontainer;
  const tools = useDevTools();
  const actions = useDevActions();
  const run = useDevRun(info.key);
  const [noCache, setNoCache] = useState(false);
  // A Rebuild already running shows its progress straight away, as does one asked for by name.
  const [watching, setWatching] = useState(() => run?.action === "rebuild" && (showRun || run.status === "running"));
  const open = useRef(true);
  useEffect(() => {
    open.current = true;
    return () => {
      open.current = false;
    };
  }, []);
  const shown = watching && run?.action === "rebuild" ? run : undefined;
  const start = () => {
    setWatching(true);
    // The dialog shows how it ends, so the toast stays quiet while it's open.
    actions.run(dev, "rebuild", { noCache, quiet: () => open.current });
  };
  return (
    <ModalOverlay className="modal-overlay" isOpen onOpenChange={(o) => !o && onClose()} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog devc-dialog" aria-label={t("devContainer.rebuildDialog.label", "Rebuild {{name}}", { name: dev.name })}>
          {shown ? (
            <RebuildProgress dev={dev} run={shown} onRetry={start} onClose={onClose} />
          ) : (
            <div className="run-form">
              <div className="dialog-header tpl-dialog-head">
                <span className="fact-icon" aria-hidden="true">
                  <Hammer size={16} />
                </span>
                <div>
                  <Heading slot="title" className="dialog-title">
                    {t("devContainer.rebuildDialog.title", "Rebuild {{name}}?", { name: dev.name })}
                  </Heading>
                  <p className="muted">
                    <T
                      id="devContainer.rebuildDialog.how"
                      message="Quayside runs the Dev Container CLI, the tool VS Code uses, to build a new container from {{file}} and start it in place of the old one."
                      values={{ file: <span className="mono">{relativeTo(info.folder, info.configFile)}</span> }}
                    />
                  </p>
                </div>
              </div>
              <DialogBody>
              <ul className="devc-plan" aria-label={t("devContainer.rebuildDialog.whatRebuildDoes", "What Rebuild does")}>
                {planItems(t, dev, dev.workloads.some((w) => w.containers.some((c) => c.containerId)), noCache).map((item, i) => (
                  <li key={i} className="devc-plan-item" data-tone={item.tone}>
                    <item.icon size={16} aria-hidden="true" />
                    <span>{item.text}</span>
                  </li>
                ))}
              </ul>
              {info.config && (info.config.source.kind !== "image" || info.config.features.length > 0) && (
                <div className="devc-option">
                  <Checkbox className="checkbox" isSelected={noCache} onChange={setNoCache}>
                    {({ isSelected }) => (
                      <>
                        <span className="checkbox-box" aria-hidden="true">
                          {isSelected && <Check size={12} strokeWidth={3} />}
                        </span>
                        {t("devContainer.rebuildDialog.noCache", "Build without the cache")}
                      </>
                    )}
                  </Checkbox>
                  <p className="field-description">{t("devContainer.rebuildDialog.slowerButPicksUp", "Slower, but picks up a newer base image and newer versions of its features.")}</p>
                </div>
              )}
              {tools.isPending ? (
                <SkeletonRows rows={2} label={t("devContainer.rebuildDialog.checkingDevContainerCli", "Checking for the Dev Container CLI")} />
              ) : tools.error ? (
                <Banner tone="warn" icon={TriangleExclamationPoint} title={t("devContainer.rebuildDialog.quaysideCouldntCheckDev", "Quayside couldn't check for the Dev Container CLI")}>
                  {tools.error.message}
                </Banner>
              ) : (
                tools.data &&
                !canRebuild(tools.data) && (
                  <div className="devc-needs">
                    <p className="devc-needs-title">{tools.data.cli ? t("devContainer.rebuildDialog.rebuildCantReachEngine", "Rebuild can't reach the engine yet") : t("devContainer.rebuildDialog.rebuildNeedsDevContainer", "Rebuild needs the Dev Container CLI")}</p>
                    <ToolChecks tools={tools.data} label={t("devContainer.rebuildDialog.whatRebuildNeeds", "What Rebuild needs")} />
                  </div>
                )
              )}
              </DialogBody>
              <div className="dialog-actions">
                {tools.data && !canRebuild(tools.data) && (
                  <Button icon={RefreshCw} isPending={tools.isFetching} onPress={() => void tools.refetch()}>
                    {t("devContainer.rebuildDialog.checkAgain", "Check Again")}
                  </Button>
                )}
                <Button onPress={onClose}>{t("devContainer.rebuildDialog.cancel", "Cancel")}</Button>
                <Button variant="primary" icon={Hammer} isDisabled={!canRebuild(tools.data)} onPress={start}>
                  {t("devContainer.rebuildDialog.rebuild", "Rebuild")}
                </Button>
              </div>
            </div>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

function RebuildProgress({ dev, run, onRetry, onClose }: { dev: DevContainerApp; run: DevRun; onRetry: () => void; onClose: () => void }) {
  const t = useT();
  const { cancel } = useActivity();
  const actions = useDevActions();
  const [output, setOutput] = useState(false);
  const heading =
    run.status === "running" ? t("devContainer.rebuildProgress.rebuilding", "Rebuilding {{name}}", { name: dev.name }) : run.status === "succeeded" ? t("devContainer.rebuildProgress.rebuilt", "{{name}} is rebuilt", { name: dev.name }) : run.status === "cancelled" ? t("devContainer.rebuildProgress.rebuildCancelled", "Rebuild cancelled") : t("devContainer.rebuildProgress.didntRebuild", "{{name}} didn't rebuild", { name: dev.name });
  return (
    <div className="run-form">
      <div className="dialog-header tpl-dialog-head">
        <span className="fact-icon" aria-hidden="true">
          <Hammer size={16} />
        </span>
        <div>
          <Heading slot="title" className="dialog-title">
            {heading}
          </Heading>
          <p className="muted">
            {t("devContainer.rebuildProgress.fileOnEngine", "{{file}} on {{engine}}", { file: relativeTo(dev.devcontainer.folder, dev.devcontainer.configFile), engine: engineNames[run.engine] })}
          </p>
        </div>
      </div>
      <DialogBody>
      {run.status === "succeeded" && (
        <Banner tone="ok" icon={CircleCheck} title={t("devContainer.rebuildProgress.ready", "{{name}} is ready", { name: dev.name })} quiet>
          {t("devContainer.rebuildProgress.openVsCodeWork", "Open it in VS Code to work in it.")}
        </Banner>
      )}
      {run.status === "failed" && run.error && (
        <Banner tone="danger" icon={CircleX} title={run.error.message} quiet>
          {run.error.detail && <pre className="detail-block output tpl-error-detail">{run.error.detail}</pre>}
        </Banner>
      )}
      {run.status === "cancelled" && (
        <Banner tone="info" icon={Info} title={t("devContainer.rebuildProgress.cancelled", "Cancelled")} quiet>
          {t("devContainer.rebuildProgress.devContainerCliStopped", "The Dev Container CLI stopped. Rebuild again to finish.")}
        </Banner>
      )}
      <RunSteps run={run} />
      {run.log.length > 0 && (
        <div className="devc-output">
          <AriaButton className="btn btn-quiet btn-sm devc-output-toggle" aria-expanded={output} onPress={() => setOutput((o) => !o)}>
            {output ? t("devContainer.rebuildProgress.hideOutput", "Hide Output") : t("devContainer.rebuildProgress.showOutput", { one: "Show Output ({{count}} line)", other: "Show Output ({{count}} lines)" }, { count: run.log.length })}
          </AriaButton>
          {output && <OutputTail lines={run.log} />}
        </div>
      )}
      </DialogBody>
      <div className="dialog-actions">
        {run.status === "running" ? (
          <>
            <Button onPress={() => run.jobId && cancel(run.jobId)} isDisabled={!run.jobId}>
              {t("devContainer.rebuildProgress.cancel", "Cancel")}
            </Button>
            <Button variant="primary" onPress={onClose}>
              {t("devContainer.rebuildProgress.runBackground", "Run in Background")}
            </Button>
          </>
        ) : run.status === "succeeded" ? (
          <>
            <Button onPress={onClose}>{t("devContainer.rebuildProgress.done", "Done")}</Button>
            <Button
              variant="primary"
              icon={SquareCode}
              onPress={() => {
                onClose();
                void actions.openInVsCode(dev);
              }}
            >
              {t("devContainer.rebuildProgress.openVsCode", "Open in VS Code")}
            </Button>
          </>
        ) : (
          <>
            <Button onPress={onClose}>{t("devContainer.rebuildProgress.close", "Close")}</Button>
            <Button variant="primary" icon={Hammer} onPress={onRetry}>
              {t("devContainer.rebuildProgress.tryAgain", "Try Again")}
            </Button>
          </>
        )}
      </div>
    </div>
  );
}

/** The CLI's output, following its end while it grows. */
function OutputTail({ lines }: { lines: string[] }) {
  const t = useT();
  const ref = useRef<HTMLPreElement>(null);
  useEffect(() => {
    const el = ref.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [lines.length]);
  return (
    <pre ref={ref} className="detail-block devc-output-lines" tabIndex={0} aria-label={t("devContainer.outputTail.devContainerClisOutput", "The Dev Container CLI's output")}>
      {lines.join("\n")}
    </pre>
  );
}
