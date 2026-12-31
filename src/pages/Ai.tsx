import { listen } from "@tauri-apps/api/event";
import { useQueries, useQuery } from "@tanstack/react-query";
import { Ban, Bot, ChevronRight, CircleCheck, Circle, CircleDashed, CircleX, Copy, ExternalLink, Eraser, FlaskConical, LoaderCircle, RotateCw, Sparkles, TimerOff, Trash2 } from "lucide-react";
import { lazy, Suspense, useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import { Link } from "react-aria-components";
import { useNavigate, useSearchParams } from "react-router";
import { AssistPlaces, useAiSection, type AiReadiness, type AiRow } from "../components/ai/AiSettings";
import { Composer } from "../components/ai/Composer";
import { DictationSection } from "../components/ai/DictationSettings";
import { FileChanges } from "../components/ai/FileChanges";
import { callTime } from "../components/calls";
import { Insights } from "../components/Insights";
import { McpPolicies, McpSetup, McpStatusLine, McpSwitch, McpTools } from "../components/McpSettings";
import { PageHeading } from "../components/PageHeading";
import { Section } from "../components/Section";
import { Lamp, type LampSpec } from "../components/status";
import { Button, IconButton, Kbd, SkeletonRows } from "../components/ui";
import { useActivity, useJobs, type Job } from "../lib/activity";
import { openAssist, useAiOn } from "../lib/ai";
import { askAgainInput, answerFinder, clearExplanations, removeExplanation, useExplanations, type Explanation } from "../lib/aiHistory";
import { agentActivity, agentToolTitle, explainables, explainSummary, type AgentCall, type ExplainItem } from "../lib/aiPage";
import { usageLine } from "../lib/assistSession";
import { api, type Preflight } from "../lib/api";
import { askQuestion } from "../lib/ask";
import { askContext, starterQuestions } from "../lib/askContext";
import type { Call } from "../lib/diagnostics";
import { useActiveKind } from "../lib/engine";
import { useFeatures } from "../lib/features";
import { T, t, useT, type Translate } from "../lib/i18n";
import { formatCount, formatRelative } from "../lib/format";
import { bindListener } from "../lib/listen";
import { liveUpdatesPaused, windowAway } from "../lib/liveUpdates";
import { mcpStateLine, useMcpStatus } from "../lib/mcp";
import { useContainers } from "../lib/queries";
import { useUi } from "../lib/ui";
import { DocsButton } from "../components/DocsButton";

const MarkdownView = lazy(() => import("../components/FilePreview").then((m) => ({ default: m.MarkdownView })));
/** The MCP gateway's servers load only while its Labs flag is on. */
const McpServers = lazy(() => import("../components/gateway/McpServers"));

/** Each state's lamp, read in the window's language. */
const READINESS_LAMP: Record<AiReadiness["state"], LampSpec> = {
  loading: {
    tone: "idle",
    get label() {
      return t("ai.readiness.loading", "Checking…");
    },
    icon: LoaderCircle,
    spin: true,
  },
  off: {
    tone: "idle",
    get label() {
      return t("ai.readiness.off", "Off");
    },
    icon: Circle,
  },
  setup: {
    tone: "warn",
    get label() {
      return t("ai.readiness.setup", "Almost ready");
    },
    icon: CircleDashed,
  },
  ready: {
    tone: "ok",
    get label() {
      return t("ai.readiness.ready", "Ready");
    },
    icon: Circle,
    filled: true,
  },
};

/** Agents' reads aren't announced, so the page looks for new calls while an agent is connected. */
const AGENT_POLL_MS = 5_000;

/** Where the setup rows go, in the same shape Settings uses. */
function SetupRows({ rows, layout }: { rows: AiRow[]; layout?: "grid" }) {
  return (
    <div className="settings-rows ai-setup" data-layout={layout}>
      {rows.map((row) => (
        <div key={row.id} className={row.wide ? "setting setting-wide" : "setting"} data-span={(layout === "grid" && row.id === "ai-provider") || undefined}>
          <span className="setting-text">
            <span className="setting-label">
              <span>{row.label}</span>
              {row.tag && <span className="setting-tag">{row.tag}</span>}
            </span>
            {row.hint && <span className="setting-hint">{row.hint}</span>}
            {row.preview?.()}
          </span>
          {row.render()}
        </div>
      ))}
    </div>
  );
}

/** The same jobs in the same states, whatever their progress or output. */
const sameStates = (a: Job[], b: Job[]) => a.length === b.length && a.every((job, i) => job.id === b[i].id && job.status === b[i].status);

/** Everything Quayside could explain on this engine now, from lists and reports it already keeps. */
function useExplainItems() {
  const t = useT();
  const engine = useActiveKind();
  // The explanations read which jobs there are and how each stands, not their progress.
  const jobs = useJobs((all) => all, sameStates);
  const containers = useContainers();
  // Same keys as the Apps, Builds and Security pages, so this reads their caches and the engine's
  // events keep them fresh. No polling of its own.
  const apps = useQuery({ queryKey: [engine, "apps"], queryFn: () => api.apps(engine), staleTime: 5_000 });
  const builds = useQuery({ queryKey: ["builds", engine], queryFn: () => api.builds(engine), staleTime: 30_000 });
  const reports = useQuery({ queryKey: [engine, "security"], queryFn: () => api.securityReports(engine), staleTime: 60_000 });
  const risky = useMemo(
    () =>
      (reports.data ?? [])
        .filter((r) => r.summary.critical + r.summary.high > 0)
        .sort((a, b) => b.summary.critical - a.summary.critical || b.summary.high - a.summary.high)
        .slice(0, 4),
    [reports.data],
  );
  const full = useQueries({ queries: risky.map((r) => ({ queryKey: [engine, "security", r.image], queryFn: () => api.securityReport(engine, r.image), staleTime: 60_000 })) });
  // Preflight runs engine commands, so only reports Quayside already has count (from Start, or the Checks tab).
  const files = useMemo(() => (apps.data ?? []).flatMap((a) => (a.file ? [a.file] : [])), [apps.data]);
  const checks = useQueries({ queries: files.map((file) => ({ queryKey: [engine, "preflight", file], queryFn: () => api.appPreflight(engine, file), enabled: false })) });

  const fullData = full.map((q) => q.data);
  const checkData = checks.map((q) => q.data);
  // The query arrays are new each render and change length; when each was last updated is what matters.
  const fullKey = full.map((q) => q.dataUpdatedAt).join();
  const checkKey = checks.map((q) => q.dataUpdatedAt).join();
  const items = useMemo(() => {
    const preflights = new Map<string, Preflight>();
    files.forEach((f, i) => checkData[i] && preflights.set(f, checkData[i]));
    return explainables({
      engine,
      containers: containers.data,
      apps: apps.data,
      preflights,
      jobs,
      builds: builds.data,
      reports: fullData.flatMap((r) => (r ? [r] : [])),
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [engine, containers.data, apps.data, builds.data, jobs, files, fullKey, checkKey, t]);
  return { items, containers: containers.data, loading: containers.isPending || apps.isPending };
}

function ExplanationEntry({ entry, open, onToggle, aiOn }: { entry: Explanation; open: boolean; onToggle: () => void; aiOn: boolean }) {
  const t = useT();
  const { notify } = useActivity();
  const bodyId = useId();
  const input = askAgainInput(entry);
  const usage = usageLine(entry.usage);
  const copy = () => void navigator.clipboard.writeText(entry.text).then(() => notify({ tone: "ok", title: t("ai.history.copied", "Copied the answer") }, "info"));
  return (
    <li className="ai-history-row" id={`ai-answer-${entry.id}`} data-open={open || undefined}>
      <button type="button" className="ai-history-toggle" aria-expanded={open} aria-controls={open ? bodyId : undefined} onClick={onToggle}>
        <ChevronRight size={14} className="ai-history-chevron" aria-hidden="true" />
        <span className="ai-history-title truncate">
          <span className="ai-history-question">{entry.title}</span> <span className="ai-history-subject">{entry.subject}</span>
        </span>
        <span className="ai-history-meta truncate">
          {entry.background && <>{t("ai.history.inBackground", "In the background")} · </>}
          {entry.provider} · {entry.model} · <time dateTime={new Date(entry.at).toISOString()}>{formatRelative(Math.round(entry.at / 1000))}</time>
        </span>
      </button>
      {open && (
        <div className="ai-history-body" id={bodyId}>
          <div className="assist-answer">
            <Suspense fallback={<p className="assist-plain">{entry.text}</p>}>
              <MarkdownView text={entry.text.replace(/!\[([^\]]*)\]\([^)]*\)/g, "$1")} />
            </Suspense>
          </div>
          {entry.truncated && <p className="ai-history-note">{t("ai.history.truncated", "The full answer was longer; Quayside keeps the first part.")}</p>}
          {entry.background && <p className="ai-history-note">{t("ai.history.background", "Quayside asked this on its own when it noticed the problem, with read-only tools, so nothing was changed.")}</p>}
          {usage && <p className="ai-history-note">{t("ai.history.used", "Used {{usage}}", { usage })}</p>}
          <div className="ai-history-actions">
            <p className="assist-disclaimer">{t("ai.history.disclaimer", "Written by {{model}} from Quayside's facts. Check it before acting on it.", { model: entry.model })}</p>
            <span className="assist-actions">
              {entry.href && (
                <Link className="btn btn-sm btn-quiet" href={entry.href}>
                  <ExternalLink size={14} aria-hidden="true" />
                  <span className="btn-label">{t("ai.history.goTo", "Go to {{subject}}", { subject: entry.subject })}</span>
                </Link>
              )}
              <Button size="sm" variant="quiet" icon={Copy} onPress={copy}>
                {t("ai.history.copy", "Copy")}
              </Button>
              {aiOn && input && (
                <Button size="sm" variant="quiet" icon={RotateCw} onPress={() => openAssist({ label: entry.title, subject: entry.subject, input: () => input })}>
                  {t("ai.history.askAgain", "Ask Again")}
                </Button>
              )}
              <IconButton
                size="sm"
                icon={Trash2}
                label={t("ai.history.forgetLabel", "Forget this answer about {{subject}}", { subject: entry.subject })}
                tooltip={t("ai.history.forget", "Forget")}
                onPress={() => removeExplanation(entry.id)}
              />
            </span>
          </div>
        </div>
      )}
    </li>
  );
}

function RecentExplanations({ aiOn, open, setOpen }: { aiOn: boolean; open: string | null; setOpen: (id: string | null) => void }) {
  const t = useT();
  const entries = useExplanations();
  const { confirm } = useUi();
  if (!aiOn && entries.length === 0) return null;
  return (
    <Section
      className="ai-section"
      id="recent"
      titleId="ai-recent"
      title={t("ai.recent.title", "Recent sessions")}
      count={entries.length ? formatCount(entries.length) : undefined}
      actions={
        entries.length > 0 && (
          <Button
            size="sm"
            variant="quiet"
            icon={Eraser}
            onPress={async () => {
              const ok = await confirm({
                title: t("ai.recent.clear.title", "Clear recent sessions?"),
                body: t(
                  "ai.recent.clear.body",
                  { one: "Quayside forgets the {{count}} answer listed here. Nothing else changes.", other: "Quayside forgets the {{count}} answers listed here. Nothing else changes." },
                  { count: entries.length },
                ),
                confirmLabel: t("ai.recent.clear.confirm", "Clear"),
              });
              if (ok) clearExplanations();
            }}
          >
            {t("ai.recent.clear.action", "Clear")}
          </Button>
        )
      }
    >
      {entries.length === 0 ? (
        <p className="summary-empty">
          {t(
            "ai.recent.empty",
            "Answers appear here once you ask for one, follow-ups included, so you can read them again later. Quayside keeps the last 20, without the facts or tool results that were sent.",
          )}
        </p>
      ) : (
        <ul className="ai-history" aria-labelledby="ai-recent">
          {entries.map((e) => (
            <ExplanationEntry key={e.id} entry={e} open={open === e.id} onToggle={() => setOpen(open === e.id ? null : e.id)} aiOn={aiOn} />
          ))}
        </ul>
      )}
    </Section>
  );
}

/**
 * Agent calls from Quayside's call log, read from where the last read ended. Actions announce
 * themselves through Activity; reads don't, so while an agent is connected and the window shows,
 * the page also checks every few seconds. That's one in-app call, never an engine command.
 */
function useAgentCalls(live: boolean) {
  const [calls, setCalls] = useState<Call[]>([]);
  const cursor = useRef(0);
  const reading = useRef<Promise<void> | null>(null);
  const again = useRef(false);
  // One read at a time, each from where the last ended, so events arriving together can't add a
  // call twice; a request made mid-read runs once that read is done.
  const read = useCallback((): Promise<void> => {
    if (reading.current) {
      again.current = true;
      return reading.current;
    }
    reading.current = (async () => {
      try {
        const fresh = await api.diagnosticsCalls(cursor.current);
        if (!fresh.length) return;
        cursor.current = Number(fresh[fresh.length - 1].id);
        const agents = fresh.filter((c) => c.kind === "mcp");
        if (agents.length) setCalls((prev) => [...prev, ...agents].slice(-400));
      } catch {
        // The next change or tick tries again.
      } finally {
        reading.current = null;
        if (again.current) {
          again.current = false;
          void read();
        }
      }
    })();
    return reading.current;
  }, []);
  useEffect(() => {
    void read();
    const offs = ["mcp://status", "mcp://job"].map((name) => bindListener(listen(name, () => void read()), name));
    return () => offs.forEach((off) => off());
  }, [read]);
  useEffect(() => {
    if (!live) return;
    const id = window.setInterval(() => document.visibilityState === "visible" && !liveUpdatesPaused() && !windowAway() && void read(), AGENT_POLL_MS);
    return () => window.clearInterval(id);
  }, [live, read]);
  return calls;
}

/** An agent call's outcome as a lamp: answered and allowed, denied, unanswered, failed or cancelled. */
function outcomeLamp(call: AgentCall): LampSpec {
  const label = call.outcome.label;
  switch (call.outcome.tone) {
    case "ok":
      return { tone: "ok", label, icon: CircleCheck };
    case "warn":
      return { tone: "warn", label, icon: call.outcome.denied ? Ban : TimerOff };
    case "danger":
      return { tone: "danger", label, icon: CircleX };
    default:
      return { tone: "idle", label, icon: CircleDashed };
  }
}

function AgentRow({ call, titles }: { call: AgentCall; titles: Map<string, string> }) {
  const title = titles.get(call.tool) ?? agentToolTitle(call.tool);
  return (
    <li className="ai-agent-row" title={call.error ?? undefined}>
      <time className="ai-agent-time num" dateTime={new Date(call.at).toISOString()}>
        {callTime.format(call.at).slice(0, 8)}
      </time>
      <span className="ai-agent-who truncate">{call.agent}</span>
      <span className="ai-agent-what">
        <span className="truncate">
          {title}
          {call.count > 1 && <span className="ai-agent-count num"> ×{formatCount(call.count)}</span>}
        </span>
        <span className="ai-agent-tool mono" translate="no">
          {call.resource ?? call.tool}
        </span>
      </span>
      <span className="ai-agent-outcome">
        <Lamp spec={outcomeLamp(call)} size={12} />
      </span>
    </li>
  );
}

/** MCP servers in the Agents area: the gateway's own pane while its flag is on, or a line saying what it does. */
function Gateway() {
  const t = useT();
  const navigate = useNavigate();
  const { data } = useFeatures();
  const feature = data?.features.find((f) => f.id === "mcp-gateway");
  if (!feature || feature.hidden) return null;
  if (feature.active) {
    return (
      <Suspense fallback={<SkeletonRows rows={2} label={t("ai.gateway.loading", "Loading MCP servers")} />}>
        <McpServers />
      </Suspense>
    );
  }
  const locked = feature.lock?.by === "policy" && feature.lock.rule !== "on";
  return (
    <section className="ai-pane mcp-gateway" aria-labelledby="ai-mcp-servers">
      <h3 className="ai-pane-title" id="ai-mcp-servers">
        {t("ai.gateway.title", "MCP servers")}
      </h3>
      <p className="setting-hint">
        {locked
          ? t("ai.gateway.locked", "Your organization turned off the MCP gateway.")
          : t(
              "ai.gateway.off",
              "With the MCP gateway on in Labs, Quayside runs servers from the MCP Registry in sandboxes and offers their tools to agents, each tool off, asking first or allowed.",
            )}
      </p>
      {!locked && (
        <Button size="sm" variant="quiet" icon={FlaskConical} onPress={() => navigate("/settings?section=labs&confirm=mcp-gateway")}>
          {t("ai.gateway.turnOn", "Turn On in Labs")}
        </Button>
      )}
    </section>
  );
}

function Agents({ focus }: { focus: boolean }) {
  const t = useT();
  const { data } = useMcpStatus();
  const live = !!data?.enabled && data.clients.length > 0;
  const calls = useAgentCalls(live);
  // Rows name tools and outcomes in the window's language.
  const rows = useMemo(() => agentActivity(calls, 8), [calls, t]);
  const titles = useMemo(() => new Map((data?.tools ?? []).map((tool) => [tool.name, tool.title])), [data?.tools]);


  useEffect(() => {
    if (!focus) return;
    const id = window.setTimeout(() => {
      const main = document.getElementById("main");
      const el = document.getElementById("ai-agents");
      if (main && el) main.scrollTo({ top: el.getBoundingClientRect().top - main.getBoundingClientRect().top + main.scrollTop - 16 });
    }, 250);
    return () => window.clearTimeout(id);
  }, [focus]);

  const activity =
    rows.length === 0 ? (
      <p className="summary-empty ai-agents-empty">
        {data?.enabled
          ? t("ai.agents.emptyOn", "No agent activity yet. What agents read and change through Quayside shows here, with what you answered and any file they edited, ready to undo.")
          : t("ai.agents.emptyOff", "Turn on the MCP server, then connect an agent. What it reads and changes shows here.")}
      </p>
    ) : (
      <section className="ai-pane" aria-labelledby="ai-agent-activity">
        <h3 className="ai-pane-title" id="ai-agent-activity">
          {t("ai.agents.activity", "Recent activity")}
        </h3>
        <ul className="ai-agent-list" aria-labelledby="ai-agent-activity">
          {rows.map((c) => (
            <AgentRow key={c.key} call={c} titles={titles} />
          ))}
        </ul>
      </section>
    );
  const files = <FileChanges refreshKey={calls.at(-1)?.id} hideEmpty={rows.length === 0} />;
  const setup = (
    <div className="ai-agents-grid">
      <section className="ai-pane" aria-labelledby="ai-agent-connect">
        <h3 className="ai-pane-title" id="ai-agent-connect">
          {t("ai.agents.connect.title", "Connect an agent")}
        </h3>
        <p className="setting-hint">{t("ai.agents.connect.hint", "The agent starts Quayside with mcp, which talks to this window, so keep Quayside open with the server on.")}</p>
        <McpSetup />
      </section>
      <section className="ai-pane" aria-labelledby="ai-agent-tools">
        <h3 className="ai-pane-title" id="ai-agent-tools">
          {t("ai.agents.permissions.title", "Permissions")}
        </h3>
        <p className="setting-hint">{t("ai.agents.permissions.hint", "Choose what happens when an agent wants to change something on each engine, cluster and sandbox.")}</p>
        <McpPolicies />
        <McpTools />
      </section>
    </div>
  );

  return (
    <Section
      className="ai-section"
      id="agents"
      elementId="ai-agents"
      titleId="ai-agents-title"
      title={t("ai.agents.title", "Agents")}
      count={data?.clients.length ? formatCount(data.clients.length) : undefined}
      actions={
        <Link className="btn btn-sm btn-quiet" href="/diagnostics?calls=mcp">
          <Bot size={14} aria-hidden="true" />
          <span className="btn-label">{t("ai.agents.callLog", "Open Call Log")}</span>
        </Link>
      }
    >
      <div className="ai-agents">
        <div className="settings-rows ai-agents-server">
          <div className="setting switch-row">
            <span className="setting-text">
              <span className="setting-label">{t("ai.agents.server.label", "MCP server")}</span>
              <span className="setting-hint">
                {t(
                  "ai.agents.server.hint",
                  "Lets agents such as GitHub Copilot and Claude read your containers, apps and findings through Quayside, and act on them once you allow it in Quayside. Nothing listens on the network.",
                )}
              </span>
              <McpStatusLine />
            </span>
            <McpSwitch />
          </div>
        </div>
        {rows.length > 0 ? (
          <>
            {activity}
            {files}
            {setup}
            <Gateway />
          </>
        ) : (
          <>
            {setup}
            <Gateway />
            {files}
            {activity}
          </>
        )}
      </div>
    </Section>
  );
}

/** While AI is off: what it would do here, honestly, and the one choice that turns it on. */
function TurnOn({ provider, items }: { provider: AiRow | undefined; items: ExplainItem[] }) {
  const t = useT();
  const waiting = explainSummary(items);
  return (
    <section className="ai-off" aria-labelledby="ai-off-title">
      <div className="ai-off-text">
        <h2 className="ai-off-title" id="ai-off-title">
          {t("ai.off.title", "An assistant that finds out what's wrong, makes things better, and asks you first")}
        </h2>
        <p>
          {t(
            "ai.off.body",
            "Turn AI on and one click finds out why a container stopped, a build failed or a request doesn't get through; Optimize Dockerfile, Harden This App, Free Up Space and Why Is It Slow? make things better; and Ask Quayside takes any question, anywhere. The assistant starts from facts Quayside already found, reads logs, files and checks through Quayside's tools, and proposes the change. Nothing changes until you approve it, and secrets are hidden before anything leaves this PC.",
          )}
        </p>
        {waiting && <p className="ai-off-now">{t("ai.off.waiting", "Right now there's {{waiting}} it could look into.", { waiting })}</p>}
      </div>
      {provider && <SetupRows rows={[provider]} />}
    </section>
  );
}

/**
 * The step left while AI is almost ready, without the "Almost ready" its lamp already says: each of
 * the readiness lines Settings writes (components/ai/AiSettings.tsx), matched in the window's language.
 */
function setupStep(t: Translate, line: string): string {
  if (line === t("aiSettings.readiness.runtime", "Almost ready: download the Copilot runtime below.")) return t("ai.meta.runtime", "Download the Copilot runtime");
  if (line === t("aiSettings.readiness.settings", "Almost ready: finish the settings below.")) return t("ai.meta.settings", "Finish the settings");
  if (line === t("aiSettings.readiness.signIn", "Almost ready: sign in to GitHub below.")) return t("ai.meta.signIn", "Sign in to GitHub");
  return line;
}

function StateMeta({ readiness }: { readiness: AiReadiness }) {
  const t = useT();
  const mcp = mcpStateLine(useMcpStatus().data);
  const lamp = READINESS_LAMP[readiness.state];
  const detail = readiness.state === "ready" ? readiness.line : readiness.state === "setup" ? setupStep(t, readiness.line) : null;
  return (
    <span className="page-meta ai-meta" role="status">
      <Lamp spec={lamp} />
      {detail && <span className="ai-meta-detail">{detail}</span>}
      {mcp && <span className="ai-meta-mcp">{mcp}</span>}
    </span>
  );
}

/** Ask Quayside from the AI page: a question opens the dock beside the page. */
function AskEntry() {
  const t = useT();
  // Suggestions are written in the window's language, so they're made again when it changes.
  const starters = useMemo(() => starterQuestions(askContext("/ai")), [t]);
  return (
    <section className="ai-ask" aria-labelledby="ai-ask-title">
      <div className="ai-ask-text">
        <h2 className="ai-ask-title" id="ai-ask-title">
          {t("ai.ask.title", "Ask Quayside")}
        </h2>
        <p className="ai-ask-lead">
          <T
            id="ai.ask.lead"
            message="Ask about anything on this engine: why something is slow, what's using space, why one container can't reach another. The conversation opens beside the page and stays while you move around; {{keys}} opens it anywhere."
            values={{
              // i18n-ignore: key names
              keys: <Kbd keys={["Ctrl", "J"]} />,
            }}
          />
        </p>
      </div>
      <div className="ai-ask-form">
        <Composer label={t("ai.ask.label", "Ask Quayside")} placeholder={t("ai.ask.placeholder", "Ask a question…")} onSubmit={(q) => void askQuestion(q)} />
      </div>
      <ul className="ai-ask-starters" aria-label={t("ai.ask.suggested", "Suggested questions")}>
        {starters.map((q) => (
          <li key={q}>
            <Button size="sm" variant="quiet" icon={Sparkles} onPress={() => askQuestion(q)}>
              {q}
            </Button>
          </li>
        ))}
      </ul>
      <details className="ai-disclosure">
        <summary>{t("ai.ask.elsewhere.title", "Where else the assistant appears")}</summary>
        <p className="ai-disclosure-lead">
          {t(
            "ai.ask.elsewhere.body",
            "Quiet buttons with a sparkle sit next to the facts they start from: Diagnose and Explain when something went wrong, and Optimize Dockerfile, Harden This App, Free Up Space and Why Is It Slow? to make things better. The command palette lists the ones on screen. Each opens the same panel: the assistant investigates with Quayside's tools, asks before changing anything, and takes follow-up questions.",
          )}
        </p>
        <AssistPlaces />
      </details>
    </section>
  );
}

export function AiPage() {
  const t = useT();
  const setup = useAiSection();
  const aiOn = useAiOn();
  const { items, containers } = useExplainItems();
  const [params] = useSearchParams();
  const [openAnswer, setOpenAnswer] = useState<string | null>(null);
  const readiness = setup.readiness;
  const provider = setup.rows.find((r) => r.id === "ai-provider");
  const answers = useExplanations();

  /** Read Answer on a row opens that answer below and brings it into view. */
  const readAnswer = useCallback((id: string) => {
    setOpenAnswer(id);
    requestAnimationFrame(() => {
      const main = document.getElementById("main");
      const el = document.getElementById(`ai-answer-${id}`);
      if (!main || !el) return;
      main.scrollTo({ top: el.getBoundingClientRect().top - main.getBoundingClientRect().top + main.scrollTop - 16, behavior: matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth" });
      el.querySelector<HTMLElement>(".ai-history-toggle")?.focus({ preventScroll: true });
    });
  }, []);
  // Rows find their earlier answers by the assist that answered, so an answer shows whatever language it was asked in.
  const diagnose = useMemo(() => ({ items, containers, findAnswer: answerFinder(answers), onRead: readAnswer }), [items, containers, answers, readAnswer]);

  const loading = readiness.state === "loading";
  return (
    <div className="page ai-page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading icon="ai">{t("ai.page.title", "AI")}</PageHeading>
          <StateMeta readiness={readiness} />
        </div>
        <div className="header-actions">
          <DocsButton />
        </div>
      </header>
      {loading ? (
        <SkeletonRows rows={3} label={t("ai.page.loading", "Loading AI settings")} />
      ) : readiness.state === "off" ? (
        <TurnOn provider={provider} items={items} />
      ) : (
        <AskEntry />
      )}
      {!loading && <Insights focus={params.get("insight")} diagnose={diagnose} />}
      <RecentExplanations aiOn={aiOn} open={openAnswer} setOpen={setOpenAnswer} />
      {!loading && readiness.state !== "off" && (
        // Folded by default once everything works; the header still says which provider and model.
        <Section className="ai-section" id="setup" titleId="ai-setup" title={t("ai.page.provider", "Provider")} defaultCollapsed={readiness.state === "ready"}>
          <SetupRows rows={setup.rows} layout="grid" />
        </Section>
      )}
      {!loading && <DictationSection />}
      <Agents focus={params.get("section") === "agents"} />
    </div>
  );
}