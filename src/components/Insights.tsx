import { useQuery } from "@tanstack/react-query";
import { AlarmClockOff, CircleAlert, CircleCheck, Eraser, ExternalLink, Info, RotateCw, Sparkles, TriangleExclamationPoint, Undo2, X } from "lucide-react";
import { useEffect, useId, useMemo, useState } from "react";
import { Link } from "react-aria-components";
import { openAssist, useAiOn } from "../lib/ai";
import { api, type Container, type EngineKind } from "../lib/api";
import { BACKGROUND_TITLE, type Explanation } from "../lib/aiHistory";
import { attentionList, type ExplainItem, type ExplainKind } from "../lib/aiPage";
import { useActiveKind } from "../lib/engine";
import { formatCount, formatRelative } from "../lib/format";
import { t, useT, type Translate } from "../lib/i18n";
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
  problem: { tone: "danger", get label() { return t("insightsPanel.severity.problem", "Problem"); }, icon: TriangleExclamationPoint },
  warning: { tone: "warn", get label() { return t("insightsPanel.severity.warning", "Warning"); }, icon: CircleAlert },
  info: { tone: "info", get label() { return t("insightsPanel.severity.info", "Info"); }, icon: Info },
};

/** What kind of thing an insight is about, before its name: "Container shop-api-1". */
function subjectWord(kind: Insight["subject"]["kind"], t: Translate): string {
  switch (kind) {
    case "container":
      return t("insightsPanel.subject.container", "Container");
    case "app":
      return t("insightsPanel.subject.app", "App");
    case "image":
      return t("insightsPanel.subject.image", "Image");
    case "pod":
      return t("insightsPanel.subject.pod", "Pod");
    default:
      return "";
  }
}

/** Fix with AI: hands the insight, its evidence and Quayside's recommendation to the assistant. */
export function fixWithAi(engine: EngineKind, insight: Insight) {
  openAssist(insightRequest(engine, insight));
}

const pruneConfirm = (t: Translate): Record<Extract<InsightAction, { kind: "prune" }>["target"], { title: string; body: string; label: string }> => ({
  danglingImages: {
    title: t("insightsPanel.prune.images.title", "Remove unnamed images?"),
    body: t("insightsPanel.prune.images.body", "Images with no name or tag that no container uses are deleted. Pulling or building again brings back anything you need."),
    label: t("insightsPanel.prune.images.confirm", "Remove Images"),
  },
  buildCache: {
    title: t("insightsPanel.prune.buildCache.title", "Clear the build cache?"),
    body: t("insightsPanel.prune.buildCache.body", "Cached build steps are deleted, so your next builds run every step again."),
    label: t("insightsPanel.prune.buildCache.confirm", "Clear Cache"),
  },
  containers: {
    title: t("insightsPanel.prune.containers.title", "Remove every stopped container?"),
    body: t("insightsPanel.prune.containers.body", "Each stopped container and its writable layer are deleted, including stopped apps' containers. Named volumes and images are kept."),
    label: t("insightsPanel.prune.containers.confirm", "Remove Stopped"),
  },
});

function PruneAction({ target }: { target: Extract<InsightAction, { kind: "prune" }>["target"] }) {
  const t = useT();
  const prune = usePrune(target);
  const { confirm } = useUi();
  const c = pruneConfirm(t)[target];
  return (
    <Button size="sm" icon={Eraser} isPending={prune.isPending} onPress={async () => (await confirm({ title: c.title, body: c.body, confirmLabel: c.label })) && prune.mutate()}>
      {c.label}
    </Button>
  );
}

function RestartAction({ id, name }: { id: string; name: string }) {
  const t = useT();
  const action = useContainerAction();
  return (
    <Button size="sm" icon={RotateCw} isPending={action.isPending} onPress={() => action.mutate({ id, name, action: "restart" })}>
      {t("insightsPanel.restart", "Restart")}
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
          <strong>{t("insightsPanel.recommended", "Recommended:")}</strong> {insight.recommendation}
        </p>
        {insight.evidence.length > 0 && (
          <details className="insight-evidence">
            <summary>{t("insightsPanel.evidence", "What Quayside saw")}</summary>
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
          <Button
            size="sm"
            variant="quiet"
            aria-label={t("insightsPanel.readAnswer.label", "Read Answer about {{subject}}, from {{when}}", { subject: insight.title, when: formatRelative(Math.round(answer.at / 1000)) })}
            onPress={() => onRead(answer.id)}
          >
            {t("insightsPanel.readAnswer.action", "Read Answer")}
          </Button>
        )}
        {aiOn && (
          <Button size="sm" variant="quiet" icon={Sparkles} className="assist-trigger" aria-label={t("insightsPanel.fixWithAi.label", "Fix with AI: {{title}}", { title: insight.title })} onPress={() => fixWithAi(engine, insight)}>
            {t("insightsPanel.fixWithAi.action", "Fix with AI")}
          </Button>
        )}
        <IconButton
          size="sm"
          icon={AlarmClockOff}
          label={t("insightsPanel.snooze.label", "Snooze for a day: {{title}}", { title: insight.title })}
          tooltip={t("insightsPanel.snooze.tooltip", "Snooze for a Day")}
          onPress={() => snoozeInsight(insight)}
        />
        <IconButton size="sm" icon={X} label={t("insightsPanel.dismiss.label", "Dismiss: {{title}}", { title: insight.title })} tooltip={t("insightsPanel.dismiss.tooltip", "Dismiss")} onPress={() => dismissInsight(insight)} />
      </div>
    </li>
  );
}

