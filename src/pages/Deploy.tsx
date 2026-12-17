import { useQuery } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import { ArrowRight, BookOpen, Boxes, Cloud, CloudUpload, Container, ExternalLink, RefreshCw, Rocket, Ship, Workflow } from "lucide-react";
import { Link } from "react-aria-components";
import { CopyButton } from "../components/DetailLayout";
import { Lamp } from "../components/status";
import { Button, IconButton } from "../components/ui";
import { api } from "../lib/api";
import { useEngine } from "../lib/engine";

const DOCS = {
  home: "https://aspire.dev",
  firstDeploy: "https://aspire.dev/get-started/deploy-first-app/",
  howItWorks: "https://aspire.dev/deployment/deploy-with-aspire/",
  install: "https://aspire.dev/get-started/install-cli/",
  compose: "https://aspire.dev/deployment/docker-compose/",
  kubernetes: "https://aspire.dev/deployment/kubernetes/",
  azure: "https://aspire.dev/deployment/azure/",
  deployCommand: "https://aspire.dev/reference/cli/commands/aspire-deploy/",
  publishCommand: "https://aspire.dev/reference/cli/commands/aspire-publish/",
};

const TARGETS = [
  { icon: Container, title: "Docker Compose", body: "A compose file for any machine with Docker or Podman, or open it in Berth's Apps.", href: DOCS.compose },
  { icon: Ship, title: "Kubernetes", body: "Any cluster your current kubectl context points at.", href: DOCS.kubernetes },
  { icon: Cloud, title: "Azure Container Apps", body: "Serverless containers with revisions, scaling and ingress, provisioned for you.", href: DOCS.azure },
  { icon: Boxes, title: "Azure Kubernetes Service", body: "A managed cluster, registry, identity and ingress, set up end to end.", href: DOCS.azure },
  { icon: CloudUpload, title: "Azure App Service", body: "Web apps on App Service plans, with slots and CI/CD.", href: DOCS.azure },
];

const isWindows = navigator.userAgent.includes("Windows");
const INSTALL = isWindows
  ? [
      { label: "PowerShell", command: "irm https://aspire.dev/install.ps1 | iex" },
      { label: "WinGet", command: "winget install Microsoft.Aspire" },
    ]
  : [
      { label: "Shell", command: "curl -sSL https://aspire.dev/install.sh | bash" },
      { label: "Homebrew", command: "brew install --cask microsoft/aspire/aspire" },
    ];

function Command({ label, command }: { label?: string; command: string }) {
  return (
    <div className="deploy-cmd">
      {label && <span className="deploy-cmd-label">{label}</span>}
      <code className="mono" translate="no">
        {command}
      </code>
      <CopyButton value={command} label={`Copy ${command}`} />
    </div>
  );
}

function DocLink({ href, children }: { href: string; children: React.ReactNode }) {
  return (
    <Link className="cell-link deploy-link" onPress={() => void openUrl(href)}>
      {children}
      <ExternalLink size={12} aria-hidden="true" />
    </Link>
  );
}

/**
 * Berth runs containers on this machine; shipping them is Aspire's job. This page explains that
 * handoff, checks for the Aspire CLI, and sends people to aspire.dev.
 */
