import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Check, CircleCheck, CircleSlash, CircleX, ExternalLink, KeyRound, LoaderCircle, Play, PlugZap, Save, Square, Trash2, TriangleExclamationPoint } from "lucide-react";
import { useEffect, useState } from "react";
import { Checkbox, Input, TextField } from "react-aria-components";
import { api, toEngineError } from "../lib/api";
import { useActivity } from "../lib/activity";
import type { DashboardStatus, OtelMinute, OtelSettings, OtelSource, OtelStatus } from "../lib/diagnostics";
import { useEngine } from "../lib/engine";
import { formatDateTime } from "../lib/format";
import { useT, type Translate } from "../lib/i18n";
import { OTEL_QUERY_KEY, useOtelStatus } from "../lib/otel";
import { dashboardQueryKey } from "../lib/otelTrace";
import { Section } from "./Section";
import { Banner, Button } from "./ui";
import { SwitchControl } from "./pageControls";

const signals = (t: Translate): { key: "traces" | "metrics" | "logs"; label: string }[] => [
  { key: "traces", label: t("otelSection.signals.traces", "Traces") },
  { key: "metrics", label: t("otelSection.signals.metrics", "Metrics") },
  { key: "logs", label: t("otelSection.signals.logs", "Logs of failures") },
];

const sources = (t: Translate): { id: OtelSource; label: string }[] => [
  { id: "command", label: t("otelSection.sources.command", "Engine commands") },
  { id: "stream", label: t("otelSection.sources.stream", "Streams") },
  { id: "http", label: t("otelSection.sources.http", "Network requests") },
  { id: "dockerApi", label: t("otelSection.sources.dockerApi", "Docker clients") },
  { id: "mcp", label: t("otelSection.sources.mcp", "Agents") },
  { id: "ipc", label: t("otelSection.sources.ipc", "Quayside's own work") },
  { id: "ui", label: t("otelSection.sources.ui", "App calls") },
];

function Tick({ label, isSelected, isDisabled, onChange }: { label: string; isSelected: boolean; isDisabled?: boolean; onChange: (v: boolean) => void }) {
  return (
    <Checkbox className="checkbox" isSelected={isSelected} isDisabled={isDisabled} onChange={onChange}>
      {({ isSelected: on }) => (
        <>
          <span className="checkbox-box" aria-hidden="true">
            {on && <Check size={12} strokeWidth={3} />}
          </span>
          {label}
        </>
      )}
    </Checkbox>
  );
}

/** Spans sent each minute for the last half hour, with the minutes the collector couldn't be reached marked. */
export function ExportHistory({ history }: { history: OtelMinute[] }) {
  const t = useT();
  const max = Math.max(1, ...history.map((m) => m.sent));
  const sent = history.reduce((n, m) => n + m.sent, 0);
  const away = history.filter((m) => m.failures > 0).length;
  const dropped = history.reduce((n, m) => n + m.dropped, 0);
  const minutes = t("otelSection.history.minutes", { one: "{{count}} minute", other: "{{count}} minutes" }, { count: away });
  const summary = away
    ? dropped
      ? t(
          "otelSection.history.summaryAwayDropped",
          {
            one: "Last 30 minutes: {{count}} span sent, the collector couldn't be reached in {{minutes}}, {{dropped}} dropped.",
            other: "Last 30 minutes: {{count}} spans sent, the collector couldn't be reached in {{minutes}}, {{dropped}} dropped.",
          },
          { count: sent, minutes, dropped },
        )
      : t(
          "otelSection.history.summaryAway",
          { one: "Last 30 minutes: {{count}} span sent, the collector couldn't be reached in {{minutes}}.", other: "Last 30 minutes: {{count}} spans sent, the collector couldn't be reached in {{minutes}}." },
          { count: sent, minutes },
        )
    : dropped
      ? t("otelSection.history.summaryDropped", { one: "Last 30 minutes: {{count}} span sent, {{dropped}} dropped.", other: "Last 30 minutes: {{count}} spans sent, {{dropped}} dropped." }, { count: sent, dropped })
      : t("otelSection.history.summary", { one: "Last 30 minutes: {{count}} span sent.", other: "Last 30 minutes: {{count}} spans sent." }, { count: sent });
  const width = 100 / Math.max(1, history.length);
  return (
    <figure className="otel-history">
      <svg viewBox="0 0 100 24" preserveAspectRatio="none" role="img" aria-label={summary}>
        <title>{summary}</title>
        {history.map((m, i) =>
          m.failures > 0 ? (
            <rect key={m.at} className="otel-history-away" x={i * width + width * 0.15} y={0} width={width * 0.7} height={24} />
          ) : m.sent > 0 ? (
            <rect key={m.at} className="otel-history-sent" x={i * width + width * 0.15} y={24 - Math.max(1.5, (m.sent / max) * 24)} width={width * 0.7} height={Math.max(1.5, (m.sent / max) * 24)} />
          ) : null,
        )}
      </svg>
      <figcaption className="otel-history-scale subtle num">
        <span>{t("otelSection.history.start", "30 min ago")}</span>
        {away > 0 && (
          <span className="otel-history-key">
            <span className="otel-history-swatch" aria-hidden="true" />
            {t("otelSection.history.away", "Couldn't reach the collector")}
          </span>
        )}
        <span>{t("otelSection.history.now", "Now")}</span>
      </figcaption>
    </figure>
  );
}

