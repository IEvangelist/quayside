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
  Pause,
  Play,
  RefreshCw,
  RotateCcw,
  TriangleExclamationPoint,
  type LucideIcon,
} from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { useNavigate, useSearchParams } from "react-router";
import { Cell, Row, Table, TableBody, TableHeader, type SortDescriptor } from "react-aria-components";
import { CopyButton } from "../components/DetailLayout";
import { Banner, Button, SearchFilter, Segmented } from "../components/ui";
import { api } from "../lib/api";
import { callFacts, callIssue, formatDuration, operationStats, traceFamily, useCalls, waterfall, type Call, type CallKind, type HealthCheck, type HealthStatus } from "../lib/diagnostics";
import { OtelSection } from "../components/OtelSection";
import { useAssist } from "../components/ai/Assist";
import { useAppVersion } from "../components/Splash";
import { REPO_URL } from "../components/TitleBar";
import { osName } from "../lib/platform";
import { useActivity } from "../lib/activity";
import { useEngine } from "../lib/engine";
import { usePreferences } from "../lib/preferences";
import { removeKeys } from "../lib/storage";
import { useUi } from "../lib/ui";
import { formatCount, formatDateTime, pluralize } from "../lib/format";
import { matches, SortableColumn, sortBy, TableFrame } from "../lib/list";
import { Section } from "../components/Section";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";
import { callTime, failed, KIND, outcomeLabel, slow, SLOW_MS } from "../components/calls";
import { PageHeading } from "../components/PageHeading";

const PERF_COLUMNS: ColumnSpec[] = [
  { id: "operation", min: 200, max: 520, grow: 1 },
  ...["count", "failed", "median", "p95", "slowest"].map((id) => ({ id, min: 64, max: 140 })),
];

const HEALTH: Record<HealthStatus, { icon: LucideIcon; tone: string; word: string }> = {
  ok: { icon: CircleCheck, tone: "ok", word: "Healthy" },
  warn: { icon: TriangleExclamationPoint, tone: "warn", word: "Needs attention" },
  error: { icon: CircleX, tone: "danger", word: "Failing" },
  info: { icon: Info, tone: "info", word: "Info" },
};

const LOG_LIMIT = 250;

type KindFilter = "all" | CallKind;
type Show = "all" | "failed" | "slow";

/** Links such as /diagnostics?calls=mcp (from the AI page) open the call log filtered to that kind. */
const KINDS: KindFilter[] = ["all", "command", "stream", "http", "ipc", "mcp", "dockerApi"];

const time = callTime;

