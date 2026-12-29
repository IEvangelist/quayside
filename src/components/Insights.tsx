import { useQuery } from "@tanstack/react-query";
import { AlarmClockOff, CircleAlert, CircleCheck, Eraser, ExternalLink, Info, RotateCw, Sparkles, TriangleExclamationPoint, Undo2, X } from "lucide-react";
import { useEffect, useId, useMemo, useState } from "react";
import { Link } from "react-aria-components";
import { openAssist, useAiOn } from "../lib/ai";
import { api, type Container, type EngineKind } from "../lib/api";
import { BACKGROUND_TITLE, type Explanation } from "../lib/aiHistory";
import { attentionList, type ExplainItem, type ExplainKind } from "../lib/aiPage";
import { useActiveKind } from "../lib/engine";
import { formatCount, formatRelative, pluralize } from "../lib/format";
import { useT, type Translate } from "../lib/i18n";
import {
  dismissInsight,
  INSIGHT_WORD,
  insightRequest,
  restoreInsight,
  snoozeInsight,
  subjectHref,
  useInsights,
  type Insight,
  type InsightAction,
  type InsightSeverity,
} from "../lib/insights";
import { useContainerAction, usePrune } from "../lib/queries";
import { useUi } from "../lib/ui";
import { Section } from "./Section";
import { Lamp, type LampSpec } from "./status";
import { Button, IconButton, SkeletonRows } from "./ui";

/**
 * Insights on the AI page: what Quayside noticed on its own, each with its evidence, a
 * recommendation, the app's own one-click step when there is one, and Fix with AI while AI is on.
 */

export const SEVERITY_LAMP: Record<InsightSeverity, LampSpec> = {
  problem: { tone: "danger", label: "Problem", icon: TriangleExclamationPoint },
  warning: { tone: "warn", label: "Warning", icon: CircleAlert },
  info: { tone: "info", label: "Info", icon: Info },
};

/** What kind of thing an insight is about, before its name: "Container shop-api-1". */
function subjectWord(kind: Insight["subject"]["kind"], t: Translate): string {
  switch (kind) {
    case "container":
      return t("insights.subject.container", "Container");
    case "app":
      return t("insights.subject.app", "App");
    case "image":
      return t("insights.subject.image", "Image");
    case "pod":
      return t("insights.subject.pod", "Pod");
    default:
      return "";
  }
}

/** What Quayside looks for, in the calm empty state. */
export const LOOKS_FOR =
  "restart loops, crashes, out-of-memory kills, failing health checks, memory and CPU running out, drives running out of room, space you can reclaim, fixable vulnerabilities in scanned images, failing app checks, unpinned images, port conflicts, Docker pipes another account holds, and failed builds, pulls and app actions";

/** Fix with AI: hands the insight, its evidence and Quayside's recommendation to the assistant. */
export function fixWithAi(engine: EngineKind, insight: Insight) {
  openAssist(insightRequest(engine, insight));
}

const PRUNE_CONFIRM: Record<Extract<InsightAction, { kind: "prune" }>["target"], { title: string; body: string; label: string }> = {
  danglingImages: { title: "Remove unnamed images?", body: "Images with no name or tag that no container uses are deleted. Pulling or building again brings back anything you need.", label: "Remove Images" },
  buildCache: { title: "Clear the build cache?", body: "Cached build steps are deleted, so your next builds run every step again.", label: "Clear Cache" },
  containers: { title: "Remove every stopped container?", body: "Each stopped container and its writable layer are deleted, including stopped apps' containers. Named volumes and images are kept.", label: "Remove Stopped" },
};

function PruneAction({ target }: { target: Extract<InsightAction, { kind: "prune" }>["target"] }) {
  const prune = usePrune(target);
  const { confirm } = useUi();
  const c = PRUNE_CONFIRM[target];
  return (
    <Button size="sm" icon={Eraser} isPending={prune.isPending} onPress={async () => (await confirm({ title: c.title, body: c.body, confirmLabel: c.label })) && prune.mutate()}>
      {c.label}
    </Button>
  );
}

function RestartAction({ id, name }: { id: string; name: string }) {
  const action = useContainerAction();
  return (
    <Button size="sm" icon={RotateCw} isPending={action.isPending} onPress={() => action.mutate({ id, name, action: "restart" })}>
      Restart
    </Button>
  );
}

/** The app's own step for an insight: works whether AI is on or off. */
export function DirectAction({ action }: { action: InsightAction }) {
  switch (action.kind) {
    case "prune":
      return <PruneAction target={action.target} />;
    case "restart":
      return <RestartAction id={action.id} name={action.name} />;
    default:
      return (
        <Link className="btn btn-sm" href={action.href}>
          <ExternalLink size={14} aria-hidden="true" />
          <span className="btn-label">{action.label}</span>
        </Link>
      );
  }
}