export function DeployPage() {
  const { activeInfo } = useEngine();
  const cli = useQuery({ queryKey: ["aspire-cli"], queryFn: api.aspireInfo, staleTime: 60_000 });
  const installed = !!cli.data?.path;

  return (
    <div className="page deploy-page">
      <section className="deploy-hero" aria-labelledby="deploy-title">
        <span className="deploy-hero-icon" aria-hidden="true">
          <Rocket size={28} />
        </span>
        <div className="deploy-hero-copy">
          <h1 id="deploy-title">Deploy with Aspire</h1>
          <p className="deploy-lede">
            Berth runs your containers on this machine. To ship them, Aspire describes your whole app in code (services, containers, databases and how they connect) and deploys it to
            Docker Compose, Kubernetes or Azure with one command.
          </p>
          <div className="deploy-hero-actions">
            <Button variant="primary" icon={ExternalLink} onPress={() => void openUrl(DOCS.firstDeploy)}>
              Deploy Your First App
            </Button>
            <Button icon={BookOpen} onPress={() => void openUrl(DOCS.howItWorks)}>
              How Deployment Works
            </Button>
          </div>
        </div>
      </section>

      <section className="deploy-card" aria-labelledby="deploy-cli">
        <div className="deploy-card-head">
          <h2 id="deploy-cli">Aspire CLI</h2>
          {cli.isPending ? (
            <span className="subtle">Checking…</span>
          ) : installed ? (
            <Lamp spec={{ tone: "ok", label: cli.data?.version ? `Version ${cli.data.version}` : "Installed", icon: Rocket }} />
          ) : (
            <Lamp spec={{ tone: "idle", label: "Not installed", icon: Rocket }} />
          )}
          <span className="toolbar-spacer" />
          <IconButton size="sm" icon={RefreshCw} label="Check again" isDisabled={cli.isFetching} onPress={() => void cli.refetch()} />
        </div>
        {installed ? (
          <>
            <p className="muted">From your app's folder, deploy to every target your AppHost declares, or publish the artifacts for another tool to apply.</p>
            <Command command="aspire deploy" />
            <Command command="aspire publish" />
            <p className="deploy-foot">
              <DocLink href={DOCS.deployCommand}>aspire deploy reference</DocLink>
              <DocLink href={DOCS.publishCommand}>aspire publish reference</DocLink>
            </p>
          </>
        ) : (
          <>
            <p className="muted">Install it with one command, then check again.</p>
            {INSTALL.map((i) => (
              <Command key={i.label} {...i} />
            ))}
            <p className="deploy-foot">
              <DocLink href={DOCS.install}>Other ways to install, including npm and the .NET tool</DocLink>
            </p>
          </>
        )}
      </section>

      <section aria-labelledby="deploy-targets">
        <h2 id="deploy-targets" className="stencil explore-heading">
          Where Aspire deploys
        </h2>
        <div className="deploy-targets">
          {TARGETS.map((t) => (
            <Link key={t.title} className="repo-card deploy-target" onPress={() => void openUrl(t.href)}>
              <span className="deploy-target-icon" aria-hidden="true">
                <t.icon size={18} />
              </span>
              <span className="repo-card-name">{t.title}</span>
              <span className="repo-card-desc">{t.body}</span>
            </Link>
          ))}
        </div>
      </section>

      <section className="deploy-card deploy-loop" aria-labelledby="deploy-local">
        <h2 id="deploy-local">
          <Workflow size={16} aria-hidden="true" /> Try a deployment locally first
        </h2>
        <ol className="deploy-steps">
          <li>
            <span className="deploy-step-n" aria-hidden="true">
              1
            </span>
            <span>
              Add a Docker Compose environment to your AppHost, then run <code className="mono">aspire publish</code>.
            </span>
          </li>
          <li>
            <span className="deploy-step-n" aria-hidden="true">
              2
            </span>
            <span>
              Open the generated <code className="mono">docker-compose.yaml</code> in{" "}
              <Link className="cell-link" href="/apps">
                Apps
              </Link>
              .
            </span>
          </li>
          <li>
            <span className="deploy-step-n" aria-hidden="true">
              3
            </span>
            <span>Start it on {activeInfo?.displayName ?? "your engine"} and check it before it ships.</span>
          </li>
        </ol>
        <Link className="cell-link deploy-link" onPress={() => void openUrl(DOCS.compose)}>
          Publish to Docker Compose <ArrowRight size={12} aria-hidden="true" />
        </Link>
      </section>

      <p className="deploy-credit subtle">
        Aspire is free and open source.{" "}
        <Link className="cell-link" onPress={() => void openUrl(DOCS.home)}>
          aspire.dev
        </Link>
      </p>
    </div>
  );
}
