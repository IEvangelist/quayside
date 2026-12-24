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
import { useActivity } from "../lib/activity";
import { useActiveKind, useEngine } from "../lib/engine";
import { formatRelative } from "../lib/format";
import { highlight } from "../lib/highlight";
import { isRecord, readJson, writeJson } from "../lib/storage";
import { useAppActions } from "./Apps";
import { PageHeading } from "../components/PageHeading";
import { CloudNetworks } from "../components/CloudNetworks";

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

const TARGETS: { icon: LucideIcon; title: string; body: string; href: string }[] = [
  { icon: Container, title: "Docker Compose", body: "Any machine with Docker or Podman.", href: DOCS.compose },
  { icon: Ship, title: "Kubernetes", body: "The cluster your kubectl context points at.", href: DOCS.kubernetes },
  { icon: Cloud, title: "Azure Container Apps", body: "Serverless containers, provisioned for you.", href: DOCS.azure },
  { icon: Boxes, title: "Azure Kubernetes Service", body: "A managed cluster, set up end to end.", href: DOCS.azure },
  { icon: CloudUpload, title: "Azure App Service", body: "Web apps with slots and CI/CD.", href: DOCS.azure },
];

const isWindows = navigator.userAgent.includes("Windows");
const INSTALL = isWindows
  ? [
      { label: "PowerShell", command: "irm https://aspire.dev/install.ps1 | iex", lang: "powershell" },
      { label: "WinGet", command: "winget install Microsoft.Aspire", lang: "powershell" },
    ]
  : [
      { label: "Shell", command: "curl -sSL https://aspire.dev/install.sh | bash" },
      { label: "Homebrew", command: "brew install --cask microsoft/aspire/aspire" },
    ];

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

