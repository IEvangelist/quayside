import { useQuery } from "@tanstack/react-query";
import { open } from "@tauri-apps/plugin-dialog";
import { openUrl, revealItemInDir } from "@tauri-apps/plugin-opener";
import {
  BookOpen,
  Boxes,
  Check,
  Cloud,
  CloudUpload,
  Container,
  ExternalLink,
  FolderOpen,
  Info,
  LoaderCircle,
  Play,
  RefreshCw,
  Rocket,
  Ship,
  TriangleExclamationPoint,
  Upload,
  type LucideIcon,
} from "lucide-react";
import { useState, type ReactNode } from "react";
import { Link } from "react-aria-components";
import { CopyButton } from "../components/DetailLayout";
import { Button, IconButton, Segmented } from "../components/ui";
import { api, type EngineErrorPayload } from "../lib/api";
import { useActivity, useJobs } from "../lib/activity";
import { useActiveKind, useEngine } from "../lib/engine";
import { formatRelative } from "../lib/format";
import { highlight } from "../lib/highlight";
import { T, useT, type Translate } from "../lib/i18n";
import { isRecord, readJson, writeJson } from "../lib/storage";
import { useAppActions } from "./Apps";
import { PageHeading } from "../components/PageHeading";
import { CloudNetworks } from "../components/CloudNetworks";
import { DocsButton } from "../components/DocsButton";

const DOCS = {
  home: "https://aspire.dev",
  firstDeploy: "https://aspire.dev/get-started/deploy-first-app/",
  howItWorks: "https://aspire.dev/deployment/deploy-with-aspire/",
  install: "https://aspire.dev/get-started/install-cli/",
  compose: "https://aspire.dev/deployment/docker-compose/",
  dockerIntegration: "https://aspire.dev/integrations/compute/docker/",
  kubernetes: "https://aspire.dev/deployment/kubernetes/",
  azure: "https://aspire.dev/deployment/azure/",
  deployCommand: "https://aspire.dev/reference/cli/commands/aspire-deploy/",
};

/** Where Aspire deploys: each product by its name, and what it is. */
const targets = (t: Translate): { icon: LucideIcon; title: string; body: string; href: string }[] => [
  // i18n-ignore-start: product names
  { icon: Container, title: "Docker Compose", body: t("deploy.targets.compose", "Any machine with Docker or Podman."), href: DOCS.compose },
  { icon: Ship, title: "Kubernetes", body: t("deploy.targets.kubernetes", "The cluster your kubectl context points at."), href: DOCS.kubernetes },
  { icon: Cloud, title: "Azure Container Apps", body: t("deploy.targets.containerApps", "Serverless containers, provisioned for you."), href: DOCS.azure },
  { icon: Boxes, title: "Azure Kubernetes Service", body: t("deploy.targets.kubernetesService", "A managed cluster, set up end to end."), href: DOCS.azure },
  { icon: CloudUpload, title: "Azure App Service", body: t("deploy.targets.appService", "Web apps with slots and CI/CD."), href: DOCS.azure },
  // i18n-ignore-end
];

// i18n-ignore: a user agent token
const isWindows = navigator.userAgent.includes("Windows");
// Tools by their names, and their commands.
// i18n-ignore-start
const INSTALL = isWindows
  ? [
      { label: "PowerShell", command: "irm https://aspire.dev/install.ps1 | iex", lang: "powershell" },
      { label: "WinGet", command: "winget install Microsoft.Aspire", lang: "powershell" },
    ]
  : [
      { label: "Shell", command: "curl -sSL https://aspire.dev/install.sh | bash" },
      { label: "Homebrew", command: "brew install --cask microsoft/aspire/aspire" },
    ];
// i18n-ignore-end

type AppHostLanguage = "csharp" | "typescript" | "go";

const COMPOSE_CODE: Record<AppHostLanguage, string> = {
  csharp: 'builder.AddDockerComposeEnvironment("compose");',
  typescript: 'builder.addDockerComposeEnvironment("compose");',
  go: 'builder.AddDockerComposeEnvironment("compose")',
};