export function InsightRow({ insight, engine, aiOn, focused, answer, onRead }: { insight: Insight; engine: EngineKind; aiOn: boolean; focused?: boolean; answer?: Explanation; onRead?: (id: string) => void }) {
  const t = useT();
  const titleId = useId();
  const href = subjectHref(insight);
  const word = subjectWord(insight.subject.kind, t);
  return (
    <li className="insight" id={`insight-${insight.id}`} data-severity={insight.severity} data-focus={focused || undefined} aria-labelledby={titleId}>
      <span className="insight-lamp">
        <Lamp spec={SEVERITY_LAMP[insight.severity]} />
      </span>
      <div className="insight-body">
        <p className="insight-title" id={titleId}>
          {insight.title}
        </p>
        <p className="insight-subject">
          <span className="insight-kind">{INSIGHT_WORD[insight.kind]}</span>
          <span aria-hidden="true"> · </span>
          {word && <span>{word} </span>}
          {href && insight.subject.kind !== "engine" ? (
            <Link className="cell-link" href={href} translate="no">
              {insight.subject.name}
            </Link>
          ) : (
            <span translate="no">{insight.subject.name}</span>
          )}
        </p>
        <p className="insight-detail">{insight.detail}</p>
        <p className="insight-recommendation">
          <strong>Recommended:</strong> {insight.recommendation}
        </p>
        {insight.evidence.length > 0 && (
          <details className="insight-evidence">
            <summary>What Quayside saw</summary>
            <ul>
              {insight.evidence.map((e, n) => (
                <li key={n}>{e}</li>
              ))}
            </ul>
          </details>
        )}
      </div>
      <div className="insight-actions">
        {insight.action && <DirectAction action={insight.action} />}
        {answer && onRead && (
          <Button size="sm" variant="quiet" aria-label={`Read Answer about ${insight.title}, from ${formatRelative(Math.round(answer.at / 1000))}`} onPress={() => onRead(answer.id)}>
            Read Answer
          </Button>
        )}
        {aiOn && (
          <Button size="sm" variant="quiet" icon={Sparkles} className="assist-trigger" aria-label={`Fix with AI: ${insight.title}`} onPress={() => fixWithAi(engine, insight)}>
            Fix with AI
          </Button>
        )}
        <IconButton size="sm" icon={AlarmClockOff} label={`Snooze for a day: ${insight.title}`} tooltip="Snooze for a Day" onPress={() => snoozeInsight(insight)} />
        <IconButton size="sm" icon={X} label={`Dismiss: ${insight.title}`} tooltip="Dismiss" onPress={() => dismissInsight(insight)} />
      </div>
    </li>
  );
}

const EXPLAIN_WORD: Record<ExplainKind, string> = { container: "Container", app: "App", checks: "App checks", job: "Activity", build: "Build", vulnerability: "Vulnerability" };

/** What the assistant can diagnose that no insight covers: a failed build or job, a container or app in trouble, a serious vulnerability. */
export function DiagnoseRow({ item, aiOn, answer, onRead }: { item: ExplainItem; aiOn: boolean; answer?: Explanation; onRead?: (id: string) => void }) {
  const titleId = useId();
  const mono = item.kind === "vulnerability";
  const severity = item.status;
  return (
    <li className="insight" data-source="diagnose" aria-labelledby={titleId}>
      <span className="insight-lamp">
        {"lamp" in severity ? (
          <Lamp spec={severity.lamp} />
        ) : (
          <span className="sev-pill" data-sev={severity.severity}>
            {severity.severity[0].toUpperCase() + severity.severity.slice(1)}
          </span>
        )}
      </span>
      <div className="insight-body">
        <p className={mono ? "insight-title mono" : "insight-title"} id={titleId} translate="no">
          {item.href ? (
            <Link className="cell-link" href={item.href}>
              {item.name}
            </Link>
          ) : (
            item.name
          )}
        </p>
        <p className="insight-subject">
          <span className="insight-kind">{EXPLAIN_WORD[item.kind]}</span>
        </p>
        <p className="insight-detail">{item.fact}</p>
      </div>
      <div className="insight-actions">
        {answer && onRead && (
          <Button size="sm" variant="quiet" aria-label={`Read Answer about ${item.request.subject}, from ${formatRelative(Math.round(answer.at / 1000))}`} onPress={() => onRead(answer.id)}>
            Read Answer
          </Button>
        )}
        {aiOn && (
          <Button size="sm" variant="quiet" icon={Sparkles} className="assist-trigger" aria-label={`${item.request.label}: ${item.request.subject}`} onPress={() => openAssist(item.request)}>
            {item.request.label}
          </Button>
        )}
      </div>
    </li>
  );
}

/** What the AI page adds to insights: what the assistant can diagnose, so everything needing attention is in one list. */
export interface DiagnoseItems {
  items: ExplainItem[];
  /** Every insight, dismissed ones too, so an item an insight covers never shows twice. */
  all: Insight[];
  containers?: Container[];
  /** Earlier answers, by `label\u0000subject`. */
  answers?: Map<string, Explanation>;
  onRead?: (id: string) => void;
}

