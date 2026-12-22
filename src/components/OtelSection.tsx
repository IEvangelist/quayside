import { useQueryClient } from "@tanstack/react-query";
import { Check, CircleCheck, CircleSlash, CircleX, KeyRound, PlugZap, Save, Trash2 } from "lucide-react";
import { useEffect, useState } from "react";
import { Checkbox, Input, TextField } from "react-aria-components";
import { api, toEngineError } from "../lib/api";
import { useActivity } from "../lib/activity";
import type { OtelSettings, OtelSource, OtelStatus } from "../lib/diagnostics";
import { formatCount, formatDateTime } from "../lib/format";
import { OTEL_QUERY_KEY, useOtelStatus } from "../lib/otel";
import { Section } from "./Section";
import { Button, SwitchControl } from "./ui";

const SIGNALS: { key: "traces" | "metrics" | "logs"; label: string }[] = [
  { key: "traces", label: "Traces" },
  { key: "metrics", label: "Metrics" },
  { key: "logs", label: "Logs of failures" },
];

const SOURCES: { id: OtelSource; label: string }[] = [
  { id: "command", label: "Engine commands" },
  { id: "stream", label: "Streams" },
  { id: "http", label: "Network requests" },
  { id: "dockerApi", label: "Docker clients" },
  { id: "mcp", label: "Agents" },
  { id: "ipc", label: "Quayside's own work" },
  { id: "ui", label: "App calls" },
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

function StatusLamp({ status }: { status: OtelStatus }) {
  if (!status.active) {
    return (
      <span className="lamp" data-tone="idle">
        <CircleSlash className="lamp-icon" size={14} aria-hidden="true" />
        Off
      </span>
    );
  }
  if (status.lastError) {
    return (
      <span className="lamp" data-tone="danger">
        <CircleX className="lamp-icon" size={14} aria-hidden="true" />
        Not reaching the collector
      </span>
    );
  }
  return (
    <span className="lamp" data-tone="ok">
      <CircleCheck className="lamp-icon" size={14} aria-hidden="true" />
      Sending
    </span>
  );
}

/**
 * OpenTelemetry export: the call log as OTLP traces, metrics and failure logs, sent to a collector
 * such as the Aspire dashboard. The backend owns the settings (`otel.json`) and the headers, which
 * live in the credential store.
 */
export function OtelSection() {
  const [polling, setPolling] = useState(false);
  const status = useOtelStatus(polling ? 3000 : false);
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const [endpoint, setEndpoint] = useState("");
  const [headers, setHeaders] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const [busy, setBusy] = useState<"save" | "test" | "headers" | null>(null);
  const s = status.data;
  const savedEndpoint = s?.settings.endpoint;

  useEffect(() => setPolling(!!s?.active), [s?.active]);
  useEffect(() => {
    if (savedEndpoint !== undefined) setEndpoint(savedEndpoint);
  }, [savedEndpoint]);

  if (!s) return null;

  const apply = (next: OtelStatus) => queryClient.setQueryData(OTEL_QUERY_KEY, next);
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
  const test = async () => {
    setBusy("test");
    try {
      notify({ tone: "ok", title: "Collector reached", description: await api.otelTest() }, "success");
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't reach the collector", description: toEngineError(e).message }, "failure");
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
  const endpointChanged = endpoint.trim() !== s.settings.endpoint;

  return (
    <Section className="diag-section" id="opentelemetry" titleId="diag-otel" title="OpenTelemetry" actions={<StatusLamp status={s} />}>
      <ul className="diag-tools">
        <li className="diag-tool">
          <span className="diag-tool-text">
            <strong>Send to a collector</strong>
            <span>
              Every call on this page goes out as OTLP over HTTP: traces with the engine commands each request caused, call counts and durations as metrics, and failures as logs. Use the Aspire
              dashboard, Jaeger or an OpenTelemetry Collector.
              {s.fromEnvironment && " OTEL_EXPORTER_OTLP_ENDPOINT turned it on, so it stays on while that variable is set."}
            </span>
          </span>
          <SwitchControl label="Send to a collector" isSelected={s.active} isDisabled={s.fromEnvironment} onChange={(enabled) => void save({ enabled })} />
        </li>
        <li className="diag-tool">
          <span className="diag-tool-text">
            <strong>Endpoint</strong>
            <span>The collector's OTLP/HTTP address. The Aspire dashboard listens on port 18890 when it runs on its own, or 4318 under an AppHost.</span>
          </span>
          <span className="otel-row">
            <TextField className="otel-field" aria-label="Endpoint" value={endpoint} onChange={setEndpoint} isDisabled={s.fromEnvironment}>
              <Input
                className="input mono"
                placeholder="http://localhost:4318"
                spellCheck={false}
                onKeyDown={(e) => e.key === "Enter" && endpointChanged && void save({ endpoint: endpoint.trim() })}
              />
            </TextField>
            <Button size="sm" icon={Save} isDisabled={!endpointChanged || busy !== null} isPending={busy === "save" && endpointChanged} onPress={() => void save({ endpoint: endpoint.trim() })}>
              Save
            </Button>
            <Button size="sm" variant="quiet" icon={PlugZap} isDisabled={busy !== null} isPending={busy === "test"} onPress={() => void test()}>
              Test Connection
            </Button>
          </span>
          {problem && <p className="field-error otel-problem">{problem}</p>}
        </li>
        <li className="diag-tool">
          <span className="diag-tool-text">
            <strong>Headers</strong>
            <span>
              {s.hasHeaders
                ? "Saved in the credential store. Enter new ones to replace them."
                : "Such as the Aspire dashboard's API key: x-otlp-api-key=your-key. Separate headers with commas. They're kept in the credential store."}
            </span>
          </span>
          <span className="otel-row">
            <TextField className="otel-field" aria-label="Headers" value={headers} onChange={setHeaders} isDisabled={!s.credentialStore}>
              <Input className="input mono" type="password" placeholder="name=value" spellCheck={false} autoComplete="off" />
            </TextField>
            <Button size="sm" icon={KeyRound} isDisabled={!headers.trim() || busy !== null} isPending={busy === "headers"} onPress={() => void saveHeaders(headers)}>
              Save Headers
            </Button>
            {s.hasHeaders && (
              <Button size="sm" variant="quiet" icon={Trash2} isDisabled={busy !== null} onPress={() => void saveHeaders("")}>
                Remove
              </Button>
            )}
          </span>
        </li>
        <li className="diag-tool">
          <span className="diag-tool-text">
            <strong>What to send</strong>
            <span>Command lines, URLs, arguments and failure output are masked the same way as on this page. Leave out details to send only operation names and timings.</span>
          </span>
          <span className="otel-choices" role="group" aria-labelledby="otel-signals">
            <span className="otel-choices-label" id="otel-signals">
              Signals
            </span>
            {SIGNALS.map((sig) => (
              <Tick key={sig.key} label={sig.label} isSelected={s.settings[sig.key]} isDisabled={busy !== null} onChange={(on) => void save({ [sig.key]: on })} />
            ))}
            <Tick label="Details" isSelected={s.settings.details} isDisabled={busy !== null} onChange={(details) => void save({ details })} />
          </span>
          <span className="otel-choices" role="group" aria-labelledby="otel-sources">
            <span className="otel-choices-label" id="otel-sources">
              Calls
            </span>
            {SOURCES.map((src) => (
              <Tick key={src.id} label={src.label} isSelected={s.settings.sources.includes(src.id)} isDisabled={busy !== null} onChange={(on) => toggleSource(src.id, on)} />
            ))}
          </span>
        </li>
        {(s.active || s.spans > 0) && (
          <li className="diag-tool">
            <span className="diag-tool-text">
              <strong>Sent since Quayside started</strong>
              <span className="num">
                {formatCount(s.spans)} spans · {formatCount(s.logs)} logs · {formatCount(s.metricExports)} metric exports
                {s.dropped > 0 && ` · ${formatCount(s.dropped)} dropped`}
                {s.lastSuccess && ` · last accepted ${formatDateTime(s.lastSuccess / 1000)}`}
              </span>
              {s.lastError && <span className="diag-bad">{s.lastError}</span>}
            </span>
          </li>
        )}
      </ul>
    </Section>
  );
}
