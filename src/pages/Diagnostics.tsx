import { NoResults } from "../components/NoResults";
import { useQuery } from "@tanstack/react-query";
import { save } from "@tauri-apps/plugin-dialog";
import { revealItemInDir, openUrl } from "@tauri-apps/plugin-opener";
import {
  Bug,
  ChevronRight,
  Eraser,
  CircleCheck,
  CircleX,
  FolderOpen,
  Info,
  ListChecks,
  PackageOpen,
  ArrowUp,
  ChevronDown,
  ExternalLink,
  Radio,
  RefreshCw,
  RotateCcw,
  TriangleExclamationPoint,
  type LucideIcon,
} from "lucide-react";
import { lazy, memo, Suspense, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { useNavigate, useSearchParams } from "react-router";
import { Cell, Column, Row, Tab, Table, TableBody, TableHeader, TabList, TabPanel, Tabs, type Key, type SortDescriptor } from "react-aria-components";
import { CopyButton } from "../components/DetailLayout";
import { Banner, Button, SearchFilter, Segmented, SkeletonRows } from "../components/ui";
import { SwitchControl } from "../components/pageControls";
import { api } from "../lib/api";
import { CALL_LOG_INTERVAL, formatDuration, LIVE_INTERVAL, useCalls, type Call, type CallKind, type HealthCheck, type HealthStatus } from "../lib/diagnostics";
import { callFacts, callIssue, operationKey, operationStats, operationTrends, traceFamily, waterfall, type Trend } from "../lib/callLog";
import { OtelSection } from "../components/OtelSection";
import { useOtelStatus } from "../lib/otel";
import { useCanOpenTrace } from "../lib/otelTrace";
import { useAssist } from "../components/ai/useAssist";
import { useAppVersion } from "../components/Splash";
import { REPO_URL } from "../components/TitleBar";
import { osName } from "../lib/platform";
import { useActivity } from "../lib/activity";
import { useEngine } from "../lib/engine";
import { useFeature } from "../lib/features";
import { focusIfStill } from "../lib/focus";
import { T, useT, type Translate } from "../lib/i18n";
import { usePreferences } from "../lib/preferences";
import { removeKeys } from "../lib/storage";
import { useUi } from "../lib/ui";
import { formatCount, formatDateTime } from "../lib/format";
import { matches, SortableColumn, sortBy, TableFrame } from "../lib/list";
import { Section } from "../components/Section";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";
import { BACKGROUND, callTime, failed, KIND, outcomeLabel, slow, SLOW_MS } from "../components/calls";
import { PageHeading } from "../components/PageHeading";
import { DocsButton } from "../components/DocsButton";

const PERF_COLUMNS: ColumnSpec[] = [
  { id: "operation", min: 200, max: 520, grow: 1 },
  ...["count", "failed", "median", "p95", "slowest"].map((id) => ({ id, min: 64, max: 140 })),
  { id: "trend", min: 96, max: 220, hide: 1 },
];

const HEALTH: Record<HealthStatus, { icon: LucideIcon; tone: string }> = {
  ok: { icon: CircleCheck, tone: "ok" },
  warn: { icon: TriangleExclamationPoint, tone: "warn" },
  error: { icon: CircleX, tone: "danger" },
  info: { icon: Info, tone: "info" },
};

/** A health check's status in words, for screen readers. */
function healthWord(t: Translate, status: HealthStatus): string {
  switch (status) {
    case "ok":
      return t("diagnostics.health.ok", "Healthy");
    case "warn":
      return t("diagnostics.health.warn", "Needs attention");
    case "error":
      return t("diagnostics.health.error", "Failing");
    case "info":
      return t("diagnostics.health.info", "Info");
  }
}

const LOG_LIMIT = 250;
/** Rows the call log shows before Show More. */
const PAGE = 50;

type KindFilter = "all" | CallKind;
type Show = "all" | "failed" | "slow";

/** Links such as /diagnostics?calls=mcp (from the AI page) open the call log filtered to that kind. */
const KINDS: KindFilter[] = ["all", "command", "stream", "http", "ipc", "mcp", "dockerApi", "extension"];

const time = callTime;

type DiagTab = "overview" | "calls" | "performance" | "network" | "opentelemetry";
const TABS: DiagTab[] = ["overview", "calls", "performance", "network", "opentelemetry"];

const NetworkDoctorPanel = lazy(() => import("../components/NetworkDoctor"));

/**
 * Diagnostics, one view at a time: health and troubleshooting, the call log, performance, Network
 * Doctor and OpenTelemetry. `?tab=` picks the view; older links with `?calls=` or `?call=` open the
 * call log. Network Doctor reads `target`, `from` and `run=1` (Run Network Doctor elsewhere).
 */
export function DiagnosticsPage() {
  const t = useT();
  const { activeInfo } = useEngine();
  const [params, setParams] = useSearchParams();
  const asked = params.get("tab") as DiagTab | null;
  const tab: DiagTab = asked && TABS.includes(asked) ? asked : params.has("call") || params.has("calls") ? "calls" : "overview";
  // Live shows new calls as they happen; otherwise the page reads the log every few seconds.
  const [live, setLive] = useState(false);
  const { calls, clear } = useCalls(api.diagnosticsCalls, false, live && tab === "calls" ? LIVE_INTERVAL : CALL_LOG_INTERVAL);
  const otel = useOtelStatus();
  const canOpenTrace = useCanOpenTrace(otel.data);
  const health = useQuery({
    queryKey: ["diagnostics", "health", activeInfo?.kind ?? null],
    queryFn: () => api.diagnosticsHealth(activeInfo?.kind ?? null),
    staleTime: Infinity,
  });
  const failures = useMemo(() => calls.filter(failed).length, [calls]);
  const navigate = useNavigate();
  const wanted = params.get("calls") as KindFilter | null;
  const initialKind = wanted && KINDS.includes(wanted) ? wanted : "all";
  const since = calls[0]?.at;
  const sending = !!otel.data?.active;

  return (
    <div className="page diag">
      <header className="page-header">
        <div className="page-title">
          <PageHeading icon="diagnostics">{t("diagnostics.title", "Diagnostics")}</PageHeading>
          <span className="page-meta">
            {calls.length
              ? failures
                ? t("diagnostics.meta.callsFailed", { one: "{{count}} call since {{since}} · {{failed}} failed", other: "{{count}} calls since {{since}} · {{failed}} failed" }, { count: calls.length, since: formatDateTime(since / 1000), failed: failures })
                : t("diagnostics.meta.calls", { one: "{{count}} call since {{since}}", other: "{{count}} calls since {{since}}" }, { count: calls.length, since: formatDateTime(since / 1000) })
              : t("diagnostics.recording", "Recording")}
          </span>
        </div>
        <div className="header-actions">
          <DocsButton />
          <Button variant="quiet" icon={ListChecks} onPress={() => navigate("/compatibility")}>
            {t("diagnostics.engineCompatibility", "Engine Compatibility")}
          </Button>
          <Button variant="quiet" icon={FolderOpen} onPress={() => void api.diagnosticsOpenLogs()}>
            {t("diagnostics.openLogFolder", "Open Log Folder")}
          </Button>
        </div>
      </header>
      <p className="diag-intro">{t("diagnostics.whatQuaysideDoingUnder", "What Quayside is doing under the hood: every engine command, registry request and app call, how long it took and how it ended. It stays on this computer unless you send it to an OpenTelemetry collector.")}</p>

      <Tabs
        className="tabs diag-tabs"
        selectedKey={tab}
        onSelectionChange={(key: Key) =>
          setParams(
            (p) => {
              p.set("tab", String(key));
              p.delete("calls");
              p.delete("call");
              return p;
            },
            { replace: true },
          )
        }
      >
        <div className="tabs-bar">
          <TabList className="tab-list" aria-label={t("diagnostics.diagnosticsViews", "Diagnostics views")}>
            <Tab id="overview" className="tab">
              {t("diagnostics.tab.overview", "Overview")}
            </Tab>
            <Tab id="calls" className="tab">
              {t("diagnostics.tab.calls", "Calls")}
              {failures > 0 && <span className="tab-count diag-bad">{t("diagnostics.tab.failed", "{{count}} failed", { count: failures })}</span>}
            </Tab>
            <Tab id="performance" className="tab">
              {t("diagnostics.tab.performance", "Performance")}
            </Tab>
            <Tab id="network" className="tab">
              {t("diagnostics.networkDoctor", "Network Doctor")}
            </Tab>
            <Tab id="opentelemetry" className="tab">
              {/* i18n-ignore: a product name */}
              OpenTelemetry
              {sending && (
                <span className="tab-count diag-sending">
                  <Radio size={12} aria-hidden="true" />
                  {t("diagnostics.tab.sending", "Sending")}
                </span>
              )}
            </Tab>
          </TabList>
        </div>
        <TabPanel id="overview" className="tab-panel diag-panel">
          <Section
            className="diag-section"
            id="health"
            titleId="diag-health"
            title={t("diagnostics.health.title", "Health")}
            actions={
              <Button size="sm" variant="quiet" icon={RefreshCw} isPending={health.isFetching} onPress={() => void health.refetch()}>
                {t("diagnostics.runChecks", "Run Checks")}
              </Button>
            }
          >
            {health.error ? (
              <Banner tone="danger" icon={TriangleExclamationPoint} title={t("diagnostics.couldntRunChecks", "Couldn't run the checks")}>
                {health.error.message}
              </Banner>
            ) : (
              <ul className="diag-checks" aria-busy={health.isFetching || undefined}>
                {health.data
                  ? health.data.map((c) => <HealthTile key={c.id} check={c} stale={health.isFetching} />)
                  : Array.from({ length: 6 }, (_, i) => (
                      <li key={i} className="diag-check" aria-hidden="true">
                        <span className="skeleton" style={{ width: "40%" }} />
                        <span className="skeleton" style={{ width: "75%" }} />
                      </li>
                    ))}
              </ul>
            )}
          </Section>
          <Troubleshoot
            onCleared={() => {
              clear();
              void health.refetch();
            }}
          />
        </TabPanel>
        <TabPanel id="calls" className="tab-panel diag-panel">
          <CallLog calls={calls} live={live} onLiveChange={setLive} initialKind={initialKind} focusCall={params.get("call")} canOpen={canOpenTrace} />
        </TabPanel>
        <TabPanel id="performance" className="tab-panel diag-panel">
          <Performance calls={calls} />
        </TabPanel>
        <TabPanel id="network" className="tab-panel diag-panel">
          <Section className="diag-section" id="network-doctor" titleId="diag-network-doctor" title={t("diagnostics.networkDoctor", "Network Doctor")}>
            <p className="diag-intro">
              {t("diagnostics.followsWayOutContainer", "Follows the way out from a container to a host on the internet: the container, where the engine runs, this computer, the proxy and the host. Each step shows what it found and how to check it yourself, and the verdict says what to fix.")}
            </p>
            <Suspense fallback={<SkeletonRows rows={3} label={t("diagnostics.loadingNetworkDoctor", "Loading Network Doctor")} />}>
              <NetworkDoctorPanel
                panelKey="diagnostics"
                href="/diagnostics?tab=network"
                initialTarget={params.get("target")}
                initialSource={params.get("from")}
                autoRun={params.get("run") === "1"}
                onAutoRun={() =>
                  setParams(
                    (p) => {
                      p.delete("run");
                      return p;
                    },
                    { replace: true },
                  )
                }
              />
            </Suspense>
          </Section>
        </TabPanel>
        <TabPanel id="opentelemetry" className="tab-panel diag-panel">
          <OtelSection />
        </TabPanel>
      </Tabs>
    </div>
  );
}
function HealthTile({ check, stale }: { check: HealthCheck; stale: boolean }) {
  const t = useT();
  const h = HEALTH[check.status];
  const Icon = h.icon;
  return (
    <li className="diag-check" data-status={check.status} data-stale={stale || undefined}>
      <span className="diag-check-head">
        <span className="lamp" data-tone={h.tone}>
          <Icon className="lamp-icon" size={15} aria-hidden="true" />
          <span className="diag-check-label">{check.label}</span>
          <span className="visually-hidden">: {healthWord(t, check.status)}</span>
        </span>
        {check.durationMs != null && <span className="diag-check-ms num">{formatDuration(check.durationMs)}</span>}
      </span>
      <span className="diag-check-summary">{check.summary}</span>
      {check.detail && (
        <span className="diag-check-detail mono" title={check.detail}>
          {check.detail}
        </span>
      )}
    </li>
  );
}

/** A sparkline of one operation's 95th percentile over time, with a mark where calls failed. */
function TrendLine({ trend, label }: { trend: Trend; label: string }) {
  const t = useT();
  const values = trend.p95.filter((v): v is number => v != null);
  if (values.length < 2) return <span className="subtle">-</span>;
  const max = Math.max(...values, 1);
  const n = trend.p95.length;
  const x = (i: number) => (n === 1 ? 50 : (i / (n - 1)) * 100);
  const y = (v: number) => 18 - (v / max) * 16;
  // One line through the slices where the operation ran; a quiet stretch reads as "no change".
  const points = trend.p95.flatMap((v, i) => (v == null ? [] : [`${x(i).toFixed(2)},${y(v).toFixed(2)}`])).join(" ");
  const lastIndex = trend.p95.findLastIndex((v) => v != null);  const first = values[0];
  const last = values[values.length - 1];
  const failures = trend.failures.reduce((a, b) => a + b, 0);
  const times = { operation: label, first: formatDuration(first), last: formatDuration(last), slowest: formatDuration(max) };
  const summary = failures
    ? t(
        "diagnostics.trend.summaryFailures",
        {
          one: "{{operation}}: 95th percentile {{first}} at first, {{last}} lately, slowest {{slowest}}, {{count}} failure",
          other: "{{operation}}: 95th percentile {{first}} at first, {{last}} lately, slowest {{slowest}}, {{count}} failures",
        },
        { ...times, count: failures },
      )
    : t("diagnostics.trend.summary", "{{operation}}: 95th percentile {{first}} at first, {{last}} lately, slowest {{slowest}}", times);
  return (
    <svg className="diag-trend" viewBox="0 0 100 20" preserveAspectRatio="none" role="img" aria-label={summary}>
      <title>{summary}</title>
      <polyline points={points} vectorEffect="non-scaling-stroke" />
      <circle cx={x(lastIndex)} cy={y(last)} r="1.6" vectorEffect="non-scaling-stroke" />
      {trend.failures.map((f, i) => (f ? <rect key={`f${i}`} className="diag-trend-fail" x={x(i) - 1} y={18} width={2} height={2} /> : null))}
    </svg>
  );
}

/**
 * Timings per operation, as of when you opened the view or last pressed Update, so the table
 * doesn't reorder under you as Quayside works.
 */
function Performance({ calls: live }: { calls: Call[] }) {
  const t = useT();
  const [snapshot, setSnapshot] = useState<{ calls: Call[]; at: number }>(() => ({ calls: live, at: Date.now() }));
  useEffect(() => {
    // The first calls arrive a beat after the view opens; take them rather than an empty table.
    if (!snapshot.calls.length && live.length) setSnapshot({ calls: live, at: Date.now() });
  }, [live, snapshot.calls.length]);
  const calls = snapshot.calls;
  const newer = live.length - calls.length;
  const [sort, setSort] = useState<SortDescriptor>({ column: "p95", direction: "descending" });
  const timed = useMemo(() => calls.filter((c) => c.kind !== "stream"), [calls]);
  const stats = useMemo(() => operationStats(timed), [timed]);
  const trends = useMemo(() => operationTrends(timed, snapshot.at, 16), [timed, snapshot.at]);
  const rows = useMemo(
    () =>
      sortBy(stats, sort, {
        operation: (s) => s.operation,
        count: (s) => s.count,
        failed: (s) => s.failed,
        median: (s) => s.median,
        p95: (s) => s.p95,
        slowest: (s) => s.slowest,
      }),
    [stats, sort],
  );
  const layout = useColumnLayout("diagnostics-performance", PERF_COLUMNS, rows);
  const showTrend = layout.columns.some((c) => c.id === "trend");
  // The same items from one render to the next, so React Aria reuses its rows.
  const items = useMemo(() => rows.map((r) => ({ ...r, id: `${r.kind}:${r.operation}` })), [rows]);

  return (
    <Section
      className="diag-section"
      id="performance"
      titleId="diag-perf"
      title={t("diagnostics.performance.title", "Performance")}
      count={stats.length}
      actions={
        <span className="diag-live">
          <span className="subtle diag-hint">{t("diagnostics.performance.streamsLeftOutThey", "As of {{at}}. Streams are left out; they run as long as you watch them.", { at: callTime.format(snapshot.at) })}</span>
          <Button size="sm" variant={newer > 0 ? "default" : "quiet"} icon={RefreshCw} isDisabled={newer <= 0} onPress={() => setSnapshot({ calls: live, at: Date.now() })}>
            {newer > 0 ? t("diagnostics.performance.updateNew", "Update ({{count}} New)", { count: newer }) : t("diagnostics.performance.upToDate", "Up to Date")}
          </Button>
        </span>
      }
    >
      {rows.length === 0 ? (
        <p className="summary-empty">{t("diagnostics.performance.timingsAppearHereQuayside", "Timings appear here as Quayside works.")}</p>
      ) : (
        <TableFrame ref={layout.ref} className="diag-perf" {...layout.containerProps}>
          <Table aria-labelledby="diag-perf" className="table" sortDescriptor={sort} onSortChange={setSort}>
            <TableHeader>
              <SortableColumn id="operation" isRowHeader {...layout.columnProps("operation")} className="diag-col-operation">
                {t("diagnostics.performance.operation", "Operation")}
              </SortableColumn>
              <SortableColumn id="count" {...layout.columnProps("count")} className="diag-col-stat">
                {t("diagnostics.performance.calls", "Calls")}
              </SortableColumn>
              <SortableColumn id="failed" {...layout.columnProps("failed")} className="diag-col-stat">
                {t("diagnostics.performance.failed", "Failed")}
              </SortableColumn>
              <SortableColumn id="median" {...layout.columnProps("median")} className="diag-col-stat">
                {t("diagnostics.performance.median", "Median")}
              </SortableColumn>
              <SortableColumn id="p95" {...layout.columnProps("p95")} className="diag-col-stat">
                {t("diagnostics.performance.p95", "95th pct")}
              </SortableColumn>
              <SortableColumn id="slowest" {...layout.columnProps("slowest")} className="diag-col-stat">
                {t("diagnostics.performance.slowest", "Slowest")}
              </SortableColumn>
              {showTrend ? (
                <Column id="trend" {...layout.columnProps("trend")} className="react-aria-Column diag-col-trend">
                  <span className="column-head">{t("diagnostics.performance.trend", "Trend")}</span>
                </Column>
              ) : null}
            </TableHeader>
            <TableBody items={items} dependencies={[showTrend, trends, t]}>
              {(s) => {
                const Icon = KIND[s.kind].icon;
                const trend = trends.get(operationKey(s));
                return (
                  <Row id={s.id}>
                    <Cell textValue={s.operation}>
                      <span className="diag-op">
                        <Icon size={14} aria-label={KIND[s.kind].label} className="subtle" />
                        <span className="mono truncate">{s.operation}</span>
                      </span>
                    </Cell>
                    <Cell className="react-aria-Cell num">{formatCount(s.count)}</Cell>
                    <Cell className="react-aria-Cell num">{s.failed ? <span className="diag-bad">{formatCount(s.failed)}</span> : <span className="subtle">0</span>}</Cell>
                    <Cell className="react-aria-Cell num">{formatDuration(s.median)}</Cell>
                    <Cell className="react-aria-Cell num">
                      <span data-slow={s.p95 >= SLOW_MS || undefined} className="diag-ms">
                        {formatDuration(s.p95)}
                      </span>
                    </Cell>
                    <Cell className="react-aria-Cell num">
                      <span data-slow={s.slowest >= SLOW_MS || undefined} className="diag-ms">
                        {formatDuration(s.slowest)}
                      </span>
                    </Cell>
                    {showTrend ? <Cell textValue={t("diagnostics.performance.trend", "Trend")}>{trend ? <TrendLine trend={trend} label={s.operation} /> : null}</Cell> : null}
                  </Row>
                );
              }}
            </TableBody>
          </Table>
        </TableFrame>
      )}
    </Section>
  );
}
/** Links such as /diagnostics?call=42 (from the recent log) open that call, expanded and scrolled into view. */
function CallLog({
  calls: all,
  live,
  onLiveChange,
  initialKind,
  focusCall,
  canOpen,
}: {
  calls: Call[];
  live: boolean;
  onLiveChange: (live: boolean) => void;
  initialKind: KindFilter;
  focusCall: string | null;
  canOpen: boolean;
}) {
  // The list holds still while you read it: new calls wait behind a button unless Live is on, which
  // shows the log as it comes. What it holds is the log as it was when the view opened, when Live
  // went off, or when you last showed the new calls.
  const [held, setHeld] = useState<Call[] | null>(null);
  const [limit, setLimit] = useState(PAGE);
  useEffect(() => {
    // The first calls arrive a beat after the view opens: hold those rather than an empty list. A
    // cleared log lets go of what was held.
    if (held === null && all.length) setHeld(all);
    else if (held?.length && !all.length) setHeld(null);
  }, [all, held]);
  const calls = live || !held ? all : held;
  const heldIds = useMemo(() => new Set(held?.map((c) => c.id)), [held]);
  const waiting = useMemo(() => (live || !held ? 0 : all.reduce((n, c) => (heldIds.has(c.id) ? n : n + 1), 0)), [all, held, heldIds, live]);
  const catchUp = () => setHeld(all);
  const changeLive = (on: boolean) => {
    if (!on) setHeld(all);
    onLiveChange(on);
  };
  const [query, setQuery] = useState("");
  const [kind, setKind] = useState<KindFilter>(initialKind);
  const [show, setShow] = useState<Show>("all");
  // Extensions' calls get a filter of their own while Quayside extensions are on.
  const extensionsOn = useFeature("quayside-extensions") || kind === "extension";
  const t = useT();
  const [open, setOpen] = useState<Call["id"] | null>(null);
  const [focused, setFocused] = useState<string | null>(null);
  const handled = useRef<string | null>(null);

  useEffect(() => {
    if (!focusCall || handled.current === focusCall) return;
    const target = all.find((c) => String(c.id) === focusCall);
    if (!target) return;
    handled.current = focusCall;
    setHeld(all);
    setQuery("");
    setKind("all");
    setShow(failed(target) ? "failed" : "all");
    setOpen(target.id);
    setFocused(focusCall);
  }, [focusCall, all]);

  useEffect(() => {
    if (!focused) return;
    // Focus goes to the row unless the person moves it meanwhile. Where it is a frame from now counts,
    // once a closing popover such as the recent log has handed it back.
    let from: Element | null = null;
    const frame = requestAnimationFrame(() => (from = document.activeElement));
    // Wait for the tab to render so the row doesn't scroll back out of view.
    const scroll = window.setTimeout(() => {
      const row = document.getElementById(`call-row-${focused}`);
      row?.scrollIntoView({ block: "center" });
      focusIfStill(row?.querySelector<HTMLButtonElement>(".diag-toggle"), { from }, { preventScroll: true });
    }, 300);
    const fade = window.setTimeout(() => setFocused(null), 2500);
    return () => {
      cancelAnimationFrame(frame);
      window.clearTimeout(scroll);
      window.clearTimeout(fade);
    };
  }, [focused]);

  const matching = useMemo(
    () =>
      calls.filter(
        (c) =>
          (kind === "all" || c.kind === kind) &&
          (show === "all" || (show === "failed" ? failed(c) : slow(c))) &&
          matches(query, c.operation, c.detail, c.error, c.status, c.output, c.background ? BACKGROUND.label : null),
      ),
    [calls, kind, show, query],
  );
  const shown = useMemo(() => matching.slice(-Math.min(limit, LOG_LIMIT)).reverse(), [matching, limit]);
  const longest = Math.max(SLOW_MS * 2, ...shown.filter((c) => c.kind !== "stream").map((c) => c.durationMs));
  // The calls the expanded row's call made, and the one that made it.
  const family = useMemo(() => {
    const expanded = open === null ? undefined : calls.find((c) => c.id === open);
    return expanded ? traceFamily(calls, expanded) : null;
  }, [calls, open]);
  // Opening a related call clears the filters so its row is on screen, then scrolls to it.
  const openCall = (target: Call) => {
    if (!calls.includes(target)) catchUp();
    setLimit(LOG_LIMIT);
    setQuery("");
    setKind("all");
    setShow("all");
    setOpen(target.id);
    setFocused(String(target.id));
  };
  // Rows keep the same handlers from one read of the log to the next, so only rows that change render.
  const openCallRef = useRef(openCall);
  useLayoutEffect(() => {
    openCallRef.current = openCall;
  });
  const onOpen = useCallback((target: Call) => openCallRef.current(target), []);
  const onToggle = useCallback((id: Call["id"]) => setOpen((current) => (current === id ? null : id)), []);

  return (
    <Section
      className="diag-section"
      id="call-log"
      elementId="diag-call-log"
      titleId="diag-log"
      title={t("diagnostics.callLog.title", "Call log")}
      count={formatCount(matching.length)}
      actions={
        <span className="diag-live">
          {!live && waiting > 0 && (
            <Button size="sm" icon={ArrowUp} onPress={catchUp}>
              {t("diagnostics.callLog.showNew", "Show {{count}} New", { count: waiting })}
            </Button>
          )}
          <span className="diag-live-switch">
            <SwitchControl label={t("diagnostics.callLog.live", "Live")} isSelected={live} onChange={changeLive} />
            <span aria-hidden="true">{t("diagnostics.callLog.live", "Live")}</span>
          </span>
        </span>
      }
    >
      <div className="toolbar diag-toolbar">
        <SearchFilter label={t("diagnostics.callLog.filterCalls", "Filter calls")} value={query} onChange={setQuery} placeholder={t("diagnostics.callLog.filterCommandUrlError", "Filter by command, URL or error…")} />
        <Segmented<KindFilter>
          label={t("diagnostics.callLog.kind", "Kind")}
          value={kind}
          onChange={setKind}
          options={[
            { id: "all", label: t("diagnostics.callLog.all", "All") },
            { id: "command", label: t("diagnostics.callLog.engine", "Engine") },
            { id: "stream", label: t("diagnostics.callLog.streams", "Streams") },
            { id: "http", label: t("diagnostics.callLog.network", "Network") },
            { id: "ipc", label: t("diagnostics.callLog.app", "App") },
            { id: "mcp", label: t("diagnostics.callLog.agents", "Agents") },
            { id: "dockerApi", label: t("diagnostics.callLog.dockerClients", "Docker clients") },
            ...(extensionsOn ? [{ id: "extension" as const, label: t("diagnostics.calls.kind.extensions", "Extensions") }] : []),
          ]}
        />
        <Segmented<Show>
          label={t("diagnostics.callLog.show", "Show")}
          value={show}
          onChange={setShow}
          options={[
            { id: "all", label: t("diagnostics.callLog.everything", "Everything") },
            { id: "failed", label: t("diagnostics.callLog.failed", "Failed") },
            { id: "slow", label: t("diagnostics.callLog.slow", "Slow") },
          ]}
        />
      </div>

      {shown.length === 0 ? (
        calls.length ? (
          <NoResults
            what="calls"
            fact={query.trim() ? <T id="diagnostics.callLog.noResults.query" message="No calls match “{{query}}”." values={{ query: <span className="no-results-query">{query.trim()}</span> }} /> : t("diagnostics.callLog.noResults.filters", "No calls match these filters.")}
            query={query}
            onClear={() => {
              setQuery("");
              setKind("all");
              setShow("all");
            }}
            clearLabel={t("diagnostics.callLog.clearFilters", "Clear Filters")}
          />
        ) : (
          <p className="summary-empty">{t("diagnostics.callLog.callsAppearHereQuayside", "Calls appear here as Quayside works.")}</p>
        )
      ) : (
        <div className="table-frame">
          <table className="diag-log" aria-labelledby="diag-log">
            <thead>
              <tr>
                <th scope="col" className="diag-col-time">
                  {t("diagnostics.callLog.time", "Time")}
                </th>
                <th scope="col">{t("diagnostics.callLog.operation", "Operation")}</th>
                <th scope="col" className="diag-col-ms">
                  {t("diagnostics.callLog.duration", "Duration")}
                </th>
                <th scope="col" className="diag-col-result">
                  {t("diagnostics.callLog.result", "Result")}
                </th>
              </tr>
            </thead>
            <tbody>
              {shown.map((c) => (
                <LogRow
                  key={c.id}
                  call={c}
                  family={open === c.id ? family : null}
                  longest={longest}
                  expanded={open === c.id}
                  focused={focused === String(c.id)}
                  onToggle={onToggle}
                  onOpen={onOpen}
                  canOpen={canOpen}
                />
              ))}
            </tbody>
          </table>
          {matching.length > shown.length && (
            <p className="diag-more subtle">
              {shown.length < LOG_LIMIT ? (
                <Button size="sm" variant="quiet" icon={ChevronDown} onPress={() => setLimit((l) => Math.min(LOG_LIMIT, l + PAGE))}>
                  {t("diagnostics.callLog.showMore", "Show More")}
                </Button>
              ) : null}
              <span>
                {t("diagnostics.callLog.showingLatest", "Showing the latest {{shown}} of {{matching}}.", { shown: shown.length, matching: matching.length })}
                {shown.length >= LOG_LIMIT && <> {t("diagnostics.callLog.narrowFilters", "Narrow the filters, or open the log folder for everything.")}</>}
              </span>
            </p>
          )}
        </div>
      )}
    </Section>
  );
}

/** What a failure's full text is: a command's output, a stack trace from the UI, or an error's details. */
function outputLabel(t: Translate, c: Call) {
  if (c.kind === "command" || c.kind === "stream") return t("diagnostics.output.output", "Output");
  return /^\s+at\s|@\S+:\d+:\d+$|^Component stack:/m.test(c.output ?? "") ? t("diagnostics.output.stack", "Stack trace") : t("diagnostics.output.details", "Details");
}

/**
 * What to do about a failed call: Diagnose hands its facts to the assistant (while AI is on), and
 * Report Bug opens a GitHub issue with the masked details filled in.
 */
function CallHelp({ call: c }: { call: Call }) {
  const t = useT();
  const { active, activeInfo } = useEngine();
  const version = useAppVersion();
  const diagnose = useAssist({ label: t("diagnostics.callHelp.diagnose", "Diagnose"), subject: c.operation, enabled: !!active, input: () => ({ assist: "failure", engine: active!.kind, job: callFacts(c) }) });
  const report = () => {
    const engineVersion = activeInfo && "version" in activeInfo.state ? activeInfo.state.version : null;
    const engine = activeInfo ? `${activeInfo.displayName}${engineVersion ? ` ${engineVersion}` : ""}` : "no engine selected"; // i18n-ignore: the issue is for the maintainers, in English
    const { title, body } = callIssue(c, { version, engine, platform: osName });
    void openUrl(`${REPO_URL}/issues/new?${new URLSearchParams({ title, body })}`);
  };
  return (
    <div className="diag-help">
      <div className="diag-help-actions">
        {diagnose.button}
        <Button size="sm" variant="quiet" icon={Bug} onPress={report}>
          {t("diagnostics.callHelp.reportBug", "Report Bug")}
        </Button>
      </div>
      {diagnose.panel}
    </div>
  );
}

/** The calls a request made, as bars on its own timeline: when each started, how long it took, and where the time went. */
function TraceWaterfall({ parent, children, onOpen }: { parent: Call; children: Call[]; onOpen: (c: Call) => void }) {
  const { spanMs, bars } = waterfall(parent, children);
  return (
    <ol className="diag-waterfall">
      {bars.map(({ call, startMs, left, width }) => {
        const self = call.id === parent.id;
        return (
          <li key={call.id} className="diag-waterfall-row" data-self={self || undefined}>
            {self ? (
              <span className="diag-waterfall-name mono truncate">{call.operation}</span>
            ) : (
              <TraceLink call={call} onOpen={onOpen} />
            )}
            <span className="diag-waterfall-track" aria-hidden="true">
              <span style={{ insetInlineStart: `${left}%`, inlineSize: `${width}%` }} data-failed={failed(call) || undefined} />
            </span>
            <span className="num subtle diag-waterfall-at">{self ? formatDuration(call.durationMs) : `+${formatDuration(startMs)}`}</span>
          </li>
        );
      })}
      <li className="diag-waterfall-scale subtle num" aria-hidden="true">
        <span>
          <span>0</span>
          <span>{formatDuration(spanMs)}</span>
        </span>
      </li>
    </ol>
  );
}

/** Opens the trace in the Aspire dashboard (signed in) or the trace viewer from the settings. */
function OpenTrace({ traceId, spanId }: { traceId: string; spanId: string | null }) {
  const t = useT();
  const { notify } = useActivity();
  const open = () =>
    api.otelOpen(traceId, spanId).catch((e: { message?: string }) => notify({ tone: "danger", title: t("diagnostics.openTrace.couldntOpenTrace", "Couldn't open the trace"), description: e.message ?? String(e) }, "failure"));
  return (
    <Button size="sm" variant="quiet" icon={ExternalLink} onPress={() => void open()}>
      {t("diagnostics.openTrace.openDashboard", "Open in Dashboard")}
    </Button>
  );
}

function TraceLink({ call: c, onOpen }: { call: Call; onOpen: (c: Call) => void }) {
  const Icon = KIND[c.kind].icon;
  return (
    <button type="button" className="diag-trace-link" data-failed={failed(c) || undefined} onClick={() => onOpen(c)}>
      <Icon size={14} aria-label={KIND[c.kind].label} />
      <span className="mono truncate">{c.operation}</span>
      <span className="num subtle">
        {formatDuration(c.durationMs)}
        {failed(c) ? `, ${outcomeLabel(c).text.toLowerCase()}` : ""}
      </span>
    </button>
  );
}

/**
 * One call in the log. Memoized: a new read of the log renders only rows whose call, width or state
 * changed, rather than all fifty.
 */
const LogRow = memo(function LogRow({
  call: c,
  family,
  longest,
  expanded,
  focused,
  onToggle,
  onOpen,
  canOpen,
}: {
  call: Call;
  /** The calls this one made, and the one that made it: given while it's expanded. */
  family: { parent: Call | null; children: Call[] } | null;
  longest: number;
  expanded: boolean;
  focused: boolean;
  onToggle: (id: Call["id"]) => void;
  onOpen: (c: Call) => void;
  canOpen: boolean;
}) {
  const t = useT();
  const k = KIND[c.kind];
  const Icon = k.icon;
  const result = outcomeLabel(c);
  const ResultIcon = result.icon;
  const detailId = `call-${c.id}`;
  return (
    <>
      <tr id={`call-row-${c.id}`} className="diag-row" data-outcome={c.outcome} data-expanded={expanded || undefined} data-focused={focused || undefined}>
        <td className="diag-col-time num" title={formatDateTime(c.at / 1000)}>
          {time.format(c.at)}
        </td>
        <td className="diag-col-op">
          <button type="button" className="diag-toggle" aria-expanded={expanded} aria-controls={expanded ? detailId : undefined} onClick={() => onToggle(c.id)}>
            <ChevronRight size={14} className="diag-chevron" aria-hidden="true" />
            <Icon size={14} aria-label={k.label} className="subtle" />
            <span className="mono truncate">{c.operation}</span>
            {c.background && (
              <>
                <span className="visually-hidden">, </span>
                <span className="tag diag-background" title={BACKGROUND.hint}>
                  {BACKGROUND.label}
                </span>
              </>
            )}
          </button>
        </td>
        <td className="diag-col-ms num">
          <span className="diag-ms" data-slow={slow(c) || undefined}>
            {formatDuration(c.durationMs)}
          </span>
          {c.kind !== "stream" && (
            <span className="diag-bar" aria-hidden="true">
              <span style={{ inlineSize: `${Math.max(2, Math.min(100, (c.durationMs / longest) * 100))}%` }} data-slow={slow(c) || undefined} />
            </span>
          )}
        </td>
        <td className="diag-col-result">
          <span className="lamp" data-tone={result.tone}>
            <ResultIcon className="lamp-icon" size={14} aria-hidden="true" />
            {result.text}
          </span>
        </td>
      </tr>
      {expanded && (
        <tr className="diag-detail-row">
          <td colSpan={4} id={detailId}>
            <dl className="diag-detail">
              <dt>{c.kind === "http" || c.kind === "mcp" || c.kind === "dockerApi" ? t("diagnostics.logRow.request", "Request") : c.kind === "ipc" ? t("diagnostics.logRow.command", "Command") : t("diagnostics.logRow.commandLine", "Command line")}</dt>
              <dd className="diag-detail-code">
                <code className="mono">{c.detail}</code>
                <CopyButton value={c.detail} label={t("diagnostics.logRow.copy", "Copy")} />
              </dd>
              {c.error && (
                <>
                  <dt>{t("diagnostics.logRow.error", "Error")}</dt>
                  <dd className="diag-bad">{c.error}</dd>
                </>
              )}
              {c.status && c.outcome !== "ok" && (
                <>
                  <dt>{c.kind === "command" || c.kind === "stream" ? t("diagnostics.logRow.exitCode", "Exit code") : t("diagnostics.logRow.status", "Status")}</dt>
                  <dd className="num">{c.status}</dd>
                </>
              )}
              {c.output && (
                <>
                  <dt>{outputLabel(t, c)}</dt>
                  <dd className="diag-detail-code">
                    <pre className="detail-block diag-output" tabIndex={0} aria-label={outputLabel(t, c)}>
                      {c.output}
                    </pre>
                    <CopyButton value={c.output} label={t("diagnostics.logRow.copy", "Copy")} />
                  </dd>
                </>
              )}
              <dt>{t("diagnostics.logRow.started", "Started")}</dt>
              <dd className="num">
                {formatDateTime(c.at / 1000)} ({time.format(c.at)})
              </dd>
              <dt>{t("diagnostics.logRow.took", "Took")}</dt>
              <dd className="num">
                {c.kind === "stream"
                  ? t("diagnostics.logRow.durationStream", "{{ms}} ms, the whole time the stream was open", { ms: c.durationMs })
                  : t("diagnostics.logRow.duration", "{{ms}} ms", { ms: c.durationMs })}
              </dd>
              {family?.parent && (
                <>
                  <dt>{t("diagnostics.logRow.calledBy", "Called by")}</dt>
                  <dd>
                    <TraceLink call={family.parent} onOpen={onOpen} />
                  </dd>
                </>
              )}
              {family && family.children.length > 0 && (
                <>
                  <dt>{t("diagnostics.logRow.callsMade", "Calls it made")}</dt>
                  <dd>
                    <TraceWaterfall parent={c} children={family.children} onOpen={onOpen} />
                  </dd>
                </>
              )}
              {c.traceId && (
                <>
                  <dt>{t("diagnostics.logRow.traceId", "Trace ID")}</dt>
                  <dd className="diag-detail-code">
                    <code className="mono">{c.traceId}</code>
                    <CopyButton value={c.traceId} label={t("diagnostics.logRow.copy", "Copy")} />
                    {canOpen && <OpenTrace traceId={c.traceId} spanId={c.spanId ?? null} />}
                  </dd>
                </>
              )}
              {c.background && (
                <>
                  <dt>{BACKGROUND.label}</dt>
                  <dd>{BACKGROUND.hint}</dd>
                </>
              )}
            </dl>
            {failed(c) && <CallHelp call={c} />}
          </td>
        </tr>
      )}
    </>
  );
});

/** Getting help: a shareable bundle, a clean log, or Quayside's own settings back to defaults. */
function Troubleshoot({ onCleared }: { onCleared: () => void }) {
  const t = useT();
  const { activeInfo } = useEngine();
  const { preferences } = usePreferences();
  const { notify } = useActivity();
  const { confirm } = useUi();
  const [busy, setBusy] = useState<"export" | "clear" | "reset" | null>(null);

  const exportBundle = async () => {
    const stamp = new Date().toISOString().slice(0, 16).replace(/[-:T]/g, "").replace(/^(\d{8})/, "$1-");
    const path = await save({ title: t("diagnostics.troubleshoot.saveDiagnostics", "Save diagnostics"), defaultPath: `quayside-diagnostics-${stamp}.zip`, filters: [{ name: t("diagnostics.troubleshoot.zipArchive", "Zip archive"), extensions: ["zip"] }] });
    if (!path) return;
    setBusy("export");
    try {
      const saved = await api.diagnosticsExport(path, activeInfo?.kind ?? null, { preferences, userAgent: navigator.userAgent, screen: `${screen.width}x${screen.height}@${devicePixelRatio}` });
      notify(
        { tone: "ok", title: t("diagnostics.troubleshoot.diagnosticsSaved", "Diagnostics saved"), description: t("diagnostics.troubleshoot.secretsMaskedAttachBug", "Secrets are masked. Attach it to a bug report or share it with someone helping you."), action: { label: t("diagnostics.troubleshoot.showFolder", "Show in Folder"), run: () => void revealItemInDir(saved) } },
        "success",
      );
    } catch (e) {
      notify({ tone: "danger", title: t("diagnostics.troubleshoot.couldntSaveDiagnostics", "Couldn't save diagnostics"), description: (e as Error).message }, "failure");
    } finally {
      setBusy(null);
    }
  };

  const clearLogs = async () => {
    const ok = await confirm({ title: t("diagnostics.troubleshoot.clearQuaysidesLogs", "Clear Quayside's logs?"), body: t("diagnostics.troubleshoot.callLogOnPage", "The call log on this page and the log files from the last week are deleted. Engines and their own logs aren't affected."), confirmLabel: t("diagnostics.troubleshoot.clearLogs", "Clear Logs") });
    if (!ok) return;
    setBusy("clear");
    try {
      await api.diagnosticsClearLogs();
      notify({ tone: "ok", title: t("diagnostics.troubleshoot.logsCleared", "Logs cleared") }, "info");
      onCleared();
    } finally {
      setBusy(null);
    }
  };

  const reset = async () => {
    const ok = await confirm({
      title: t("diagnostics.troubleshoot.resetQuaysideTitle", "Reset Quayside?"),
      body: t("diagnostics.troubleshoot.quaysidesAppearanceNotificationsStartup", "Quayside's appearance, notifications, startup and remembered choices go back to their defaults, and it forgets which engine and registries you used. Your engines, containers, images, volumes and registry sign-ins aren't touched."),
      confirmLabel: t("diagnostics.troubleshoot.resetQuayside", "Reset Quayside"),
    });
    if (!ok) return;
    setBusy("reset");
    try {
      await api.resetQuayside();
      removeKeys("quayside.");
      window.location.reload();
    } catch (e) {
      setBusy(null);
      notify({ tone: "danger", title: t("diagnostics.troubleshoot.couldntResetQuayside", "Couldn't reset Quayside"), description: (e as Error).message }, "failure");
    }
  };

  return (
    <Section className="diag-section" id="troubleshoot" titleId="diag-troubleshoot" title={t("diagnostics.troubleshoot.title", "Troubleshoot")}>
      <ul className="diag-tools">
        <li className="diag-tool">
          <span className="diag-tool-text">
            <strong>{t("diagnostics.troubleshoot.diagnosticsBundle", "Diagnostics bundle")}</strong>
            <span>{t("diagnostics.troubleshoot.zipVersionsEngineDetails", "A zip with versions, engine details, health checks and recent calls, secrets masked, for a bug report.")}</span>
          </span>
          <Button icon={PackageOpen} isPending={busy === "export"} isDisabled={busy !== null} onPress={() => void exportBundle()}>
            {t("diagnostics.troubleshoot.export", "Export…")}
          </Button>
        </li>
        <li className="diag-tool">
          <span className="diag-tool-text">
            <strong>{t("diagnostics.troubleshoot.quaysidesLogs", "Quayside's logs")}</strong>
            <span>{t("diagnostics.troubleshoot.startFreshBeforeReproducing", "Start fresh before reproducing a problem.")}</span>
          </span>
          <Button icon={Eraser} isPending={busy === "clear"} isDisabled={busy !== null} onPress={() => void clearLogs()}>
            {t("diagnostics.troubleshoot.clearLogs", "Clear Logs")}
          </Button>
        </li>
        <li className="diag-tool">
          <span className="diag-tool-text">
            <strong>{t("diagnostics.troubleshoot.resetQuayside", "Reset Quayside")}</strong>
            <span>{t("diagnostics.troubleshoot.settingsRememberedChoicesBack", "Settings and remembered choices back to defaults. Your containers and data stay put.")}</span>
          </span>
          <Button icon={RotateCcw} isPending={busy === "reset"} isDisabled={busy !== null} onPress={() => void reset()}>
            {t("diagnostics.troubleshoot.reset", "Reset…")}
          </Button>
        </li>
      </ul>
    </Section>
  );
}