const explainWords = (t: Translate): Record<ExplainKind, string> => ({
  container: t("insightsPanel.diagnose.kind.container", "Container"),
  app: t("insightsPanel.diagnose.kind.app", "App"),
  checks: t("insightsPanel.diagnose.kind.checks", "App checks"),
  job: t("insightsPanel.diagnose.kind.job", "Activity"),
  build: t("insightsPanel.diagnose.kind.build", "Build"),
  vulnerability: t("insightsPanel.diagnose.kind.vulnerability", "Vulnerability"),
});

/** What the assistant can diagnose that no insight covers: a failed build or job, a container or app in trouble, a serious vulnerability. */
export function DiagnoseRow({ item, aiOn, answer, onRead }: { item: ExplainItem; aiOn: boolean; answer?: Explanation; onRead?: (id: string) => void }) {
  const t = useT();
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
            {t("insightsPanel.diagnose.severity", { critical: "Critical", high: "High", medium: "Medium", low: "Low", other: "Unknown" }, { select: severity.severity })}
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
          <span className="insight-kind">{explainWords(t)[item.kind]}</span>
        </p>
        <p className="insight-detail">{item.fact}</p>
      </div>
      <div className="insight-actions">
        {answer && onRead && (
          <Button
            size="sm"
            variant="quiet"
            aria-label={t("insightsPanel.readAnswer.label", "Read Answer about {{subject}}, from {{when}}", { subject: item.request.subject, when: formatRelative(Math.round(answer.at / 1000)) })}
            onPress={() => onRead(answer.id)}
          >
            {t("insightsPanel.readAnswer.action", "Read Answer")}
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
  // i18n-ignore: a key, the label insightRequest in lib/insights.ts stores Fix with AI's answers under
  const found = [BACKGROUND_TITLE, "Fix with AI"].flatMap((title) => answers.get(`${title}\u0000${insight.title}`) ?? []);
  return found.sort((a, b) => b.at - a.at)[0];
}

function HiddenRow({ insight }: { insight: Insight }) {
  const t = useT();
  return (
    <li className="insight-hidden-row">
      <Lamp spec={SEVERITY_LAMP[insight.severity]} hideLabel />
      <span className="truncate">{insight.title}</span>
      <Button size="sm" variant="quiet" icon={Undo2} aria-label={t("insightsPanel.hidden.restoreLabel", "Show again: {{title}}", { title: insight.title })} onPress={() => restoreInsight(insight.id)}>
        {t("insightsPanel.hidden.restore", "Show Again")}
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
  const t = useT();
  const [showHidden, setShowHidden] = useState(() => !!focus && hidden.some((i) => i.id === focus));
  const hiddenId = useId();
  const entries = useMemo(() => attentionList(shown, diagnose?.all ?? [...shown, ...hidden], diagnose?.items ?? [], diagnose?.containers), [shown, hidden, diagnose]);
  return (
    <Section className="ai-section" id="insights" elementId="insights" titleId="ai-insights" title={t("insightsPanel.title", "Insights")} count={entries.length ? formatCount(entries.length) : undefined}>
      <p className="insight-lead">
        {t("insightsPanel.lead.summary", "What needs attention, most urgent first: patterns Quayside notices on its own and what failed, each with what to do.")}{" "}
        {aiOn ? t("insightsPanel.lead.localAi", "Nothing here is sent anywhere unless you choose Fix with AI or Diagnose.") : t("insightsPanel.lead.local", "Nothing here is sent anywhere.")}
      </p>
      {!ready ? (
        <SkeletonRows rows={2} label={t("insightsPanel.loading", "Looking for patterns")} />
      ) : entries.length === 0 ? (
        <div className="ai-calm" role="status">
          <CircleCheck size={18} aria-hidden="true" className="ai-calm-icon" />
          <div className="ai-calm-text">
            <p className="ai-calm-title">{t("insightsPanel.calm.title", "Everything looks healthy")}</p>
            <p className="ai-calm-body">
              {t(
                "insightsPanel.calm.body",
                "Quayside looks for restart loops, crashes, out-of-memory kills, failing health checks, memory and CPU running out, drives running out of room, space you can reclaim, fixable vulnerabilities in scanned images, failing app checks, unpinned images, port conflicts, Docker pipes another account holds, and failed builds, pulls and app actions. They show up here as they happen.",
              )}
            </p>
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
            {showHidden
              ? t("insightsPanel.hidden.hide", "Hide Dismissed")
              : t("insightsPanel.hidden.show", { one: "{{count}} dismissed or snoozed insight", other: "{{count}} dismissed or snoozed insights" }, { count: hidden.length })}
          </Button>
          {showHidden && (
            <ul className="insight-hidden-list" id={hiddenId} aria-label={t("insightsPanel.hidden.list", "Dismissed and snoozed insights")}>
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