export function DiagnosticsPage() {
  const { activeInfo } = useEngine();
  const [paused, setPaused] = useState(false);
  const { calls, clear } = useCalls(api.diagnosticsCalls, paused);
  const health = useQuery({
    queryKey: ["diagnostics", "health", activeInfo?.kind ?? null],
    queryFn: () => api.diagnosticsHealth(activeInfo?.kind ?? null),
    staleTime: Infinity,
  });
  const failures = useMemo(() => calls.filter(failed).length, [calls]);
  const [params] = useSearchParams();
  const navigate = useNavigate();
  const wanted = params.get("calls") as KindFilter | null;
  const initialKind = wanted && KINDS.includes(wanted) ? wanted : "all";
  useEffect(() => {
    if (initialKind === "all") return;
    const id = window.setTimeout(() => {
      const main = document.getElementById("main");
      const log = document.getElementById("diag-call-log");
      if (main && log) main.scrollTo({ top: log.getBoundingClientRect().top - main.getBoundingClientRect().top + main.scrollTop - 16 });
    }, 300);
    return () => window.clearTimeout(id);
  }, [initialKind]);
  const since = calls[0]?.at;

  return (
    <div className="page diag">
      <header className="page-header">
        <div className="page-title">
          <PageHeading>Diagnostics</PageHeading>
          <span className="page-meta">
            {calls.length ? `${pluralize(calls.length, "call")} since ${formatDateTime(since / 1000)}${failures ? ` · ${formatCount(failures)} failed` : ""}` : "Recording"}
          </span>
        </div>
        <div className="header-actions">
          <Button variant="quiet" icon={ListChecks} onPress={() => navigate("/compatibility")}>
            Engine Compatibility
          </Button>
          <Button variant="quiet" icon={FolderOpen} onPress={() => void api.diagnosticsOpenLogs()}>
            Open Log Folder
          </Button>
          <Button icon={RefreshCw} isPending={health.isFetching} onPress={() => void health.refetch()}>
            Run Checks
          </Button>
        </div>
      </header>
      <p className="diag-intro">What Quayside is doing under the hood: every engine command, registry request and app call, how long it took and how it ended. It stays on this computer unless you send it to an OpenTelemetry collector.</p>

      <Section className="diag-section" id="health" titleId="diag-health" title="Health">
        {health.error ? (
          <Banner tone="danger" icon={TriangleExclamationPoint} title="Couldn't run the checks">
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

      <OtelSection />

      <Performance calls={calls} />

      <CallLog calls={calls} paused={paused} onPause={() => setPaused((p) => !p)} initialKind={initialKind} focusCall={params.get("call")} />
    </div>
  );
}

function HealthTile({ check, stale }: { check: HealthCheck; stale: boolean }) {
  const h = HEALTH[check.status];
  const Icon = h.icon;
  return (
    <li className="diag-check" data-status={check.status} data-stale={stale || undefined}>
      <span className="diag-check-head">
        <span className="lamp" data-tone={h.tone}>
          <Icon className="lamp-icon" size={15} aria-hidden="true" />
          <span className="diag-check-label">{check.label}</span>
          <span className="visually-hidden">: {h.word}</span>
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

function Performance({ calls }: { calls: Call[] }) {
  const [sort, setSort] = useState<SortDescriptor>({ column: "p95", direction: "descending" });
  const stats = useMemo(() => operationStats(calls.filter((c) => c.kind !== "stream")), [calls]);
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

  return (
    <Section
      className="diag-section"
      id="performance"
      titleId="diag-perf"
      title="Performance"
      count={stats.length}
      actions={<span className="subtle diag-hint">Streams are left out; they run as long as you watch them.</span>}
    >
      {rows.length === 0 ? (
        <p className="summary-empty">Timings appear here as Quayside works.</p>
      ) : (
        <TableFrame ref={layout.ref} className="diag-perf" {...layout.containerProps}>
          <Table aria-labelledby="diag-perf" className="table" sortDescriptor={sort} onSortChange={setSort}>
            <TableHeader>
              <SortableColumn id="operation" isRowHeader {...layout.columnProps("operation")} className="diag-col-operation">
                Operation
              </SortableColumn>
              <SortableColumn id="count" {...layout.columnProps("count")} className="diag-col-stat">
                Calls
              </SortableColumn>
              <SortableColumn id="failed" {...layout.columnProps("failed")} className="diag-col-stat">
                Failed
              </SortableColumn>
              <SortableColumn id="median" {...layout.columnProps("median")} className="diag-col-stat">
                Median
              </SortableColumn>
              <SortableColumn id="p95" {...layout.columnProps("p95")} className="diag-col-stat">
                95th pct
              </SortableColumn>
              <SortableColumn id="slowest" {...layout.columnProps("slowest")} className="diag-col-stat">
                Slowest
              </SortableColumn>
            </TableHeader>
            <TableBody items={rows.map((r) => ({ ...r, id: `${r.kind}:${r.operation}` }))}>
              {(s) => {
                const Icon = KIND[s.kind].icon;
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
function CallLog({ calls, paused, onPause, initialKind, focusCall }: { calls: Call[]; paused: boolean; onPause: () => void; initialKind: KindFilter; focusCall: string | null }) {
  const [query, setQuery] = useState("");
  const [kind, setKind] = useState<KindFilter>(initialKind);
  const [show, setShow] = useState<Show>("all");
  const [open, setOpen] = useState<Call["id"] | null>(null);
  const [focused, setFocused] = useState<string | null>(null);
  const handled = useRef<string | null>(null);

  useEffect(() => {
    if (!focusCall || handled.current === focusCall) return;
    const target = calls.find((c) => String(c.id) === focusCall);
    if (!target) return;
    handled.current = focusCall;
    setQuery("");
    setKind("all");
    setShow(failed(target) ? "failed" : "all");
    setOpen(target.id);
    setFocused(focusCall);
  }, [focusCall, calls]);

  useEffect(() => {
    if (!focused) return;
    // Wait for the health tiles above to settle so the row doesn't scroll back out of view.
    const scroll = window.setTimeout(() => {
      const row = document.getElementById(`call-row-${focused}`);
      row?.scrollIntoView({ block: "center" });
      row?.querySelector<HTMLButtonElement>(".diag-toggle")?.focus({ preventScroll: true });
    }, 300);
    const fade = window.setTimeout(() => setFocused(null), 2500);
    return () => {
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
          matches(query, c.operation, c.detail, c.error, c.status, c.output),
      ),
    [calls, kind, show, query],
  );
  const shown = matching.slice(-LOG_LIMIT).reverse();
  const longest = Math.max(SLOW_MS * 2, ...shown.filter((c) => c.kind !== "stream").map((c) => c.durationMs));
  // Opening a related call clears the filters so its row is on screen, then scrolls to it.
  const openCall = (target: Call) => {
    setQuery("");
    setKind("all");
    setShow("all");
    setOpen(target.id);
    setFocused(String(target.id));
  };

  return (
    <Section
      className="diag-section"
      id="call-log"
      elementId="diag-call-log"
      titleId="diag-log"
      title="Call log"
      count={formatCount(matching.length)}
      actions={
        <Button size="sm" variant="quiet" icon={paused ? Play : Pause} onPress={onPause}>
          {paused ? "Resume" : "Pause"}
        </Button>
      }
    >
      <div className="toolbar diag-toolbar">
        <SearchFilter label="Filter calls" value={query} onChange={setQuery} placeholder="Filter by command, URL or error…" />
        <Segmented<KindFilter>
          label="Kind"
          value={kind}
          onChange={setKind}
          options={[
            { id: "all", label: "All" },
            { id: "command", label: "Engine" },
            { id: "stream", label: "Streams" },
            { id: "http", label: "Network" },
            { id: "ipc", label: "App" },
            { id: "mcp", label: "Agents" },
            { id: "dockerApi", label: "Docker clients" },
          ]}
        />
        <Segmented<Show>
          label="Show"
          value={show}
          onChange={setShow}
          options={[
            { id: "all", label: "Everything" },
            { id: "failed", label: "Failed" },
            { id: "slow", label: "Slow" },
          ]}
        />
      </div>

      {shown.length === 0 ? (
        calls.length ? (
          <NoResults
            what="calls"
            query={query}
            onClear={() => {
              setQuery("");
              setKind("all");
              setShow("all");
            }}
            clearLabel="Clear Filters"
          />
        ) : (
          <p className="summary-empty">Calls appear here as Quayside works.</p>
        )
      ) : (
        <div className="table-frame">
          <table className="diag-log" aria-labelledby="diag-log">
            <thead>
              <tr>
                <th scope="col" className="diag-col-time">
                  Time
                </th>
                <th scope="col">Operation</th>
                <th scope="col" className="diag-col-ms">
                  Duration
                </th>
                <th scope="col" className="diag-col-result">
                  Result
                </th>
              </tr>
            </thead>
            <tbody>
              {shown.map((c) => (
                <LogRow
                  key={c.id}
                  call={c}
                  calls={calls}
                  longest={longest}
                  expanded={open === c.id}
                  focused={focused === String(c.id)}
                  onToggle={() => setOpen(open === c.id ? null : c.id)}
                  onOpen={openCall}
                />
              ))}
            </tbody>
          </table>
          {matching.length > LOG_LIMIT && (
            <p className="diag-more subtle">
              Showing the latest {formatCount(LOG_LIMIT)} of {formatCount(matching.length)}. Narrow the filters, or open the log folder for everything.
            </p>
          )}
        </div>
      )}
    </Section>
  );
}

/** What a failure's full text is: a command's output, a stack trace from the UI, or an error's details. */
function outputLabel(c: Call) {
  if (c.kind === "command" || c.kind === "stream") return "Output";
  return /^\s+at\s|@\S+:\d+:\d+$|^Component stack:/m.test(c.output ?? "") ? "Stack trace" : "Details";
}

/**
 * What to do about a failed call: Diagnose hands its facts to the assistant (while AI is on), and
 * Report Bug opens a GitHub issue with the masked details filled in.
 */
function CallHelp({ call: c }: { call: Call }) {
  const { active, activeInfo } = useEngine();
  const version = useAppVersion();
  const diagnose = useAssist({ label: "Diagnose", subject: c.operation, enabled: !!active, input: () => ({ assist: "failure", engine: active!.kind, job: callFacts(c) }) });
  const report = () => {
    const engineVersion = activeInfo && "version" in activeInfo.state ? activeInfo.state.version : null;
    const engine = activeInfo ? `${activeInfo.displayName}${engineVersion ? ` ${engineVersion}` : ""}` : "no engine selected";
    const { title, body } = callIssue(c, { version, engine, platform: osName });
    void openUrl(`${REPO_URL}/issues/new?${new URLSearchParams({ title, body })}`);
  };
  return (
    <div className="diag-help">
      <div className="diag-help-actions">
        {diagnose.button}
        <Button size="sm" variant="quiet" icon={Bug} onPress={report}>
          Report Bug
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

function LogRow({
  call: c,
  calls,
  longest,
  expanded,
  focused,
  onToggle,
  onOpen,
}: {
  call: Call;
  calls: Call[];
  longest: number;
  expanded: boolean;
  focused: boolean;
  onToggle: () => void;
  onOpen: (c: Call) => void;
}) {
  const k = KIND[c.kind];
  const Icon = k.icon;
  const result = outcomeLabel(c);
  const ResultIcon = result.icon;
  const detailId = `call-${c.id}`;
  const family = expanded ? traceFamily(calls, c) : null;
  return (
    <>
      <tr id={`call-row-${c.id}`} className="diag-row" data-outcome={c.outcome} data-expanded={expanded || undefined} data-focused={focused || undefined}>
        <td className="diag-col-time num" title={formatDateTime(c.at / 1000)}>
          {time.format(c.at)}
        </td>
        <td className="diag-col-op">
          <button type="button" className="diag-toggle" aria-expanded={expanded} aria-controls={expanded ? detailId : undefined} onClick={onToggle}>
            <ChevronRight size={14} className="diag-chevron" aria-hidden="true" />
            <Icon size={14} aria-label={k.label} className="subtle" />
            <span className="mono truncate">{c.operation}</span>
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
              <dt>{c.kind === "http" || c.kind === "mcp" || c.kind === "dockerApi" ? "Request" : c.kind === "ipc" ? "Command" : "Command line"}</dt>
              <dd className="diag-detail-code">
                <code className="mono">{c.detail}</code>
                <CopyButton value={c.detail} label="Copy" />
              </dd>
              {c.error && (
                <>
                  <dt>Error</dt>
                  <dd className="diag-bad">{c.error}</dd>
                </>
              )}
              {c.status && c.outcome !== "ok" && (
                <>
                  <dt>{c.kind === "command" || c.kind === "stream" ? "Exit code" : "Status"}</dt>
                  <dd className="num">{c.status}</dd>
                </>
              )}
              {c.output && (
                <>
                  <dt>{outputLabel(c)}</dt>
                  <dd className="diag-detail-code">
                    <pre className="detail-block diag-output" tabIndex={0} aria-label={outputLabel(c)}>
                      {c.output}
                    </pre>
                    <CopyButton value={c.output} label="Copy" />
                  </dd>
                </>
              )}
              <dt>Started</dt>
              <dd className="num">
                {formatDateTime(c.at / 1000)} ({time.format(c.at)})
              </dd>
              <dt>Took</dt>
              <dd className="num">
                {c.durationMs.toLocaleString()} ms{c.kind === "stream" ? ", the whole time the stream was open" : ""}
              </dd>
              {family?.parent && (
                <>
                  <dt>Called by</dt>
                  <dd>
                    <TraceLink call={family.parent} onOpen={onOpen} />
                  </dd>
                </>
              )}
              {family && family.children.length > 0 && (
                <>
                  <dt>Calls it made</dt>
                  <dd>
                    <TraceWaterfall parent={c} children={family.children} onOpen={onOpen} />
                  </dd>
                </>
              )}
              {c.traceId && (
                <>
                  <dt>Trace ID</dt>
                  <dd className="diag-detail-code">
                    <code className="mono">{c.traceId}</code>
                    <CopyButton value={c.traceId} label="Copy" />
                  </dd>
                </>
              )}
            </dl>
            {failed(c) && <CallHelp call={c} />}
          </td>
        </tr>
      )}
    </>
  );
}


/** Getting help: a shareable bundle, a clean log, or Quayside's own settings back to defaults. */
function Troubleshoot({ onCleared }: { onCleared: () => void }) {
  const { activeInfo } = useEngine();
  const { preferences } = usePreferences();
  const { notify } = useActivity();
  const { confirm } = useUi();
  const [busy, setBusy] = useState<"export" | "clear" | "reset" | null>(null);

  const exportBundle = async () => {
    const stamp = new Date().toISOString().slice(0, 16).replace(/[-:T]/g, "").replace(/^(\d{8})/, "$1-");
    const path = await save({ title: "Save diagnostics", defaultPath: `quayside-diagnostics-${stamp}.zip`, filters: [{ name: "Zip archive", extensions: ["zip"] }] });
    if (!path) return;
    setBusy("export");
    try {
      const saved = await api.diagnosticsExport(path, activeInfo?.kind ?? null, { preferences, userAgent: navigator.userAgent, screen: `${screen.width}x${screen.height}@${devicePixelRatio}` });
      notify(
        { tone: "ok", title: "Diagnostics saved", description: "Secrets are masked. Attach it to a bug report or share it with someone helping you.", action: { label: "Show in Folder", run: () => void revealItemInDir(saved) } },
        "success",
      );
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't save diagnostics", description: (e as Error).message }, "failure");
    } finally {
      setBusy(null);
    }
  };

  const clearLogs = async () => {
    const ok = await confirm({ title: "Clear Quayside's logs?", body: "The call log on this page and the log files from the last week are deleted. Engines and their own logs aren't affected.", confirmLabel: "Clear Logs" });
    if (!ok) return;
    setBusy("clear");
    try {
      await api.diagnosticsClearLogs();
      notify({ tone: "ok", title: "Logs cleared" }, "info");
      onCleared();
    } finally {
      setBusy(null);
    }
  };

  const reset = async () => {
    const ok = await confirm({
      title: "Reset Quayside?",
      body: "Quayside's appearance, notifications, startup and remembered choices go back to their defaults, and it forgets which engine and registries you used. Your engines, containers, images, volumes and registry sign-ins aren't touched.",
      confirmLabel: "Reset Quayside",
    });
    if (!ok) return;
    setBusy("reset");
    try {
      await api.resetQuayside();
      removeKeys("quayside.");
      window.location.reload();
    } catch (e) {
      setBusy(null);
      notify({ tone: "danger", title: "Couldn't reset Quayside", description: (e as Error).message }, "failure");
    }
  };

  return (
    <Section className="diag-section" id="troubleshoot" titleId="diag-troubleshoot" title="Troubleshoot">
      <ul className="diag-tools">
        <li className="diag-tool">
          <span className="diag-tool-text">
            <strong>Diagnostics bundle</strong>
            <span>A zip with versions, engine details, health checks and recent calls, secrets masked, for a bug report.</span>
          </span>
          <Button icon={PackageOpen} isPending={busy === "export"} isDisabled={busy !== null} onPress={() => void exportBundle()}>
            Export…
          </Button>
        </li>
        <li className="diag-tool">
          <span className="diag-tool-text">
            <strong>Quayside's logs</strong>
            <span>Start fresh before reproducing a problem.</span>
          </span>
          <Button icon={Eraser} isPending={busy === "clear"} isDisabled={busy !== null} onPress={() => void clearLogs()}>
            Clear Logs
          </Button>
        </li>
        <li className="diag-tool">
          <span className="diag-tool-text">
            <strong>Reset Quayside</strong>
            <span>Settings and remembered choices back to defaults. Your containers and data stay put.</span>
          </span>
          <Button icon={RotateCcw} isPending={busy === "reset"} isDisabled={busy !== null} onPress={() => void reset()}>
            Reset…
          </Button>
        </li>
      </ul>
    </Section>
  );
}
