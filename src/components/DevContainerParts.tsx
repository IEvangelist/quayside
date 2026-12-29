import { useNavigate } from "react-router";
import { Ban, Circle, CircleCheck, CircleDashed, CircleX, FolderCode, LoaderCircle, Settings2, TriangleExclamationPoint } from "lucide-react";
import type { ReactNode } from "react";
import { CopyButton } from "./DetailLayout";
import { Lamp, type LampSpec } from "./status";
import { Button } from "./ui";
import { formatProbeTime } from "../lib/netdiag";
import { shownStatus, type DevRun, type DevTools, type RunStep } from "../lib/devcontainers";
import { t, useT, type Translate } from "../lib/i18n";

/** Where an app comes from, beside its name, as the Kubernetes and Aspire chips are. */
export function DevChip() {
  const t = useT();
  return (
    <span className="app-origin" title={t("devContainerParts.chip.title", "A dev container, from a devcontainer.json")}>
      <FolderCode size={11} aria-hidden="true" /> {t("devContainerParts.chip.label", "Dev Container")}
    </span>
  );
}

const stepLamps = (t: Translate): Record<RunStep["status"] | "cancelled", LampSpec> => ({
  waiting: { tone: "idle", label: t("devContainerParts.stepStatus.waiting", "Waiting"), icon: Circle },
  running: { tone: "info", label: t("devContainerParts.stepStatus.running", "Running"), icon: LoaderCircle, spin: true },
  done: { tone: "ok", label: t("devContainerParts.stepStatus.done", "Done"), icon: CircleCheck },
  failed: { tone: "danger", label: t("devContainerParts.stepStatus.failed", "Failed"), icon: CircleX },
  skipped: { tone: "idle", label: t("devContainerParts.stepStatus.skipped", "Skipped"), icon: CircleDashed },
  cancelled: { tone: "idle", label: t("devContainerParts.stepStatus.cancelled", "Cancelled"), icon: Ban },
});

/** A Rebuild's steps as they happen: a lamp, the step, what came of it and how long it took. */
export function RunSteps({ run }: { run: DevRun }) {
  const t = useT();
  const running = run.status === "running";
  const current = run.steps.find((s) => s.status === "running");
  if (run.steps.length === 0) {
    return (
      <div className="tpl-steps-wait">
        {running && <LoaderCircle className="lamp-spin" size={14} aria-hidden="true" />}
        <span>{running ? t("devContainerParts.steps.starting", "Starting the Dev Container CLI…") : t("devContainerParts.steps.stoppedEarly", "It stopped before its first step.")}</span>
      </div>
    );
  }
  const lamps = stepLamps(t);
  return (
    <div className="tpl-steps">
      <p className="visually-hidden" role="status">
        {running && current ? `${current.title}…` : ""}
      </p>
      <ol className="steps" aria-label={t("devContainerParts.steps.label", "Steps rebuilding {{name}}", { name: run.name })} aria-busy={running || undefined}>
        {run.steps.map((s, i) => {
          const status = shownStatus(s, run);
          return (
            <li key={s.id} className="step trace-step" data-status={status === "failed" ? "fail" : status === "waiting" ? "pending" : status}>
              <div className="step-row">
                <Lamp spec={lamps[status]} hideLabel />
                <span className="step-index num">{i + 1}</span>
                <span className="trace-step-text">
                  <span className="trace-step-title">{s.title}</span>
                  {s.summary && <span className="trace-step-summary">{s.summary}</span>}
                </span>
                <span className="step-time num">{formatProbeTime(s.elapsedMs)}</span>
              </div>
            </li>
          );
        })}
      </ol>
    </div>
  );
}

interface Check {
  id: string;
  title: string;
  lamp: LampSpec;
  summary: ReactNode;
  /** A command to copy, under the row, and the toast once it's copied. */
  command?: { text: string; label: string; copied: string };
  action?: ReactNode;
}

const OK = (label: string): LampSpec => ({ tone: "ok", label, icon: CircleCheck });
const MISSING = (label: string): LampSpec => ({ tone: "danger", label, icon: CircleX });
const WARN = (label: string): LampSpec => ({ tone: "warn", label, icon: TriangleExclamationPoint });

/** The Node.js the Dev Container CLI needs (its package.json's engines). */
const NODE_NEEDED = [22, 12] as const;

// i18n-ignore: the tool's name, the same in every language, as Node.js and VS Code are.
const CLI_NAME = "Dev Container CLI";

/** Whether a Node.js version is older than the CLI needs; unknown versions aren't. */
export function nodeTooOld(version: string | null): boolean {
  const m = /^v?(\d+)(?:\.(\d+))?/.exec((version ?? "").trim());
  if (!m) return false;
  const [major, minor] = [Number(m[1]), Number(m[2] ?? 0)];
  return major < NODE_NEEDED[0] || (major === NODE_NEEDED[0] && minor < NODE_NEEDED[1]);
}