/** What this page remembers between visits: the AppHost and how its last publish went. */
interface DeployMemory {
  apphost?: string;
  published?: { at: number; output: string; compose: string | null };
}

const KEY = "quayside.deploy.v1";
const load = (): DeployMemory => {
  const saved = readJson<Record<string, unknown>>(KEY, {});
  const published = saved.published;
  return {
    apphost: typeof saved.apphost === "string" ? saved.apphost : undefined,
    published:
      isRecord(published) && typeof published.at === "number" && typeof published.output === "string"
        ? { at: published.at, output: published.output, compose: typeof published.compose === "string" ? published.compose : null }
        : undefined,
  };
};

const leaf = (path: string) => path.split(/[\\/]/).filter(Boolean).at(-1) ?? path;

/** The publish job running, by its id: its title follows the language, so it can't be the key. */
let publishJob: string | null = null;

/** One line of code or a command, highlighted like the file previews, scrolling rather than wrapping. */
function Command({ label, command, lang = "shellscript" }: { label?: string; command: string; lang?: string }) {
  const t = useT();
  const html = useQuery({ queryKey: ["snippet", lang, command], queryFn: () => highlight(command, lang), staleTime: Infinity });
  return (
    <div className="deploy-cmd">
      {label && <span className="deploy-cmd-label">{label}</span>}
      {html.data ? (
        // Shiki escapes the code; the markup is its own spans. The scroller takes focus, so keys scroll a long command.
        <span className="deploy-code mono" translate="no" tabIndex={0} dangerouslySetInnerHTML={{ __html: html.data }} />
      ) : (
        <code className="deploy-code mono" translate="no" tabIndex={0}>
          {command}
        </code>
      )}
      <CopyButton value={command} label={t("deploy.command.copy", "Copy {{command}}", { command })} />
    </div>
  );
}

function DocLink({ href, children }: { href: string; children: ReactNode }) {
  return (
    <Link className="cell-link deploy-link" onPress={() => void openUrl(href)}>
      {children}
      <ExternalLink size={12} aria-hidden="true" />
    </Link>
  );
}

type StepState = "done" | "current" | "todo" | "warn";

function Step({ n, state, title, children }: { n: number; state: StepState; title: string; children: ReactNode }) {
  const t = useT();
  const status = { done: t("deploy.step.done", "Done"), current: t("deploy.step.next", "Next"), todo: t("deploy.step.todo", "To do"), warn: t("deploy.step.needsAttention", "Needs attention") }[state];
  return (
    <li className="flow-step" data-state={state}>
      <span className="flow-marker" aria-hidden="true">
        {state === "done" ? <Check size={14} strokeWidth={3} /> : state === "warn" ? <TriangleExclamationPoint size={14} strokeWidth={2.5} /> : n}
      </span>
      <div className="flow-body">
        <h3 className="flow-title">
          {title} <span className="visually-hidden">({status})</span>
        </h3>
        {children}
      </div>
    </li>
  );
}

/**
 * Quayside runs containers on this machine; shipping them is Aspire's job. This page walks through
 * publishing an Aspire AppHost, runs the Compose file it produces as a Quayside app so you can check
 * exactly what will ship, then hands off to `aspire deploy`.
 */
