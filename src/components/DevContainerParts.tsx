import { useNavigate } from "react-router";
import { Ban, Circle, CircleCheck, CircleDashed, CircleX, FolderCode, LoaderCircle, Settings2, TriangleExclamationPoint } from "lucide-react";
import type { ReactNode } from "react";
import { CopyButton } from "./DetailLayout";
import { Lamp, type LampSpec } from "./status";
import { Button } from "./ui";
import { formatProbeTime } from "../lib/netdiag";
import { shownStatus, type DevRun, type DevTools, type RunStep } from "../lib/devcontainers";

/** Where an app comes from, beside its name, as the Kubernetes and Aspire chips are. */
export function DevChip() {
  return (
    <span className="app-origin" title="A dev container, from a devcontainer.json">
      <FolderCode size={11} aria-hidden="true" /> Dev Container
    </span>
  );
}

const STEP_LAMPS: Record<RunStep["status"] | "cancelled", LampSpec> = {
  waiting: { tone: "idle", label: "Waiting", icon: Circle },
  running: { tone: "info", label: "Running", icon: LoaderCircle, spin: true },
  done: { tone: "ok", label: "Done", icon: CircleCheck },
  failed: { tone: "danger", label: "Failed", icon: CircleX },
  skipped: { tone: "idle", label: "Skipped", icon: CircleDashed },
  cancelled: { tone: "idle", label: "Cancelled", icon: Ban },
};

/** A Rebuild's steps as they happen: a lamp, the step, what came of it and how long it took. */
export function RunSteps({ run }: { run: DevRun }) {
  const running = run.status === "running";
  const current = run.steps.find((s) => s.status === "running");
  if (run.steps.length === 0) {
    return (
      <div className="tpl-steps-wait">
        {running && <LoaderCircle className="lamp-spin" size={14} aria-hidden="true" />}
        <span>{running ? "Starting the Dev Container CLI…" : "It stopped before its first step."}</span>
      </div>
    );
  }
  return (
    <div className="tpl-steps">
      <p className="visually-hidden" role="status">
        {running && current ? `${current.title}…` : ""}
      </p>
      <ol className="steps" aria-label={`Steps rebuilding ${run.name}`} aria-busy={running || undefined}>
        {run.steps.map((s, i) => {
          const status = shownStatus(s, run);
          return (
            <li key={s.id} className="step trace-step" data-status={status === "failed" ? "fail" : status === "waiting" ? "pending" : status}>
              <div className="step-row">
                <Lamp spec={STEP_LAMPS[status]} hideLabel />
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
  /** A command to copy, under the row. */
  command?: { text: string; label: string };
  action?: ReactNode;
}

const OK = (label: string): LampSpec => ({ tone: "ok", label, icon: CircleCheck });
const MISSING = (label: string): LampSpec => ({ tone: "danger", label, icon: CircleX });
const WARN = (label: string): LampSpec => ({ tone: "warn", label, icon: TriangleExclamationPoint });

/** The Node.js the Dev Container CLI needs (its package.json's engines). */
const NODE_NEEDED = [22, 12] as const;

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
      ? { id: "cli", title: "Dev Container CLI", lamp: OK("Installed"), summary: `${tools.cli.version ? `Version ${tools.cli.version}, at ` : "At "}${tools.cli.path}` }
      : {
          id: "cli",
          title: "Dev Container CLI",
          lamp: MISSING("Not installed"),
          summary: "Rebuild runs it, the same tool VS Code uses. Install it with npm, then check again.",
          command: { text: tools.install, label: "Copy the install command" },
        },
  );
  if (!tools.cli) {
    const node = tools.node;
    checks.push(
      !node
        ? { id: "node", title: "Node.js", lamp: WARN("Not found"), summary: "npm comes with Node.js. Install Node.js 22.12 or later from nodejs.org first." }
        : nodeTooOld(node.version)
          ? { id: "node", title: "Node.js", lamp: WARN("Too old"), summary: `This is version ${node.version}; the CLI needs Node.js 22.12 or later. Update it from nodejs.org first.` }
          : { id: "node", title: "Node.js", lamp: OK("Installed"), summary: `${node.version ? `Version ${node.version}` : "Found"}, so npm can install the CLI.` },
    );
  }
  checks.push(
    tools.blocked
      ? {
          id: "engine",
          title: "Reaching the engine",
          lamp: MISSING("Blocked"),
          summary: tools.blocked,
          action: /Docker API/.test(tools.blocked) && (
            <Button size="sm" icon={Settings2} onPress={openSettings}>
              Docker API Settings
            </Button>
          ),
        }
      : { id: "engine", title: "Reaching the engine", lamp: OK("Ready"), summary: `Through ${tools.via ?? "the engine's own CLI"}.` },
  );
  if (code) {
    checks.push(
      tools.code
        ? { id: "code", title: "VS Code", lamp: OK("Installed"), summary: `At ${tools.code.path}. It needs the Dev Containers extension to open one.` }
        : { id: "code", title: "VS Code", lamp: WARN("Not found"), summary: "Open in VS Code needs VS Code with the Dev Containers extension. Copy VS Code Command, in a dev container's menu, gives the command to run instead." },
    );
  }
  return checks;
}

/** The checklist: what's here, what's missing and how to get it. */
export function ToolChecks({ tools, label, code = false }: { tools: DevTools; label: string; code?: boolean }) {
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
              <CopyButton value={c.command.text} label={c.command.label} />
            </div>
          )}
        </li>
      ))}
    </ol>
  );
}

/** Rebuild can run: the CLI is here and reaches the engine. */
export const canRebuild = (tools: DevTools | undefined) => !!tools?.cli && !tools.blocked;
