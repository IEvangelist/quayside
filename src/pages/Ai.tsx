import { listen } from "@tauri-apps/api/event";
import { useQueries, useQuery } from "@tanstack/react-query";
import { Ban, Bell, Blocks, Bot, Boxes, ChevronRight, CircleCheck, Circle, CircleDashed, CircleX, Copy, ExternalLink, Eraser, Hammer, ListChecks, LoaderCircle, RotateCw, ShieldCheck, Sparkles, TimerOff, Trash2, type LucideIcon } from "lucide-react";
import { lazy, Suspense, useCallback, useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
import { Link, Tooltip, TooltipTrigger } from "react-aria-components";
import { useSearchParams } from "react-router";
import { AssistPlaces, useAiSection, type AiReadiness, type AiRow } from "../components/ai/AiSettings";
import { callTime } from "../components/calls";
import { McpSetup, McpStatusLine, McpSwitch, McpTools } from "../components/McpSettings";
import { PageHeading } from "../components/PageHeading";
import { Section } from "../components/Section";
import { Lamp, type LampSpec } from "../components/status";
import { Button, IconButton, SkeletonRows } from "../components/ui";
import { useActivity } from "../lib/activity";
import { openAssist, useAiOn } from "../lib/ai";
import { askAgainInput, clearExplanations, removeExplanation, useExplanations, type Explanation } from "../lib/aiHistory";
import { agentActivity, explainables, explainSummary, type AgentCall, type ExplainItem, type ExplainKind } from "../lib/aiPage";
import { api, type Preflight } from "../lib/api";import type { Call } from "../lib/diagnostics";
import { useActiveKind } from "../lib/engine";
import { formatCount, formatRelative, pluralize } from "../lib/format";
import { bindListener } from "../lib/listen";
import { mcpStateLine, useMcpStatus } from "../lib/mcp";
import { useContainers } from "../lib/queries";
import { useUi } from "../lib/ui";

const MarkdownView = lazy(() => import("../components/FilePreview").then((m) => ({ default: m.MarkdownView })));

const KIND: Record<ExplainKind, { icon: LucideIcon; word: string }> = {
  container: { icon: Boxes, word: "Container" },
  app: { icon: Blocks, word: "App" },
  checks: { icon: ListChecks, word: "App checks" },
  job: { icon: Bell, word: "Activity" },
  build: { icon: Hammer, word: "Build" },
  vulnerability: { icon: ShieldCheck, word: "Vulnerability" },
};

const READINESS_LAMP: Record<AiReadiness["state"], LampSpec> = {
  loading: { tone: "idle", label: "Checking…", icon: LoaderCircle, spin: true },
  off: { tone: "idle", label: "Off", icon: Circle },
  setup: { tone: "warn", label: "Almost ready", icon: CircleDashed },
  ready: { tone: "ok", label: "Ready", icon: Circle, filled: true },
};

/** Rows shown before Show All in Ready to explain. */
const FIRST_ROWS = 8;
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

/** Everything Quayside could explain on this engine now, from lists and reports it already keeps. */
function useExplainItems() {
  const engine = useActiveKind();
  const { jobs } = useActivity();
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
    // The query arrays are new each render; their data is what matters.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [engine, containers.data, apps.data, builds.data, jobs, files, ...fullData, ...checkData]);
  return { items, loading: containers.isPending || apps.isPending };
}

function ExplainStatus({ item }: { item: ExplainItem }) {
  if ("lamp" in item.status) return <Lamp spec={item.status.lamp} />;
  const s = item.status.severity;
  return (
    <span className="sev-pill" data-sev={s}>
      {s[0].toUpperCase() + s.slice(1)}
    </span>
  );
}

function ExplainRow({ item, answer, onRead }: { item: ExplainItem; answer: Explanation | undefined; onRead: (id: string) => void }) {
  const kind = KIND[item.kind];
  const Icon = kind.icon;
  const mono = item.kind === "vulnerability";
  return (
    <li className="ai-explain-row">
      <span className="ai-explain-icon" aria-hidden="true">
        <Icon size={16} />
      </span>
      <span className="ai-explain-what">
        {item.href ? (
          <Link className={mono ? "cell-link mono truncate" : "cell-link truncate"} href={item.href} translate="no">
            {item.name}
          </Link>
        ) : (
          <span className="truncate">{item.name}</span>
        )}
        <span className="ai-explain-kind">{kind.word}</span>
      </span>
      <span className="ai-explain-status">
        <ExplainStatus item={item} />
      </span>
      <span className="ai-explain-fact" title={item.fact}>
        {item.fact}
      </span>
      <span className="ai-explain-action">
        {answer && (
          <TooltipTrigger delay={500}>
            <Button size="sm" variant="quiet" aria-label={`Read the answer about ${item.request.subject}, from ${formatRelative(Math.round(answer.at / 1000))}`} onPress={() => onRead(answer.id)}>
              Read Answer
            </Button>
            <Tooltip className="tooltip" offset={6}>
              {answer.model}, {formatRelative(Math.round(answer.at / 1000))}
            </Tooltip>
          </TooltipTrigger>
        )}
        <Button size="sm" variant="quiet" icon={Sparkles} className="assist-trigger" aria-label={`${item.request.label}: ${item.request.subject}`} onPress={() => openAssist(item.request)}>
          {item.request.label}
        </Button>
      </span>
    </li>
  );
}

/** What Quayside watches for, in the empty state and the off state. */
const WATCHES =
  "containers that stop with an error, run out of memory, keep restarting or fail their health check; failed pulls, builds and app actions; apps that are unhealthy, only partly running or whose checks found problems; and critical and high vulnerabilities in images you've scanned";

function ReadyToExplain({ items, loading, onRead }: { items: ExplainItem[]; loading: boolean; onRead: (id: string) => void }) {
  const [all, setAll] = useState(false);
  const entries = useExplanations();
  const answers = useMemo(() => new Map(entries.map((e) => [`${e.title}\u0000${e.subject}`, e])), [entries]);
  const shown = all ? items : items.slice(0, FIRST_ROWS);
  return (
    <Section className="ai-section" id="ready" titleId="ai-ready" title="Ready to explain" count={items.length ? formatCount(items.length) : undefined}>
      {loading && items.length === 0 ? (
        <SkeletonRows rows={3} label="Looking for what to explain" />
      ) : items.length === 0 ? (
        <div className="ai-calm" role="status">
          <CircleCheck size={18} aria-hidden="true" className="ai-calm-icon" />
          <div className="ai-calm-text">
            <p className="ai-calm-title">Nothing needs explaining right now</p>
            <p className="ai-calm-body">Quayside watches for {WATCHES}. They show up here as they happen.</p>
          </div>
        </div>
      ) : (
        <>
          <ul className="ai-explain" aria-labelledby="ai-ready">
            {shown.map((item) => (
              <ExplainRow key={item.key} item={item} answer={answers.get(`${item.request.label}\u0000${item.request.subject}`)} onRead={onRead} />
            ))}
          </ul>
          {items.length > FIRST_ROWS && (
            <Button size="sm" variant="quiet" className="ai-more" onPress={() => setAll((a) => !a)}>
              {all ? "Show Fewer" : `Show ${formatCount(items.length - FIRST_ROWS)} More`}
            </Button>
          )}
        </>
      )}
      <details className="ai-disclosure">
        <summary>Where else Explain appears</summary>
        <p className="ai-disclosure-lead">Quiet Explain buttons sit next to the facts they explain, only while there's something to explain, and the command palette lists the ones on screen.</p>
        <AssistPlaces />
      </details>
    </Section>
  );
}

function ExplanationEntry({ entry, open, onToggle, aiOn }: { entry: Explanation; open: boolean; onToggle: () => void; aiOn: boolean }) {
  const { notify } = useActivity();
  const bodyId = useId();
  const input = askAgainInput(entry);
  const copy = () => void navigator.clipboard.writeText(entry.text).then(() => notify({ tone: "ok", title: "Copied the answer" }, "info"));
  return (
    <li className="ai-history-row" id={`ai-answer-${entry.id}`} data-open={open || undefined}>
      <button type="button" className="ai-history-toggle" aria-expanded={open} aria-controls={open ? bodyId : undefined} onClick={onToggle}>
        <ChevronRight size={14} className="ai-history-chevron" aria-hidden="true" />
        <span className="ai-history-title truncate">
          <span className="ai-history-question">{entry.title}</span> <span className="ai-history-subject">{entry.subject}</span>
        </span>
        <span className="ai-history-meta truncate">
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
          {entry.truncated && <p className="ai-history-note">The full answer was longer; Quayside keeps the first part.</p>}
          <div className="ai-history-actions">
            <p className="assist-disclaimer">Written by {entry.model} from Quayside's facts. Check it before acting on it.</p>
            <span className="assist-actions">
              {entry.href && (
                <Link className="btn btn-sm btn-quiet" href={entry.href}>
                  <ExternalLink size={14} aria-hidden="true" />
                  <span className="btn-label">Go to {entry.subject}</span>
                </Link>
              )}
              <Button size="sm" variant="quiet" icon={Copy} onPress={copy}>
                Copy
              </Button>
              {aiOn && input && (
                <Button size="sm" variant="quiet" icon={RotateCw} onPress={() => openAssist({ label: entry.title, subject: entry.subject, input: () => input })}>
                  Ask Again
                </Button>
              )}
              <IconButton size="sm" icon={Trash2} label={`Forget this answer about ${entry.subject}`} tooltip="Forget" onPress={() => removeExplanation(entry.id)} />
            </span>
          </div>
        </div>
      )}
    </li>
  );
}