function DashboardLamp({ status, otel, pending }: { status: DashboardStatus | undefined; otel: OtelStatus; pending: boolean }) {
  const t = useT();
  if (pending)
    return (
      <span className="lamp" data-tone="info">
        <LoaderCircle className="lamp-icon lamp-spin" size={14} aria-hidden="true" />
        {t("otelSection.lamp.starting", "Starting")}
      </span>
    );
  if (status?.state === "running" && otel.settings.dashboard && otel.active)
    return otel.lastError ? (
      <span className="lamp" data-tone="warn">
        <TriangleExclamationPoint className="lamp-icon" size={14} aria-hidden="true" />
        {t("otelSection.lamp.notAnswering", "Running, not answering")}
      </span>
    ) : (
      <span className="lamp" data-tone="ok">
        <CircleCheck className="lamp-icon" size={14} aria-hidden="true" />
        {t("otelSection.lamp.receiving", "Running and receiving")}
      </span>
    );
  if (status?.state === "running")
    return (
      <span className="lamp" data-tone="info">
        <CircleCheck className="lamp-icon" size={14} aria-hidden="true" />
        {t("otelSection.lamp.running", "Running")}
      </span>
    );
  return (
    <span className="lamp" data-tone="idle">
      <CircleSlash className="lamp-icon" size={14} aria-hidden="true" />
      {status?.state === "stopped" ? t("otelSection.lamp.stopped", "Stopped") : t("otelSection.lamp.notSetUp", "Not set up")}
    </span>
  );
}

/**
 * OpenTelemetry: the Aspire dashboard Quayside runs for its own telemetry comes first, with what it
 * received lately. A collector of your own and the choice of what to send sit below.
 */