export function DeployPage() {
  const t = useT();
  const engine = useActiveKind();
  const { activeInfo } = useEngine();
  const { runTask, cancel } = useActivity();
  const apps = useAppActions();
  const cli = useQuery({ queryKey: ["aspire-cli"], queryFn: api.aspireInfo, staleTime: 60_000 });
  const installed = !!cli.data?.path;
  const [memory, setMemory] = useState<DeployMemory>(load);
  const [language, setLanguage] = useState<AppHostLanguage>("csharp");
  const [failure, setFailure] = useState<string | null>(null);

  const remember = (next: DeployMemory) => {
    setMemory(next);
    writeJson(KEY, next);
  };

  const apphost = memory.apphost;
  const published = memory.published;
  const title = apphost ? t("deploy.publishTask", "Publish {{apphost}}", { apphost: leaf(apphost) }) : "";
  const job = useJobs((jobs) => jobs.find((j) => j.kind === "task" && j.status === "running" && j.id === publishJob));
  const publishing = !!job;

  const chooseApphost = async () => {
    const picked = await open({ directory: true, multiple: false, title: t("deploy.chooseApphostFolder", "Choose your AppHost folder") });
    if (typeof picked === "string") {
      setFailure(null);
      remember({ apphost: picked });
    }
  };

  const publish = () => {
    if (!apphost) return;
    setFailure(null);
    runTask(
      engine,
      title,
      async (id, onOutput) => {
        publishJob = id;
        try {
          const result = await api.aspirePublish(apphost, id, onOutput);
          remember({ apphost, published: { at: Date.now(), ...result } });
        } catch (e) {
          const error = e as EngineErrorPayload;
          if (error.code !== "cancelled") setFailure(error.message);
          throw e;
        }
      },
      { title: t("deploy.publishedTask", "Published {{apphost}}", { apphost: leaf(apphost) }), invalidate: [] },
    );
  };

  const composeState: StepState = published ? (published.compose ? "done" : "warn") : installed && apphost ? "current" : "todo";
  const publishState: StepState = failure ? "warn" : published?.compose ? "done" : published ? "todo" : installed && apphost ? "current" : "todo";
  const tail = job?.output.slice(-5) ?? [];

  return (
    <div className="page deploy-page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading icon="deploy">{t("deploy.title", "Deploy")}</PageHeading>
          <span className="page-meta">{t("deploy.withAspire", "with Aspire")}</span>
        </div>
        <div className="header-actions">
          <DocsButton />
          <Button variant="quiet" icon={BookOpen} onPress={() => void openUrl(DOCS.howItWorks)}>
            {t("deploy.howDeploymentWorks", "How Deployment Works")}
          </Button>
        </div>
      </header>

      <p className="deploy-lede">
        {activeInfo
          ? t("deploy.lede", "Quayside runs containers on this machine. Aspire describes your whole app in code and ships it to Docker Compose, Kubernetes or Azure. Publish your app here, run exactly what will ship on {{engine}}, then deploy it.", { engine: activeInfo.displayName })
          : t("deploy.ledeNoEngine", "Quayside runs containers on this machine. Aspire describes your whole app in code and ships it to Docker Compose, Kubernetes or Azure. Publish your app here, run exactly what will ship on your engine, then deploy it.")}
      </p>

      <div className="deploy-layout">
        <section className="deploy-card deploy-flow" aria-labelledby="deploy-flow">
          <h2 id="deploy-flow">{t("deploy.shipApp", "Ship an app")}</h2>
          <ol className="flow">
            <Step n={1} state={cli.isPending ? "todo" : installed ? "done" : "current"} title={t("deploy.getAspireCli", "Get the Aspire CLI")}>
              {cli.isPending ? (
                <p className="flow-text">{t("deploy.checking", "Checking…")}</p>
              ) : installed ? (
                <div className="flow-row">
                  <p className="flow-text">{t("deploy.versionInstalled", "Version {{version}} is installed.", { version: cli.data?.version ?? t("deploy.versionUnknown", "unknown") })}</p>
                  <IconButton size="sm" icon={RefreshCw} label={t("deploy.checkAgain", "Check again")} isDisabled={cli.isFetching} onPress={() => void cli.refetch()} />
                </div>
              ) : (
                <>
                  <p className="flow-text">{t("deploy.installOneCommandCheck", "Install it with one command, then check again.")}</p>
                  {INSTALL.map((i) => (
                    <Command key={i.label} {...i} />
                  ))}
                  <div className="flow-actions">
                    <Button size="sm" icon={RefreshCw} isPending={cli.isFetching} onPress={() => void cli.refetch()}>
                      {t("deploy.checkAgainButton", "Check Again")}
                    </Button>
                    <DocLink href={DOCS.install}>{t("deploy.otherWaysInstall", "Other ways to install")}</DocLink>
                  </div>
                </>
              )}
            </Step>

            <Step n={2} state={apphost ? "done" : installed ? "current" : "todo"} title={t("deploy.chooseApphost", "Choose your AppHost")}>
              {apphost ? (
                <div className="flow-row">
                  <code className="mono flow-path" title={apphost} translate="no">
                    {apphost}
                  </code>
                  <Button size="sm" variant="quiet" onPress={() => void chooseApphost()}>
                    {t("deploy.change", "Change…")}
                  </Button>
                </div>
              ) : (
                <>
                  <p className="flow-text">
                    <T
                      id="deploy.apphostFolder"
                      message="The folder with your AppHost: {{cs}}, {{mts}}, {{go}} or an AppHost project. Aspire looks inside it."
                      values={{
                        // i18n-ignore-start: file names
                        cs: <code className="mono">apphost.cs</code>,
                        mts: <code className="mono">apphost.mts</code>,
                        go: <code className="mono">apphost.go</code>,
                        // i18n-ignore-end
                      }}
                    />
                  </p>
                  <div className="flow-actions">
                    <Button size="sm" variant={installed ? "primary" : "default"} icon={FolderOpen} onPress={() => void chooseApphost()}>
                      {t("deploy.chooseFolder", "Choose Folder…")}
                    </Button>
                    <DocLink href={DOCS.firstDeploy}>{t("deploy.newAspireStartHere", "New to Aspire? Start here")}</DocLink>
                  </div>
                </>
              )}
            </Step>

            <Step n={3} state={composeState} title={t("deploy.addDockerComposeEnvironment", "Add a Docker Compose environment")}>
              <p className="flow-text">
                {composeState === "warn"
                  ? t("deploy.lastPublishDidntProduce", "The last publish didn't produce a Compose file. Add the integration and one line to your AppHost, then publish again.")
                  : t("deploy.publishingWritesComposeFile", "Publishing then writes a Compose file Quayside can run. Add the integration, then one line to your AppHost.")}
              </p>
              {/* i18n-ignore: a command */}
              <Command command="aspire add docker" />
              <div className="flow-code">
                <Segmented<AppHostLanguage>
                  label={t("deploy.apphostLanguage", "AppHost language")}
                  value={language}
                  onChange={setLanguage}
                  options={[
                    // i18n-ignore-start: languages by their names
                    { id: "csharp", label: "C#" },
                    { id: "typescript", label: "TypeScript" },
                    { id: "go", label: "Go" },
                    // i18n-ignore-end
                  ]}
                />
                <Command command={COMPOSE_CODE[language]} lang={language} />
              </div>
              <DocLink href={DOCS.dockerIntegration}>{t("deploy.dockerComposeIntegration", "Docker Compose integration")}</DocLink>
            </Step>

            <Step n={4} state={publishState} title={t("deploy.publishRunHere", "Publish and run it here")}>
              {publishing ? (
                <>
                  <p className="flow-text flow-busy">
                    <LoaderCircle className="lamp-spin" size={14} aria-hidden="true" /> {t("deploy.publishing", "Publishing {{apphost}}… this builds and starts the AppHost once.", { apphost: leaf(apphost!) })}
                  </p>
                  {tail.length > 0 && (
                    <pre className="flow-log mono" aria-live="polite">
                      {tail.join("\n")}
                    </pre>
                  )}
                  <div className="flow-actions">
                    <Button size="sm" onPress={() => job && cancel(job.id)}>
                      {t("deploy.cancel", "Cancel")}
                    </Button>
                  </div>
                </>
              ) : failure ? (
                <>
                  <p className="flow-text flow-error">{failure}</p>
                  <div className="flow-actions">
                    <Button size="sm" variant="primary" icon={Upload} onPress={publish}>
                      {t("deploy.tryAgain", "Try Again")}
                    </Button>
                  </div>
                </>
              ) : published ? (
                <>
                  <p className="flow-text">
                    <T
                      id="deploy.publishedTo"
                      message="Published {{when}} to {{folder}}."
                      values={{
                        when: formatRelative(published.at / 1000),
                        folder: (
                          <code className="mono" title={published.output} translate="no">
                            {leaf(published.output)}
                          </code>
                        ),
                      }}
                    />{" "}
                    {!published.compose
                      ? t("deploy.noComposeFile", "There's no Compose file in it yet; see step 3.")
                      : activeInfo
                        ? t("deploy.runOnEngine", "Run it on {{engine}} to check it before it ships. Fill in any parameters in its .env first.", { engine: activeInfo.displayName })
                        : t("deploy.runOnYourEngine", "Run it on your engine to check it before it ships. Fill in any parameters in its .env first.")}
                  </p>
                  <div className="flow-actions">
                    {published.compose && (
                      <Button size="sm" variant="primary" icon={Play} onPress={() => void apps.openFile(published.compose!)}>
                        {t("deploy.runApps", "Run in Apps")}
                      </Button>
                    )}
                    <Button size="sm" icon={Upload} onPress={publish}>
                      {t("deploy.publishAgain", "Publish Again")}
                    </Button>
                    <Button size="sm" variant="quiet" icon={FolderOpen} onPress={() => void revealItemInDir(published.compose ?? published.output)}>
                      {t("deploy.showFiles", "Show Files")}
                    </Button>
                  </div>
                </>
              ) : (
                <>
                  <p className="flow-text">
                    <T
                      id="deploy.publishHow"
                      message="Quayside runs {{command}}, then opens the Compose file it writes as an app, so you can start it here before it ships."
                      values={{
                        // i18n-ignore: a command
                        command: <code className="mono">aspire publish</code>,
                      }}
                    />
                  </p>
                  <div className="flow-actions">
                    <Button size="sm" variant={installed && apphost ? "primary" : "default"} icon={Upload} isDisabled={!installed || !apphost} onPress={publish}>
                      {t("deploy.publishButton", "Publish")}
                    </Button>
                  </div>
                </>
              )}
            </Step>

            <Step n={5} state="todo" title={t("deploy.deployIt", "Deploy it")}>
              <p className="flow-text">{t("deploy.apphostFolderShipEvery", "From your AppHost folder, ship to every target your AppHost declares.")}</p>
              {/* i18n-ignore: a command */}
              <Command command="aspire deploy" />
              {/* i18n-ignore: a command */}
              <DocLink href={DOCS.deployCommand}>{t("deploy.commandReference", "{{command}} reference", { command: "aspire deploy" })}</DocLink>
            </Step>
          </ol>
        </section>

        <aside className="deploy-aside" aria-label={t("deploy.deploymentTargetsNotes", "Deployment targets and notes")}>
          <section className="deploy-card" aria-labelledby="deploy-targets">
            <h2 id="deploy-targets">{t("deploy.whereAspireDeploys", "Where Aspire deploys")}</h2>
            <ul className="deploy-targets">
              {targets(t).map((target) => (
                <li key={target.title}>
                  <Link className="deploy-target" onPress={() => void openUrl(target.href)}>
                    <span className="deploy-target-icon" aria-hidden="true">
                      <target.icon size={16} />
                    </span>
                    <span className="deploy-target-text">
                      <span className="deploy-target-name">{target.title}</span>
                      <span className="deploy-target-desc">{target.body}</span>
                    </span>
                    <ExternalLink size={12} className="deploy-target-go" aria-hidden="true" />
                  </Link>
                </li>
              ))}
            </ul>
          </section>

          <section className="deploy-card deploy-note" aria-labelledby="deploy-note">
            <h2 id="deploy-note">
              <Info size={16} aria-hidden="true" /> {t("deploy.goodToKnow", "Good to know")}
            </h2>
            <p>
              <T
                id="deploy.composeNeedsDocker"
                message="{{command}} to Docker Compose needs Docker or Podman; it doesn't support WSL Containers. Quayside's Apps runs the published Compose file on any engine, including WSL Containers."
                values={{
                  // i18n-ignore: a command
                  command: <code className="mono">aspire deploy</code>,
                }}
              />
            </p>
            <p className="subtle">
              <Rocket size={12} aria-hidden="true" /> {t("deploy.aspireFreeOpenSource", "Aspire is free and open source.")}{" "}
              <Link className="cell-link" onPress={() => void openUrl(DOCS.home)}>
                {/* i18n-ignore: a web address */}
                aspire.dev
              </Link>
            </p>
          </section>
        </aside>
      </div>

      <CloudNetworks />
    </div>
  );
}