/** What Rebuild (and, with `code`, Open in VS Code) needs, each with a lamp and what to do about it. */
export function devChecks(tools: DevTools, code: boolean, openSettings: () => void): Check[] {
  const checks: Check[] = [];
  checks.push(
    tools.cli
      ? { id: "cli", title: CLI_NAME, lamp: OK(t("devContainerParts.checks.installed", "Installed")), summary: tools.cli.version ? t("devContainerParts.checks.cli.versionAt", "Version {{version}}, at {{path}}", { version: tools.cli.version, path: tools.cli.path }) : t("devContainerParts.checks.cli.at", "At {{path}}", { path: tools.cli.path }) }
      : {
          id: "cli",
          title: CLI_NAME,
          lamp: MISSING(t("devContainerParts.checks.notInstalled", "Not installed")),
          summary: t("devContainerParts.checks.cli.missing", "Rebuild runs it, the same tool VS Code uses. Install it with npm, then check again."),
          command: {
            text: tools.install,
            label: t("devContainerParts.checks.cli.copyInstall", "Copy the install command"),
            copied: t("devContainerParts.checks.cli.copiedInstall", "Copied the install command"),
          },
        },
  );
  if (!tools.cli) {
    const node = tools.node;
    checks.push(
      !node
        ? { id: "node", title: "Node.js", lamp: WARN(t("devContainerParts.checks.notFound", "Not found")), summary: t("devContainerParts.checks.node.missing", "npm comes with Node.js. Install Node.js 22.12 or later from nodejs.org first.") }
        : nodeTooOld(node.version)
          ? { id: "node", title: "Node.js", lamp: WARN(t("devContainerParts.checks.node.tooOld.label", "Too old")), summary: t("devContainerParts.checks.node.tooOld.summary", "This is version {{version}}; the CLI needs Node.js 22.12 or later. Update it from nodejs.org first.", { version: node.version ?? "" }) }
          : { id: "node", title: "Node.js", lamp: OK(t("devContainerParts.checks.installed", "Installed")), summary: node.version ? t("devContainerParts.checks.node.version", "Version {{version}}, so npm can install the CLI.", { version: node.version }) : t("devContainerParts.checks.node.found", "Found, so npm can install the CLI.") },
    );
  }
  checks.push(
    tools.blocked
      ? {
          id: "engine",
          title: t("devContainerParts.checks.engine.title", "Reaching the engine"),
          lamp: MISSING(t("devContainerParts.checks.blocked", "Blocked")),
          summary: tools.blocked,
          action: /Docker API/.test(tools.blocked) && (
            <Button size="sm" icon={Settings2} onPress={openSettings}>
              {t("devContainerParts.checks.engine.settings", "Docker API Settings")}
            </Button>
          ),
        }
      : { id: "engine", title: t("devContainerParts.checks.engine.title", "Reaching the engine"), lamp: OK(t("devContainerParts.checks.ready", "Ready")), summary: tools.via != null ? t("devContainerParts.checks.engine.via", "Through {{via}}.", { via: tools.via }) : t("devContainerParts.checks.engine.ownCli", "Through the engine's own CLI.") },
  );
  if (code) {
    checks.push(
      tools.code
        ? { id: "code", title: "VS Code", lamp: OK(t("devContainerParts.checks.installed", "Installed")), summary: t("devContainerParts.checks.code.at", "At {{path}}. It needs the Dev Containers extension to open one.", { path: tools.code.path }) }
        : { id: "code", title: "VS Code", lamp: WARN(t("devContainerParts.checks.notFound", "Not found")), summary: t("devContainerParts.checks.code.missing", "Open in VS Code needs VS Code with the Dev Containers extension. Copy VS Code Command, in a dev container's menu, gives the command to run instead.") },
    );
  }
  return checks;
}

/** The checklist: what's here, what's missing and how to get it. */
export function ToolChecks({ tools, label, code = false }: { tools: DevTools; label: string; code?: boolean }) {
  useT();
  const navigate = useNavigate();
  const checks = devChecks(tools, code, () => navigate("/settings?section=docker-api"));
  return (
    <ol className="steps devc-checks" aria-label={label}>
      {checks.map((c) => (
        <li key={c.id} className="step trace-step" data-status={c.lamp.tone === "danger" ? "fail" : undefined}>
          <div className="step-row">
            <Lamp spec={c.lamp} hideLabel />
            <span className="trace-step-text">
              <span className="trace-step-title">{c.title}</span>
              <span className="trace-step-summary">{c.summary}</span>
            </span>
            {c.action}
          </div>
          {c.command && (
            <div className="devc-check-command">
              <code className="mono" translate="no">
                {c.command.text}
              </code>
              <CopyButton value={c.command.text} label={c.command.label} copied={c.command.copied} />
            </div>
          )}
        </li>
      ))}
    </ol>
  );
}

/** Rebuild can run: the CLI is here and reaches the engine. */
export const canRebuild = (tools: DevTools | undefined) => !!tools?.cli && !tools.blocked;