export function OtelSection() {
  const t = useT();
  const status = useOtelStatus(3000);
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const { active, activeInfo } = useEngine();
  const engine = active?.kind ?? null;
  const dashboard = useQuery({
    queryKey: dashboardQueryKey(engine),
    queryFn: () => api.dashboardStatus(engine!),
    enabled: !!engine,
    refetchInterval: 10_000,
  });
  const [endpoint, setEndpoint] = useState("");
  const [viewer, setViewer] = useState("");
  const [headers, setHeaders] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const [busy, setBusy] = useState<"save" | "test" | "headers" | "start" | "stop" | null>(null);
  const s = status.data;
  const savedEndpoint = s?.settings.endpoint;
  const savedViewer = s?.settings.viewer;

  useEffect(() => {
    if (savedEndpoint !== undefined) setEndpoint(savedEndpoint);
  }, [savedEndpoint]);
  useEffect(() => {
    if (savedViewer !== undefined) setViewer(savedViewer);
  }, [savedViewer]);

  if (!s) return null;

  const apply = (next: OtelStatus) => queryClient.setQueryData(OTEL_QUERY_KEY, next);
  const refresh = () => {
    void queryClient.invalidateQueries({ queryKey: OTEL_QUERY_KEY });
    void dashboard.refetch();
  };
  const save = async (change: Partial<OtelSettings>) => {
    setBusy("save");
    setProblem(null);
    try {
      apply(await api.otelSave({ ...s.settings, ...change }));
    } catch (e) {
      setProblem(toEngineError(e).message);
    } finally {
      setBusy(null);
    }
  };
  const run = async (what: "start" | "stop") => {
    if (!engine) return;
    setBusy(what);
    try {
      await (what === "start" ? api.dashboardStart(engine) : api.dashboardStop(engine));
      if (what === "start")
        notify(
          {
            tone: "ok",
            title: t("otelSection.dashboard.started.title", "Aspire dashboard is running"),
            description: t("otelSection.dashboard.started.description", "Quayside sends it everything on this page. Open it to see traces, logs and metrics."),
          },
          "success",
        );
    } catch (e) {
      notify(
        {
          tone: "danger",
          title: what === "start" ? t("otelSection.dashboard.startFailed", "Couldn't start the Aspire dashboard") : t("otelSection.dashboard.stopFailed", "Couldn't stop the Aspire dashboard"),
          description: toEngineError(e).message,
        },
        "failure",
      );
    } finally {
      setBusy(null);
      refresh();
    }
  };
  const test = async () => {
    setBusy("test");
    try {
      notify({ tone: "ok", title: t("otelSection.test.reached", "Collector reached"), description: await api.otelTest() }, "success");
    } catch (e) {
      notify({ tone: "danger", title: t("otelSection.test.failed", "Couldn't reach the collector"), description: toEngineError(e).message }, "failure");
    } finally {
      setBusy(null);
    }
  };
  const saveHeaders = async (value: string) => {
    setBusy("headers");
    setProblem(null);
    try {
      apply(await api.otelHeadersSave(value));
      setHeaders("");
    } catch (e) {
      setProblem(toEngineError(e).message);
    } finally {
      setBusy(null);
    }
  };
  const toggleSource = (id: OtelSource, on: boolean) => void save({ sources: on ? [...s.settings.sources, id] : s.settings.sources.filter((x) => x !== id) });

  const running = dashboard.data?.state === "running";
  const toDashboard = s.settings.dashboard && s.active;
  const custom = s.active && !s.settings.dashboard;
  const endpointChanged = endpoint.trim() !== s.settings.endpoint;
  const viewerChanged = viewer.trim() !== s.settings.viewer;
  const engineName = activeInfo?.displayName;

  return (
    <div className="otel">
      {s.fromEnvironment && (
        <Banner tone="info" icon={PlugZap} title={t("otelSection.environment.title", "Set by {{variable}}", { variable: "OTEL_EXPORTER_OTLP_ENDPOINT" })}>
          {t("otelSection.environment.body", "Quayside sends to {{endpoint}} while that variable is set, whatever you choose here.", { endpoint: s.endpoint })}
        </Banner>
      )}

      <section className="otel-hero" aria-labelledby="otel-dashboard">
        <div className="otel-hero-head">
          <div className="otel-hero-title">
            <h2 id="otel-dashboard">{t("otelSection.dashboard.title", "Aspire dashboard")}</h2>
            <DashboardLamp status={dashboard.data} otel={s} pending={busy === "start"} />
          </div>
          <div className="otel-hero-actions">
            {running && toDashboard ? (
              <>
                <Button
                  variant="primary"
                  icon={ExternalLink}
                  onPress={() => void api.otelOpen(null, null).catch((e) => notify({ tone: "danger", title: t("otelSection.dashboard.openFailed", "Couldn't open the dashboard"), description: toEngineError(e).message }, "failure"))}
                >
                  {t("otelSection.dashboard.open", "Open Dashboard")}
                </Button>
                <Button variant="quiet" icon={Square} isPending={busy === "stop"} isDisabled={busy !== null} onPress={() => void run("stop")}>
                  {t("otelSection.dashboard.stop", "Stop")}
                </Button>
              </>
            ) : (
              <Button variant="primary" icon={Play} isPending={busy === "start"} isDisabled={!engine || busy !== null || s.fromEnvironment} onPress={() => void run("start")}>
                {running ? t("otelSection.dashboard.sendTo", "Send to Dashboard") : t("otelSection.dashboard.start", "Start Dashboard")}
              </Button>
            )}
          </div>
        </div>
        <p className="otel-hero-text">
          {engine
            ? engineName != null
              ? t(
                  "otelSection.dashboard.text",
                  "Quayside runs Microsoft's Aspire dashboard on {{engine}} and sends it everything it records: a trace for every call, with the engine commands each request caused, logs of failures, and metrics for calls and your containers.",
                  { engine: engineName },
                )
              : t(
                  "otelSection.dashboard.textAnyEngine",
                  "Quayside runs Microsoft's Aspire dashboard on your engine and sends it everything it records: a trace for every call, with the engine commands each request caused, logs of failures, and metrics for calls and your containers.",
                )
            : t("otelSection.dashboard.noEngine", "Choose an engine first. Quayside runs the Aspire dashboard as a container on it.")}
          {dashboard.data?.state === "missing" && engine && (
            <>
              {" "}
              {t("otelSection.dashboard.firstStart", "The first start downloads its image.")}
            </>
          )}
          {custom && (
            <>
              {" "}
              {t("otelSection.dashboard.custom", "Export goes to your collector at {{endpoint}} now; starting the dashboard sends it there instead.", { endpoint: s.endpoint })}
            </>
          )}
        </p>
        {toDashboard && (
          <div className="otel-hero-activity">
            <ExportHistory history={s.history} />
            <p className="otel-hero-stats subtle num">
              {t("otelSection.stats.sent", "{{spans}} spans · {{logs}} logs · {{exports}} metric exports", { spans: s.spans, logs: s.logs, exports: s.metricExports })}
              {s.dropped > 0 && ` · ${t("otelSection.stats.dropped", "{{count}} dropped", { count: s.dropped })}`}
              {s.lastSuccess && ` · ${t("otelSection.stats.lastReceived", "last received {{time}}", { time: formatDateTime(s.lastSuccess / 1000) })}`}
            </p>
            {s.lastError && (
              <p className="otel-hero-error">
                <CircleX size={14} aria-hidden="true" />
                {t("otelSection.dashboard.lastError", "{{error}} Quayside keeps what it hasn't sent and tries again.", { error: s.lastError })}
              </p>
            )}
          </div>
        )}
      </section>

      <Section className="diag-section" id="otel-send" titleId="diag-otel-send" title={t("otelSection.send.title", "What to send")}>
        <ul className="diag-tools">
          <li className="diag-tool">
            <span className="diag-tool-text">
              <strong>{t("otelSection.signals.label", "Signals")}</strong>
              <span>{t("otelSection.signals.hint", "Leave out details to send only operation names, timings, results and error messages. Details are masked the same way as in the call log.")}</span>
            </span>
            <span className="otel-choices" role="group" aria-label={t("otelSection.signals.label", "Signals")}>
              {signals(t).map((sig) => (
                <Tick key={sig.key} label={sig.label} isSelected={s.settings[sig.key]} isDisabled={busy !== null} onChange={(on) => void save({ [sig.key]: on })} />
              ))}
              <Tick label={t("otelSection.signals.details", "Details")} isSelected={s.settings.details} isDisabled={busy !== null} onChange={(details) => void save({ details })} />
            </span>
          </li>
          <li className="diag-tool">
            <span className="diag-tool-text">
              <strong>{t("otelSection.calls.label", "Calls")}</strong>
              <span>{t("otelSection.calls.hint", "Which of the call log's kinds go out. App calls are the window's own requests to Quayside.")}</span>
            </span>
            <span className="otel-choices" role="group" aria-label={t("otelSection.calls.label", "Calls")}>
              {sources(t).map((src) => (
                <Tick key={src.id} label={src.label} isSelected={s.settings.sources.includes(src.id)} isDisabled={busy !== null} onChange={(on) => toggleSource(src.id, on)} />
              ))}
            </span>
          </li>
        </ul>
      </Section>

      <Section className="diag-section" id="otel-custom" titleId="diag-otel-custom" title={t("otelSection.custom.title", "Your own collector")} defaultCollapsed={!custom}>
        <ul className="diag-tools">
          <li className="diag-tool">
            <span className="diag-tool-text">
              <strong>{t("otelSection.custom.enabled.label", "Send to this collector")}</strong>
              <span>{t("otelSection.custom.enabled.hint", "Jaeger, an OpenTelemetry Collector, or an Aspire dashboard you run yourself. Quayside sends OTLP over HTTP.")}</span>
            </span>
            <SwitchControl
              label={t("otelSection.custom.enabled.label", "Send to this collector")}
              isSelected={custom}
              isDisabled={s.fromEnvironment || busy !== null}
              onChange={(on) => void save({ enabled: on, dashboard: false })}
            />
          </li>
          <li className="diag-tool">
            <span className="diag-tool-text">
              <strong>{t("otelSection.custom.endpoint.label", "Endpoint")}</strong>
              <span>{t("otelSection.custom.endpoint.hint", "The collector's OTLP/HTTP address, such as {{example}}.", { example: "http://localhost:4318" })}</span>
            </span>
            <span className="otel-row">
              <TextField className="otel-field" aria-label={t("otelSection.custom.endpoint.label", "Endpoint")} value={endpoint} onChange={setEndpoint} isDisabled={s.fromEnvironment}>
                {/* i18n-ignore: an example address */}
                <Input className="input mono" placeholder="http://localhost:4318" spellCheck={false} onKeyDown={(e) => e.key === "Enter" && endpointChanged && void save({ endpoint: endpoint.trim() })} />
              </TextField>
              <Button size="sm" icon={Save} isDisabled={!endpointChanged || busy !== null} onPress={() => void save({ endpoint: endpoint.trim() })}>
                {t("otelSection.save", "Save")}
              </Button>
              <Button size="sm" variant="quiet" icon={PlugZap} isDisabled={busy !== null} isPending={busy === "test"} onPress={() => void test()}>
                {t("otelSection.custom.test", "Test Connection")}
              </Button>
            </span>
          </li>
          <li className="diag-tool">
            <span className="diag-tool-text">
              <strong>{t("otelSection.custom.headers.label", "Headers")}</strong>
              <span>
                {s.hasHeaders
                  ? t("otelSection.custom.headers.hintSaved", "Saved in the credential store. Enter new ones to replace them.")
                  : t("otelSection.custom.headers.hint", "Such as an API key: {{example}}. Separate headers with commas. They're kept in the credential store.", { example: "x-otlp-api-key=your-key" })}
              </span>
            </span>
            <span className="otel-row">
              <TextField className="otel-field" aria-label={t("otelSection.custom.headers.label", "Headers")} value={headers} onChange={setHeaders} isDisabled={!s.credentialStore}>
                <Input className="input mono" type="password" placeholder={t("otelSection.custom.headers.placeholder", "name=value")} spellCheck={false} autoComplete="off" />
              </TextField>
              <Button size="sm" icon={KeyRound} isDisabled={!headers.trim() || busy !== null} isPending={busy === "headers"} onPress={() => void saveHeaders(headers)}>
                {t("otelSection.custom.headers.save", "Save Headers")}
              </Button>
              {s.hasHeaders && (
                <Button size="sm" variant="quiet" icon={Trash2} isDisabled={busy !== null} onPress={() => void saveHeaders("")}>
                  {t("otelSection.custom.headers.remove", "Remove")}
                </Button>
              )}
            </span>
          </li>
          <li className="diag-tool">
            <span className="diag-tool-text">
              <strong>{t("otelSection.custom.viewer.label", "Trace viewer")}</strong>
              <span>
                {t("otelSection.custom.viewer.hint", "Where Open in Dashboard goes. Paste an Aspire dashboard's address, or a link with {{token}} in it for Jaeger or another viewer.", {
                  token: "{traceId}",
                })}
              </span>
            </span>
            <span className="otel-row">
              <TextField className="otel-field" aria-label={t("otelSection.custom.viewer.label", "Trace viewer")} value={viewer} onChange={setViewer}>
                {/* i18n-ignore: an example address */}
                <Input className="input mono" placeholder="http://localhost:18888" spellCheck={false} onKeyDown={(e) => e.key === "Enter" && viewerChanged && void save({ viewer: viewer.trim() })} />
              </TextField>
              <Button size="sm" icon={Save} isDisabled={!viewerChanged || busy !== null} onPress={() => void save({ viewer: viewer.trim() })}>
                {t("otelSection.save", "Save")}
              </Button>
            </span>
          </li>
          {problem && (
            <li className="diag-tool">
              <p className="field-error otel-problem">{problem}</p>
            </li>
          )}
          {custom && (
            <li className="diag-tool">
              <span className="diag-tool-text">
                <strong>{t("otelSection.custom.sent", "Sent since Quayside started")}</strong>
                <ExportHistory history={s.history} />
                <span className="num">
                  {t("otelSection.stats.sent", "{{spans}} spans · {{logs}} logs · {{exports}} metric exports", { spans: s.spans, logs: s.logs, exports: s.metricExports })}
                  {s.dropped > 0 && ` · ${t("otelSection.stats.dropped", "{{count}} dropped", { count: s.dropped })}`}
                </span>
                {s.lastError && <span className="diag-bad">{s.lastError}</span>}
              </span>
            </li>
          )}
        </ul>
      </Section>
    </div>
  );
}