/** One line of code or a command, highlighted like the file previews, scrolling rather than wrapping. */
function Command({ label, command, lang = "shellscript" }: { label?: string; command: string; lang?: string }) {
  const html = useQuery({ queryKey: ["snippet", lang, command], queryFn: () => highlight(command, lang), staleTime: Infinity });
  return (
    <div className="deploy-cmd">
      {label && <span className="deploy-cmd-label">{label}</span>}
      {html.data ? (
        // Shiki escapes the code; the markup is its own spans.
        <span className="deploy-code mono" translate="no" dangerouslySetInnerHTML={{ __html: html.data }} />
      ) : (
        <code className="deploy-code mono" translate="no">
          {command}
        </code>
      )}
      <CopyButton value={command} label={`Copy ${command}`} />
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
  const status = { done: "Done", current: "Next", todo: "To do", warn: "Needs attention" }[state];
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
  const engine = useActiveKind();
  const { activeInfo } = useEngine();
  const { runTask, jobs, cancel } = useActivity();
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
  const title = apphost ? `Publish ${leaf(apphost)}` : "";
  const job = jobs.find((j) => j.kind === "task" && j.status === "running" && j.title === title);
  const publishing = !!job;

  const chooseApphost = async () => {
    const picked = await open({ directory: true, multiple: false, title: "Choose your AppHost folder" });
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
        try {
          const result = await api.aspirePublish(apphost, id, onOutput);
          remember({ apphost, published: { at: Date.now(), ...result } });
        } catch (e) {
          const error = e as EngineErrorPayload;
          if (error.code !== "cancelled") setFailure(error.message);
          throw e;
        }
      },
      { title: `Published ${leaf(apphost)}`, invalidate: [] },
    );
  };

  const composeState: StepState = published ? (published.compose ? "done" : "warn") : installed && apphost ? "current" : "todo";
  const publishState: StepState = failure ? "warn" : published?.compose ? "done" : published ? "todo" : installed && apphost ? "current" : "todo";
  const tail = job?.output.slice(-5) ?? [];

  return (
    <div className="page deploy-page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading>Deploy</PageHeading>
          <span className="page-meta">with Aspire</span>
        </div>
        <div className="header-actions">
          <Button variant="quiet" icon={BookOpen} onPress={() => void openUrl(DOCS.howItWorks)}>
            How Deployment Works
          </Button>
        </div>
      </header>

      <p className="deploy-lede">
        Quayside runs containers on this machine. Aspire describes your whole app in code and ships it to Docker Compose, Kubernetes or Azure. Publish your app here, run exactly what will
        ship on {activeInfo?.displayName ?? "your engine"}, then deploy it.
      </p>

      <div className="deploy-layout">
        <section className="deploy-card deploy-flow" aria-labelledby="deploy-flow">
          <h2 id="deploy-flow">Ship an app</h2>
          <ol className="flow">
            <Step n={1} state={cli.isPending ? "todo" : installed ? "done" : "current"} title="Get the Aspire CLI">
              {cli.isPending ? (
                <p className="flow-text">Checking…</p>
              ) : installed ? (
                <div className="flow-row">
                  <p className="flow-text">Version {cli.data?.version ?? "unknown"} is installed.</p>
                  <IconButton size="sm" icon={RefreshCw} label="Check again" isDisabled={cli.isFetching} onPress={() => void cli.refetch()} />
                </div>
              ) : (
                <>
                  <p className="flow-text">Install it with one command, then check again.</p>
                  {INSTALL.map((i) => (
                    <Command key={i.label} {...i} />
                  ))}
                  <div className="flow-actions">
                    <Button size="sm" icon={RefreshCw} isPending={cli.isFetching} onPress={() => void cli.refetch()}>
                      Check Again
                    </Button>
                    <DocLink href={DOCS.install}>Other ways to install</DocLink>
                  </div>
                </>
              )}
            </Step>

            <Step n={2} state={apphost ? "done" : installed ? "current" : "todo"} title="Choose your AppHost">
              {apphost ? (
                <div className="flow-row">
                  <code className="mono flow-path" title={apphost} translate="no">
                    {apphost}
                  </code>
                  <Button size="sm" variant="quiet" onPress={() => void chooseApphost()}>
                    Change…
                  </Button>
                </div>
              ) : (
                <>
                  <p className="flow-text">
                    The folder with your AppHost: <code className="mono">apphost.cs</code>, <code className="mono">apphost.mts</code>, <code className="mono">apphost.go</code> or an AppHost project. Aspire looks inside it.
                  </p>
                  <div className="flow-actions">
                    <Button size="sm" variant={installed ? "primary" : "default"} icon={FolderOpen} onPress={() => void chooseApphost()}>
                      Choose Folder…
                    </Button>
                    <DocLink href={DOCS.firstDeploy}>New to Aspire? Start here</DocLink>
                  </div>
                </>
              )}
            </Step>

            <Step n={3} state={composeState} title="Add a Docker Compose environment">
              <p className="flow-text">
                {composeState === "warn"
                  ? "The last publish didn't produce a Compose file. Add the integration and one line to your AppHost, then publish again."
                  : "Publishing then writes a Compose file Quayside can run. Add the integration, then one line to your AppHost."}
              </p>
              <Command command="aspire add docker" />
              <div className="flow-code">
                <Segmented<AppHostLanguage>
                  label="AppHost language"
                  value={language}
                  onChange={setLanguage}
                  options={[
                    { id: "csharp", label: "C#" },
                    { id: "typescript", label: "TypeScript" },
                    { id: "go", label: "Go" },
                  ]}
                />
                <Command command={COMPOSE_CODE[language]} lang={language} />
              </div>
              <DocLink href={DOCS.dockerIntegration}>Docker Compose integration</DocLink>
            </Step>

            <Step n={4} state={publishState} title="Publish and run it here">
              {publishing ? (
                <>
                  <p className="flow-text flow-busy">
                    <LoaderCircle className="lamp-spin" size={14} aria-hidden="true" /> Publishing {leaf(apphost!)}… this builds and starts the AppHost once.
                  </p>
                  {tail.length > 0 && (
                    <pre className="flow-log mono" aria-live="polite">
                      {tail.join("\n")}
                    </pre>
                  )}
                  <div className="flow-actions">
                    <Button size="sm" onPress={() => job && cancel(job.id)}>
                      Cancel
                    </Button>
                  </div>
                </>
              ) : failure ? (
                <>
                  <p className="flow-text flow-error">{failure}</p>
                  <div className="flow-actions">
                    <Button size="sm" variant="primary" icon={Upload} onPress={publish}>
                      Try Again
                    </Button>
                  </div>
                </>
              ) : published ? (
                <>
                  <p className="flow-text">
                    Published {formatRelative(published.at / 1000)} to{" "}
                    <code className="mono" title={published.output} translate="no">
                      {leaf(published.output)}
                    </code>
                    .{" "}
                    {published.compose
                      ? `Run it on ${activeInfo?.displayName ?? "your engine"} to check it before it ships. Fill in any parameters in its .env first.`
                      : "There's no Compose file in it yet; see step 3."}
                  </p>
                  <div className="flow-actions">
                    {published.compose && (
                      <Button size="sm" variant="primary" icon={Play} onPress={() => void apps.openFile(published.compose!)}>
                        Run in Apps
                      </Button>
                    )}
                    <Button size="sm" icon={Upload} onPress={publish}>
                      Publish Again
                    </Button>
                    <Button size="sm" variant="quiet" icon={FolderOpen} onPress={() => void revealItemInDir(published.compose ?? published.output)}>
                      Show Files
                    </Button>
                  </div>
                </>
              ) : (
                <>
                  <p className="flow-text">
                    Quayside runs <code className="mono">aspire publish</code>, then opens the Compose file it writes as an app, so you can start it here before it ships.
                  </p>
                  <div className="flow-actions">
                    <Button size="sm" variant={installed && apphost ? "primary" : "default"} icon={Upload} isDisabled={!installed || !apphost} onPress={publish}>
                      Publish
                    </Button>
                  </div>
                </>
              )}
            </Step>

            <Step n={5} state="todo" title="Deploy it">
              <p className="flow-text">From your AppHost folder, ship to every target your AppHost declares.</p>
              <Command command="aspire deploy" />
              <DocLink href={DOCS.deployCommand}>aspire deploy reference</DocLink>
            </Step>
          </ol>
        </section>

        <aside className="deploy-aside" aria-label="Deployment targets and notes">
          <section className="deploy-card" aria-labelledby="deploy-targets">
            <h2 id="deploy-targets">Where Aspire deploys</h2>
            <ul className="deploy-targets">
              {TARGETS.map((t) => (
                <li key={t.title}>
                  <Link className="deploy-target" onPress={() => void openUrl(t.href)}>
                    <span className="deploy-target-icon" aria-hidden="true">
                      <t.icon size={16} />
                    </span>
                    <span className="deploy-target-text">
                      <span className="deploy-target-name">{t.title}</span>
                      <span className="deploy-target-desc">{t.body}</span>
                    </span>
                    <ExternalLink size={12} className="deploy-target-go" aria-hidden="true" />
                  </Link>
                </li>
              ))}
            </ul>
          </section>

          <section className="deploy-card deploy-note" aria-labelledby="deploy-note">
            <h2 id="deploy-note">
              <Info size={16} aria-hidden="true" /> Good to know
            </h2>
            <p>
              <code className="mono">aspire deploy</code> to Docker Compose needs Docker or Podman; it doesn't support WSL Containers. Quayside's Apps runs the published Compose file on any
              engine, including WSL Containers.
            </p>
            <p className="subtle">
              <Rocket size={12} aria-hidden="true" /> Aspire is free and open source.{" "}
              <Link className="cell-link" onPress={() => void openUrl(DOCS.home)}>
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