/** The newest answer about an insight: a background diagnosis, or Fix with AI. */
function insightAnswer(answers: Map<string, Explanation> | undefined, insight: Insight): Explanation | undefined {
  if (!answers) return undefined;
  const found = [BACKGROUND_TITLE, "Fix with AI"].flatMap((title) => answers.get(`${title}\u0000${insight.title}`) ?? []);
  return found.sort((a, b) => b.at - a.at)[0];
}

function HiddenRow({ insight }: { insight: Insight }) {
  return (
    <li className="insight-hidden-row">
      <Lamp spec={SEVERITY_LAMP[insight.severity]} hideLabel />
      <span className="truncate">{insight.title}</span>
      <Button size="sm" variant="quiet" icon={Undo2} aria-label={`Show again: ${insight.title}`} onPress={() => restoreInsight(insight.id)}>
        Show Again
      </Button>
    </li>
  );
}

/** The section itself, from what it's given; `Insights` connects it to the app. */
export function InsightsView({
  engine,
  shown,
  hidden,
  ready,
  aiOn,
  focus = null,
  diagnose,
}: {
  engine: EngineKind;
  shown: Insight[];
  hidden: Insight[];
  ready: boolean;
  aiOn: boolean;
  focus?: string | null;
  diagnose?: DiagnoseItems;
}) {
  const [showHidden, setShowHidden] = useState(() => !!focus && hidden.some((i) => i.id === focus));
  const hiddenId = useId();
  const entries = useMemo(() => attentionList(shown, diagnose?.all ?? [...shown, ...hidden], diagnose?.items ?? [], diagnose?.containers), [shown, hidden, diagnose]);
  return (
    <Section className="ai-section" id="insights" elementId="insights" titleId="ai-insights" title="Insights" count={entries.length ? formatCount(entries.length) : undefined}>
      <p className="insight-lead">
        What needs attention, most urgent first: patterns Quayside notices on its own and what failed, each with what to do. Nothing here is sent anywhere
        {aiOn ? " unless you choose Fix with AI or Diagnose" : ""}.
      </p>
      {!ready ? (
        <SkeletonRows rows={2} label="Looking for patterns" />
      ) : entries.length === 0 ? (
        <div className="ai-calm" role="status">
          <CircleCheck size={18} aria-hidden="true" className="ai-calm-icon" />
          <div className="ai-calm-text">
            <p className="ai-calm-title">Everything looks healthy</p>
            <p className="ai-calm-body">Quayside looks for {LOOKS_FOR}. They show up here as they happen.</p>
          </div>
        </div>
      ) : (
        <ul className="insights" aria-labelledby="ai-insights">
          {entries.map((e) =>
            e.source === "insight" ? (
              <InsightRow
                key={e.key}
                insight={e.insight}
                engine={engine}
                aiOn={aiOn}
                focused={focus === e.insight.id}
                answer={insightAnswer(diagnose?.answers, e.insight)}
                onRead={diagnose?.onRead}
              />
            ) : (
              <DiagnoseRow key={e.key} item={e.item} aiOn={aiOn} answer={diagnose?.answers?.get(`${e.item.request.label}\u0000${e.item.request.subject}`)} onRead={diagnose?.onRead} />
            ),
          )}
        </ul>
      )}
      {hidden.length > 0 && (
        <div className="insight-hidden">
          <Button size="sm" variant="quiet" aria-expanded={showHidden} aria-controls={showHidden ? hiddenId : undefined} onPress={() => setShowHidden((s) => !s)}>
            {showHidden ? "Hide Dismissed" : `${pluralize(hidden.length, "dismissed or snoozed insight", "dismissed or snoozed insights")}`}
          </Button>
          {showHidden && (
            <ul className="insight-hidden-list" id={hiddenId} aria-label="Dismissed and snoozed insights">
              {hidden.map((i) => (
                <HiddenRow key={i.id} insight={i} />
              ))}
            </ul>
          )}
        </div>
      )}
    </Section>
  );
}

/**
 * The AI page's Insights. Opening the page reads disk use once (it isn't read elsewhere until the
 * Storage page), so space insights can show; everything else comes from what's already loaded.
 */
export function Insights({ focus, diagnose }: { focus: string | null; diagnose?: Omit<DiagnoseItems, "all"> }) {
  const engine = useActiveKind();
  const aiOn = useAiOn();
  const { shown, hidden, ready, all } = useInsights();
  useQuery({ queryKey: [engine, "disk"], queryFn: () => api.diskUsage(engine), staleTime: 120_000, refetchOnWindowFocus: false });

  useEffect(() => {
    if (!focus || !ready) return;
    const id = window.setTimeout(() => {
      const main = document.getElementById("main");
      const el = document.getElementById(`insight-${focus}`) ?? document.getElementById("insights");
      if (main && el) main.scrollTo({ top: el.getBoundingClientRect().top - main.getBoundingClientRect().top + main.scrollTop - 16 });
    }, 250);
    return () => window.clearTimeout(id);
  }, [focus, ready]);

  const withAll = useMemo(() => (diagnose ? { ...diagnose, all } : undefined), [diagnose, all]);
  return <InsightsView engine={engine} shown={shown} hidden={hidden} ready={ready} aiOn={aiOn} focus={focus} diagnose={withAll} />;
}