function RecentExplanations({ aiOn, open, setOpen }: { aiOn: boolean; open: string | null; setOpen: (id: string | null) => void }) {
  const entries = useExplanations();
  const { confirm } = useUi();
  if (!aiOn && entries.length === 0) return null;
  return (
    <Section
      className="ai-section"
      id="recent"
      titleId="ai-recent"
      title="Recent explanations"
      count={entries.length ? formatCount(entries.length) : undefined}
      actions={
        entries.length > 0 && (
          <Button
            size="sm"
            variant="quiet"
            icon={Eraser}
            onPress={async () => {
              const ok = await confirm({
                title: "Clear recent explanations?",
                body: `Quayside forgets the ${pluralize(entries.length, "answer")} listed here. Nothing else changes.`,
                confirmLabel: "Clear",
              });
              if (ok) clearExplanations();
            }}
          >
            Clear
          </Button>
        )
      }
    >
      {entries.length === 0 ? (
        <p className="summary-empty">Answers appear here once you ask for one, so you can read them again later. Quayside keeps the last 20, without the facts that were sent.</p>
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
    const id = window.setInterval(() => document.visibilityState === "visible" && void read(), AGENT_POLL_MS);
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
      return { tone: "warn", label, icon: /denied/i.test(label) ? Ban : TimerOff };
    case "danger":
      return { tone: "danger", label, icon: CircleX };
    default:
      return { tone: "idle", label, icon: CircleDashed };
  }
}

function AgentRow({ call, titles }: { call: AgentCall; titles: Map<string, string> }) {
  const title = titles.get(call.tool) ?? call.tool.replace(/_/g, " ").replace(/^\w/, (c) => c.toUpperCase());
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

function Agents({ focus }: { focus: boolean }) {
  const { data } = useMcpStatus();
  const live = !!data?.enabled && data.clients.length > 0;
  const calls = useAgentCalls(live);
  const rows = useMemo(() => agentActivity(calls, 8), [calls]);
  const titles = useMemo(() => new Map((data?.tools ?? []).map((t) => [t.name, t.title])), [data?.tools]);


  useEffect(() => {
    if (!focus) return;
    const id = window.setTimeout(() => {
      const main = document.getElementById("main");
      const el = document.getElementById("ai-agents");
      if (main && el) main.scrollTo({ top: el.getBoundingClientRect().top - main.getBoundingClientRect().top + main.scrollTop - 16 });
    }, 250);
    return () => window.clearTimeout(id);
  }, [focus]);

  return (
    <Section
      className="ai-section"
      id="agents"
      elementId="ai-agents"
      titleId="ai-agents-title"
      title="Agents"
      count={data?.clients.length ? formatCount(data.clients.length) : undefined}
      actions={
        <Link className="btn btn-sm btn-quiet" href="/diagnostics?calls=mcp">
          <Bot size={14} aria-hidden="true" />
          <span className="btn-label">Open Call Log</span>
        </Link>
      }
    >
      <div className="ai-agents">
        <div className="settings-rows ai-agents-server">
          <div className="setting switch-row">
            <span className="setting-text">
              <span className="setting-label">MCP server</span>
              <span className="setting-hint">
                Lets agents such as GitHub Copilot and Claude read your containers, apps and findings through Quayside, and act on them once you allow it in Quayside. Nothing listens on the network.
              </span>
              <McpStatusLine />
            </span>
            <McpSwitch />
          </div>
        </div>
        <section className="ai-pane" aria-labelledby="ai-agent-activity">
          <h3 className="ai-pane-title" id="ai-agent-activity">
            Recent activity
          </h3>
          {rows.length === 0 ? (
            <p className="summary-empty">
              {data?.enabled
                ? "Nothing yet. What agents read and do through Quayside shows here, with what you answered when they asked."
                : "Turn on the MCP server, then add Quayside to an agent. What it reads and does shows here."}
            </p>
          ) : (
            <ul className="ai-agent-list" aria-labelledby="ai-agent-activity">
              {rows.map((c) => (
                <AgentRow key={c.key} call={c} titles={titles} />
              ))}
            </ul>
          )}
        </section>
        <div className="ai-agents-grid">
          <section className="ai-pane" aria-labelledby="ai-agent-connect">
            <h3 className="ai-pane-title" id="ai-agent-connect">
              Add Quayside to an agent
            </h3>
            <p className="setting-hint">The agent runs Quayside with mcp, which connects to this window, so Quayside has to be running with the server on.</p>
            <McpSetup />
          </section>
          <section className="ai-pane" aria-labelledby="ai-agent-tools">
            <h3 className="ai-pane-title" id="ai-agent-tools">
              What agents can do
            </h3>
            <McpTools />
          </section>
        </div>
      </div>
    </Section>
  );
}

/** While AI is off: what it would do here, honestly, and the one choice that turns it on. */
function TurnOn({ provider, items }: { provider: AiRow | undefined; items: ExplainItem[] }) {
  const waiting = explainSummary(items);
  return (
    <section className="ai-off" aria-labelledby="ai-off-title">
      <div className="ai-off-text">
        <h2 className="ai-off-title" id="ai-off-title">
          Explanations in plain words, when you ask
        </h2>
        <p>
          Turn AI on and Quayside can explain why a container stopped or fails its health check, why a pull, build or app action failed, what a vulnerability means for an image, and how to fix a problem in a
          compose file. It answers from facts Quayside already found, shows you exactly what it will send first, and hides secrets before anything leaves this PC.
        </p>
        {waiting && <p className="ai-off-now">Right now there's {waiting} it could explain.</p>}
      </div>
      {provider && <SetupRows rows={[provider]} />}
    </section>
  );
}

function StateMeta({ readiness }: { readiness: AiReadiness }) {
  const mcp = mcpStateLine(useMcpStatus().data);
  const lamp = READINESS_LAMP[readiness.state];
  const detail =
    readiness.state === "ready"
      ? readiness.line
      : readiness.state === "setup"
        ? readiness.line.replace(/^Almost ready: /, "").replace(/ below\.$/, "").replace(/^\w/, (c) => c.toUpperCase())
        : null;
  return (
    <span className="page-meta ai-meta" role="status">
      <Lamp spec={lamp} />
      {detail && <span className="ai-meta-detail">{detail}</span>}
      {mcp && <span className="ai-meta-mcp">{mcp}</span>}
    </span>
  );
}

export function AiPage() {
  const setup = useAiSection();
  const aiOn = useAiOn();
  const { items, loading } = useExplainItems();
  const [params] = useSearchParams();
  const [openAnswer, setOpenAnswer] = useState<string | null>(null);
  const readiness = setup.readiness;
  const provider = setup.rows.find((r) => r.id === "ai-provider");

  /** Read Answer on a row opens that answer below and brings it into view. */
  const readAnswer = (id: string) => {
    setOpenAnswer(id);
    requestAnimationFrame(() => {
      const main = document.getElementById("main");
      const el = document.getElementById(`ai-answer-${id}`);
      if (!main || !el) return;
      main.scrollTo({ top: el.getBoundingClientRect().top - main.getBoundingClientRect().top + main.scrollTop - 16, behavior: matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth" });
      el.querySelector<HTMLElement>(".ai-history-toggle")?.focus({ preventScroll: true });
    });
  };

  let body: ReactNode;
  if (readiness.state === "loading") body = <SkeletonRows rows={3} label="Loading AI settings" />;
  else if (readiness.state === "off") body = <TurnOn provider={provider} items={items} />;
  else
    body = (
      <>
        {/* Folded by default once everything works; the header still says which provider and model. */}
        <Section className="ai-section" id="setup" titleId="ai-setup" title="Provider" defaultCollapsed={readiness.state === "ready"}>
          <SetupRows rows={setup.rows} layout="grid" />
        </Section>
        <ReadyToExplain items={items} loading={loading} onRead={readAnswer} />
      </>
    );

  return (
    <div className="page ai-page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading>AI</PageHeading>
          <StateMeta readiness={readiness} />
        </div>
      </header>
      {readiness.state !== "off" && (
        <p className="diag-intro">Plain-words explanations of what went wrong, written from facts Quayside already found, and the MCP server that lets your agents see and work with your containers.</p>
      )}
      {body}
      <RecentExplanations aiOn={aiOn} open={openAnswer} setOpen={setOpenAnswer} />
      <Agents focus={params.get("section") === "agents"} />
    </div>
  );
}
