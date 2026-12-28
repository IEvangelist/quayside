import {
  ChevronDown,
  ChevronRight,
  Circle,
  CircleAlert,
  CircleCheck,
  CircleDashed,
  CircleX,
  Copy,
  Info,
  LoaderCircle,
  Network as NetworkIcon,
  RotateCw,
  Route,
  Stethoscope,
  TriangleExclamationPoint,
} from "lucide-react";
import { lazy, Suspense, useEffect, useId, useMemo, useState, type FormEvent, type ReactNode } from "react";
import {
  Button as AriaButton,
  ComboBox,
  Dialog,
  Heading,
  Input,
  Label,
  Link,
  ListBox,
  ListBoxItem,
  Modal,
  ModalOverlay,
  Popover,
  Select,
  SelectValue,
  Text,
  TextField,
  type Key,
} from "react-aria-components";
import { useSearchParams } from "react-router";
import { useActivity } from "../lib/activity";
import { pluralize } from "../lib/format";
import {
  countFindings,
  formatProbeTime,
  matchTarget,
  splitTarget,
  stepStatusLabel,
  targetOptions,
  traceMarkdown,
  useNetOverview,
  useTrace,
  type FindingSeverity,
  type NetEndpoint,
  type NetFinding,
  type NetOverview,
  type ProxyCheck,
  type StepStatus,
  type TraceReport,
  type TraceStep,
} from "../lib/netdiag";
import { CopyButton } from "./DetailLayout";
import { Section } from "./Section";
import { Snippet } from "./Snippet";
import { Lamp, type LampSpec } from "./status";
import { Banner, Button, Segmented, SkeletonRows } from "./ui";
import { useAssist } from "./ai/Assist";
import { traceFacts } from "../lib/ai";

export const severityLamp: Record<FindingSeverity, LampSpec> = {
  problem: { tone: "danger", label: "Problem", icon: TriangleExclamationPoint },
  warning: { tone: "warn", label: "Warning", icon: CircleAlert },
  note: { tone: "info", label: "Note", icon: Info },
};

export const stepLamp: Record<StepStatus, LampSpec> = {
  pending: { tone: "idle", label: stepStatusLabel.pending, icon: Circle },
  running: { tone: "info", label: stepStatusLabel.running, icon: LoaderCircle, spin: true },
  pass: { tone: "ok", label: stepStatusLabel.pass, icon: CircleCheck },
  warn: { tone: "warn", label: stepStatusLabel.warn, icon: TriangleExclamationPoint },
  fail: { tone: "danger", label: stepStatusLabel.fail, icon: CircleX },
  skipped: { tone: "idle", label: stepStatusLabel.skipped, icon: CircleDashed },
};


/** Known-failure findings, most serious first, each with what it means and how to fix it. */
export function FindingsList({ findings, extra }: { findings: NetFinding[]; extra?: (finding: NetFinding) => ReactNode }) {
  return (
    <ul className="findings">
      {findings.map((f) => (
        <li key={f.id} className="finding" data-severity={f.severity}>
          <div className="finding-head">
            <Lamp spec={severityLamp[f.severity]} />
            <span className="finding-title">{f.title}</span>
          </div>
          <p className="finding-detail">{f.detail}</p>
          <p className="finding-fix">
            <span className="finding-fix-label">Fix:</span> {f.fix}
          </p>
          {f.snippet && <Snippet text={f.snippet} label="Copy fix" />}
          {f.containers.length > 1 && <p className="finding-involves subtle">Involves {f.containers.join(", ")}</p>}
          {extra?.(f)}
        </li>
      ))}
    </ul>
  );
}

function FindingCounts({ findings }: { findings: NetFinding[] }) {
  const c = countFindings(findings);
  const parts = [c.problem && pluralize(c.problem, "problem"), c.warning && pluralize(c.warning, "warning"), c.note && pluralize(c.note, "note")].filter(Boolean);
  return <>{parts.join(" · ")}</>;
}

function proxyLine(p: ProxyCheck): string {
  const files = p.files.map((f) => f.split("/").pop()).join(", ");
  const note = p.note ? ` ${p.note}` : "";
  switch (p.kind) {
    case "traefik":
      return `Read ${p.container}'s Traefik labels: ${pluralize(p.targets, "router")}.${p.note ? ` Routes ${p.note}.` : ""}`;
    case "caddy":
      return p.files.length > 0 ? `Read ${p.container}'s Caddyfile (${files}): ${pluralize(p.targets, "upstream")}.${note}` : (p.note ?? "");
    default:
      return p.files.length > 0 ? `Read ${p.container}'s nginx config (${files}): ${pluralize(p.targets, "proxy target")}.${note}` : (p.note ?? "");
  }
}

/** Findings with what was checked, for a container or an app. */
function FindingsSection({ overview, refetch, isRefetching, scopeLabel }: { overview: NetOverview; refetch: () => void; isRefetching: boolean; scopeLabel: string }) {
  return (
    <Section
      id="net-findings"
      title="Findings"
      count={overview.findings.length || undefined}
      actions={
        <Button size="sm" variant="quiet" icon={RotateCw} isPending={isRefetching} onPress={refetch}>
          Check Again
        </Button>
      }
    >
      <div className="net-stack">
        {overview.findings.length === 0 ? (
          <p className="summary-empty">
            <CircleCheck size={14} aria-hidden="true" className="net-ok-icon" /> No known networking problems in {scopeLabel}. Quayside checks settings that point at localhost, names that can't
            resolve, port mismatches and conflicts, internal networks, duplicate aliases, and nginx, Caddy and Traefik proxy settings.
          </p>
        ) : (
          <>
            <p className="summary-empty" role="status">
              <FindingCounts findings={overview.findings} />
            </p>
            <FindingsList findings={overview.findings} />
          </>
        )}
        {overview.proxies.map((p) => (
          <p key={`${p.kind}:${p.container}`} className="summary-empty">
            {proxyLine(p)}
          </p>
        ))}
      </div>
    </Section>
  );
}

/** A step in a trace, or any check laid out like one (Check GPU). */
type StepLike = Pick<TraceStep, "status" | "title" | "summary" | "explanation" | "evidence" | "elapsedMs">;

function Evidence({ step }: { step: StepLike }) {
  return (
    <div className="trace-detail">
      {step.explanation && <p className="trace-explanation">{step.explanation}</p>}
      {step.evidence.map((e, i) => (
        <div key={i} className="trace-evidence">
          <div className="trace-command" data-copy-scope="">
            <code className="mono" translate="no">
              {e.command}
            </code>
            <CopyButton value={e.command} label="Copy command" />
          </div>
          {e.output && (
            <pre className="detail-block trace-output" translate="no">
              {e.output}
            </pre>
          )}
        </div>
      ))}
    </div>
  );
}

export function StepRow({ step, index, open, onToggle }: { step: StepLike; index: number; open: boolean; onToggle: () => void }) {
  const hasDetail = !!step.explanation || step.evidence.length > 0;
  const body = (
    <>
      <Lamp spec={stepLamp[step.status]} hideLabel />
      <span className="step-index num">{index}</span>
      <span className="trace-step-text">
        <span className="trace-step-title">{step.title}</span>
        {step.summary && <span className="trace-step-summary">{step.summary}</span>}
      </span>
      <span className="step-time num">{formatProbeTime(step.elapsedMs)}</span>
      <ChevronRight size={14} className="step-chevron" aria-hidden="true" data-hidden={!hasDetail || undefined} />
    </>
  );
  return (
    <li className="step trace-step" data-status={step.status} data-open={(open && hasDetail) || undefined}>
      {hasDetail ? (
        <AriaButton className="step-row" aria-expanded={open} onPress={onToggle}>
          {body}
        </AriaButton>
      ) : (
        <div className="step-row">{body}</div>
      )}
      {open && hasDetail && <Evidence step={step} />}
    </li>
  );
}

const verdictBanner = {
  pass: { tone: "ok", icon: CircleCheck, word: "Reachable" },
  warn: { tone: "warn", icon: TriangleExclamationPoint, word: "Reachable, with a warning" },
  fail: { tone: "danger", icon: CircleX, word: "Not reachable" },
} as const;

/** The live step list, then the verdict and a concrete fix. */
function TraceResult({ report, running, onDoctor }: { report: TraceReport; running: boolean; onDoctor?: (target: string) => void }) {
  const { notify } = useActivity();
  const [toggled, setToggled] = useState<Record<string, boolean>>({});
  useEffect(() => setToggled({}), [report.startedMs]);
  const verdict = report.verdict;
  const look = verdict && verdict.status in verdictBanner ? verdictBanner[verdict.status as keyof typeof verdictBanner] : null;
  const latest = [...report.steps].reverse().find((s) => s.status !== "pending" && s.status !== "running");
  const copy = () => void navigator.clipboard.writeText(traceMarkdown(report)).then(() => notify({ tone: "ok", title: "Copied the trace report" }, "info"));
  const why = useAssist({ label: "Diagnose", subject: `${report.source} to ${report.target}`, enabled: !!report.verdict && report.verdict.status !== "pass", input: () => ({ assist: "trace", engine: report.engine, trace: traceFacts(report) }) });
  const explainable = !!verdict && verdict.status !== "pass";
  // A host outside the engine that can't be reached: the way out is what to check next.
  const outside = verdict?.status === "fail" && report.protocol === "tcp" && !report.targetContainer && /\.|:/.test(report.host);
  return (
    <div className="trace-result">
      <p className="visually-hidden" role="status">
        {verdict ? `${look?.word ?? ""}. ${verdict.summary}` : latest ? `${latest.title}: ${stepStatusLabel[latest.status]}. ${latest.summary}` : "Starting the trace"}
      </p>
      {verdict && look && (
        <Banner
          tone={look.tone}
          icon={look.icon}
          title={`${look.word}: ${verdict.summary}`}
          quiet
          actions={
            <>
              {explainable && why.button}
              {outside && onDoctor && (
                <Button size="sm" icon={Stethoscope} onPress={() => onDoctor(report.url ?? `${report.host}${report.port != null ? `:${report.port}` : ""}`)}>
                  Run Network Doctor
                </Button>
              )}
              <Button size="sm" icon={Copy} onPress={copy}>
                Copy Report
              </Button>
            </>
          }
        >
          {verdict.fix && <p className="trace-fix">{verdict.fix}</p>}
          {verdict.snippet && <Snippet text={verdict.snippet} label="Copy fix" />}
        </Banner>
      )}
      {explainable && why.panel}
      <ol className="steps trace-steps" aria-label={`Steps tracing ${report.source} to ${report.target}`} aria-busy={running || undefined}>
        {report.steps.map((step, i) => {
          const open = toggled[step.id] ?? step.status === "fail";
          return <StepRow key={step.id} step={step} index={i + 1} open={open} onToggle={() => setToggled((t) => ({ ...t, [step.id]: !open }))} />;
        })}
      </ol>
      {!verdict && !running && (
        <div className="trace-actions">
          <Button size="sm" icon={Copy} onPress={copy}>
            Copy Report
          </Button>
        </div>
      )}
    </div>
  );
}

const PORT_RANGE = /^\d{1,5}$/;

const sourceLabel = (e: NetEndpoint) => (e.service && e.project ? `${e.project} / ${e.service}` : e.name);

const NetworkDoctorPanel = lazy(() => import("./NetworkDoctor"));

type TraceMode = "between" | "host";

/**
 * Trace a Request, in two modes: Between Containers (the trace below), and Through the Host,
 * which is Network Doctor from the same source. `?trace=host` opens the second, as a Network
 * Doctor result's link does.
 */
export function TracePanel(props: {
  overview: NetOverview;
  traceKey: string;
  href?: string;
  sourceId?: string;
  sources?: NetEndpoint[];
  initialTarget?: string;
}) {
  const { overview, traceKey, href, sourceId, sources } = props;
  const [params] = useSearchParams();
  const [mode, setMode] = useState<TraceMode>(params.get("trace") === "host" ? "host" : "between");
  const [doctorTarget, setDoctorTarget] = useState<string | null>(null);
  const fixed = sourceId ? overview.endpoints.find((e) => e.id === sourceId) : undefined;
  const choices = (sources ?? overview.endpoints).map((e) => ({ id: e.id, name: sourceLabel(e), running: e.running, hint: e.running ? e.networks.join(", ") : "Stopped" }));
  return (
    <div className="trace-modes">
      <Segmented
        label="Where the request goes"
        value={mode}
        onChange={setMode}
        options={[
          { id: "between", label: "Between Containers" },
          { id: "host", label: "Through the Host" },
        ]}
      />
      {mode === "between" ? (
        <BetweenContainers
          {...props}
          onDoctor={(target) => {
            setDoctorTarget(target);
            setMode("host");
          }}
        />
      ) : (
        <Suspense fallback={<SkeletonRows rows={2} label="Loading Network Doctor" />}>
          <NetworkDoctorPanel
            key={doctorTarget ?? ""}
            panelKey={href ? `trace:${traceKey}` : "diagnostics"}
            href={href ? `${href}${href.includes("?") ? "&" : "?"}trace=host` : "/diagnostics?tab=network"}
            source={sourceId ? { id: sourceId, name: fixed?.name ?? sourceId } : undefined}
            sources={sourceId ? undefined : choices}
            initialTarget={doctorTarget}
            autoRun={!!doctorTarget}
          />
        </Suspense>
      )}
    </div>
  );
}

/**
 * Pick a source and a target, then trace. The source is fixed on a container's own page; on the
 * Networks page and in apps it's chosen from running containers. Traces run as Activity jobs keyed
 * by `traceKey`, so switching tabs doesn't stop them and the panel shows the latest one when you
 * come back.
 */
function BetweenContainers({
  overview,
  traceKey,
  href,
  sourceId,
  sources,
  initialTarget = "",
  onDoctor,
}: {
  overview: NetOverview;
  traceKey: string;
  href?: string;
  sourceId?: string;
  sources?: NetEndpoint[];
  initialTarget?: string;
  onDoctor: (target: string) => void;
}) {
  const idBase = useId();
  const { state, start, cancel } = useTrace(traceKey, href);
  const report = "report" in state ? state.report : null;
  const choices = sources ?? overview.endpoints;
  const [chosen, setChosen] = useState<string | null>(
    sourceId ?? choices.find((e) => e.running && e.name === report?.source)?.id ?? choices.find((e) => e.running)?.id ?? null,
  );
  const source = overview.endpoints.find((e) => e.id === (sourceId ?? chosen));
  const [target, setTarget] = useState(initialTarget || report?.target || "");
  const [port, setPort] = useState("");
  const [error, setError] = useState<string | null>(null);
  const options = useMemo(() => targetOptions(overview.endpoints, source), [overview.endpoints, source]);
  const typed = splitTarget(target);
  const match = matchTarget(options, target);
  const udp = typed.protocol === "udp" || (typed.protocol == null && !!match && match.endpoint.ports.length === 0 && match.endpoint.udpPorts.length > 0);
  const knownPorts = (udp ? match?.endpoint.udpPorts : match?.endpoint.ports) ?? [];
  const running = state.phase === "running";
  const helper = overview.helper;

  useEffect(() => setError(null), [target, port, chosen]);

  const submit = (event?: FormEvent) => {
    event?.preventDefault();
    if (running) return;
    if (!source) return setError("Choose a container to trace from.");
    if (!source.running) return setError(`Start ${source.name} to trace from it.`);
    if (!target.trim()) return setError("Enter a container, service, host:port or URL to trace to.");
    let chosenPort: number | null = null;
    if (typed.port == null && port.trim()) {
      const n = Number(port.trim());
      if (!PORT_RANGE.test(port.trim()) || n < 1 || n > 65535) return setError("Ports run from 1 to 65535.");
      chosenPort = n;
    }
    if (typed.port == null && chosenPort == null) {
      if (match && knownPorts.length > 1) return setError(`${match.value} uses more than one ${udp ? "UDP " : ""}port. Choose one: ${knownPorts.join(", ")}.`);
      if (!match) return setError(`Add a port, like ${typed.host || "host"}:443, or enter a URL.`);
    }
    const to = target.trim();
    start({ source: source.id, target: to, port: chosenPort, allowPull: !helper.installed }, `Trace ${source.service ?? source.name} → ${chosenPort != null ? `${to}:${chosenPort}` : to}`);
  };

  return (
    <div className="trace">
      <form className="trace-form" onSubmit={submit} aria-label="Trace a request">
        {!sourceId && (
          <Select className="field trace-source" selectedKey={chosen} onSelectionChange={(k: Key | null) => setChosen(k == null ? null : String(k))} placeholder="Choose a container…">
            <Label className="field-label">From</Label>
            <AriaButton className="input select-trigger">
              <SelectValue>{({ selectedText, isPlaceholder }) => <span className={isPlaceholder ? "subtle" : "truncate"}>{isPlaceholder ? "Choose a container…" : selectedText}</span>}</SelectValue>
              <ChevronDown size={14} aria-hidden="true" className="subtle" />
            </AriaButton>
            <Popover className="popover" placement="bottom start">
              <ListBox className="menu" items={choices}>
                {(e) => (
                  <ListBoxItem id={e.id} className="menu-item" textValue={sourceLabel(e)} isDisabled={!e.running}>
                    <Lamp spec={{ tone: e.running ? "ok" : "idle", label: e.running ? "Running" : "Stopped", icon: Circle, filled: e.running }} hideLabel size={12} />
                    <span className="menu-item-label">{sourceLabel(e)}</span>
                    <span className="menu-item-hint">{e.running ? e.networks.join(", ") : "Stopped"}</span>
                  </ListBoxItem>
                )}
              </ListBox>
            </Popover>
          </Select>
        )}
        <ComboBox
          className="field trace-target"
          allowsCustomValue
          inputValue={target}
          onInputChange={setTarget}
          onSelectionChange={(k) => {
            const o = options.find((x) => x.id === k);
            if (o) setTarget(o.value);
          }}
          menuTrigger="focus"
          items={options}
          aria-describedby={`${idBase}-target-hint`}
        >
          <Label className="field-label">To</Label>
          <div className="combo">
            <Input className="input mono" placeholder="db, db:5432 or http://web/health" spellCheck={false} autoComplete="off" />
            <AriaButton className="btn btn-icon btn-quiet btn-sm combo-toggle" aria-label="Show containers">
              <ChevronDown size={14} aria-hidden="true" />
            </AriaButton>
          </div>
          <Popover className="popover combo-popover" placement="bottom start">
            <ListBox className="menu">
              {(o: (typeof options)[number]) => (
                <ListBoxItem id={o.id} className="menu-item" textValue={o.value}>
                  <Lamp spec={{ tone: o.endpoint.running ? "ok" : "idle", label: o.endpoint.running ? "Running" : "Stopped", icon: Circle, filled: o.endpoint.running }} hideLabel size={12} />
                  <span className="menu-item-label mono">{o.value}</span>
                  <span className="menu-item-hint">
                    {[
                      o.endpoint.ports.length || o.endpoint.udpPorts.length ? [...o.endpoint.ports.map(String), ...o.endpoint.udpPorts.map((p) => `${p}/udp`)].join(", ") : null,
                      o.shared ? null : "Not on a shared network",
                      o.endpoint.running ? null : "Stopped",
                    ]
                      .filter(Boolean)
                      .join(" · ")}
                  </span>
                </ListBoxItem>
              )}
            </ListBox>
          </Popover>
        </ComboBox>
        <TextField className="field trace-port" value={typed.port != null ? String(typed.port) : port} onChange={setPort} isDisabled={typed.port != null} inputMode="numeric">
          <Label className="field-label">Port</Label>
          <Input className="input mono" placeholder={knownPorts.length === 1 ? String(knownPorts[0]) : "Port"} />
        </TextField>
        <div className="trace-buttons">
          {running ? (
            <Button key="cancel" onPress={cancel}>
              Cancel
            </Button>
          ) : (
            <Button key="trace" type="submit" variant="primary" icon={Route}>
              {helper.installed ? "Trace" : "Pull Helper and Trace"}
            </Button>
          )}
        </div>
        <p id={`${idBase}-target-hint`} className="field-description trace-hint">
          {match && knownPorts.length > 1 && typed.port == null ? (
            <span className="trace-port-picks" role="group" aria-label={`${udp ? "UDP ports" : "Ports"} ${match.value} uses`}>
              {udp ? "UDP ports" : "Ports"} {match.value} uses:
              {knownPorts.map((p) => (
                <Button key={p} size="sm" variant="quiet" onPress={() => setPort(String(p))}>
                  {String(p)}
                </Button>
              ))}
            </span>
          ) : match && !match.shared ? (
            `${match.value} isn't on a network ${source?.service ?? source?.name ?? "this container"} is on. Trace anyway to see what that means.`
          ) : (
            "A container or service name, host:port, or an http:// or https:// URL. Add /udp for UDP, like dns:53/udp."
          )}
        </p>
        {error && (
          <p className="field-error trace-error" role="alert">
            {error}
          </p>
        )}
      </form>

      {!helper.installed && state.phase === "idle" && (
        <p className="trace-note">
          <Info size={14} aria-hidden="true" />
          <span>
            Traces run from a small helper container that joins the source's network, so they work with any image. The first trace pulls <span className="mono">{helper.image}</span> (about 2
            MB); each helper is removed when its trace ends.
          </span>
        </p>
      )}
      {overview.support.note && <p className="trace-note subtle">{overview.support.note}</p>}

      {state.phase === "error" && (
        <Banner tone="danger" icon={TriangleExclamationPoint} title="Couldn't trace">
          {state.error.message}
        </Banner>
      )}
      {state.phase === "cancelled" && <p className="trace-note subtle">Trace cancelled. Its helper was removed.</p>}
      {running && !report && <SkeletonRows rows={2} label="Starting the trace" />}
      {report && <TraceResult report={report} running={running} onDoctor={onDoctor} />}
    </div>
  );
}

function OverviewState({ query, children }: { query: ReturnType<typeof useNetOverview>; children: (overview: NetOverview) => React.ReactNode }) {
  if (query.error)
    return (
      <Banner
        tone="danger"
        icon={TriangleExclamationPoint}
        title="Couldn't check the network"
        actions={
          <Button size="sm" onPress={() => void query.refetch()}>
            Try Again
          </Button>
        }
      >
        {query.error.message}
      </Banner>
    );
  if (!query.data) return <SkeletonRows rows={4} label="Checking the network" />;
  return <>{children(query.data)}</>;
}

/** A container's Network tab: trace from it, what's wrong, and the networks it's on. */
export function ContainerNetworkPanel({ id, name, running }: { id: string; name: string; running: boolean }) {
  const query = useNetOverview({ kind: "container", id });
  return (
    <OverviewState query={query}>
      {(overview) => {
        const net = overview.container;
        return (
          <div className="summary">
            <Section id="net-trace" title="Trace a Request">
              {running ? (
                <TracePanel overview={overview} sourceId={id} traceKey={`container:${id}`} href={`/containers/${encodeURIComponent(id)}?tab=network`} />
              ) : (
                <p className="summary-empty">Start {name} to trace requests from it. A stopped container has no network to test from.</p>
              )}
            </Section>
            <FindingsSection overview={overview} refetch={() => void query.refetch()} isRefetching={query.isRefetching} scopeLabel={name} />
            <Section id="net-networks" title="Networks" count={net?.networks.length || undefined}>
              {!net || net.networks.length === 0 ? (
                <p className="summary-empty">
                  {net?.networkMode === "none"
                    ? "Networking is turned off for this container."
                    : net?.networkMode?.startsWith("container:")
                      ? `It shares the network of ${net.networkMode.slice("container:".length)}.`
                      : "It isn't on any network."}
                </p>
              ) : (
                <table className="kv">
                  <thead className="visually-hidden">
                    <tr>
                      <th>Network</th>
                      <th>Address and names</th>
                    </tr>
                  </thead>
                  <tbody>
                    {net.networks.map((n) => (
                      <tr key={n.name}>
                        <th scope="row">
                          <span className="kv-source">
                            <NetworkIcon size={14} aria-hidden="true" className="subtle" />
                            <Link className="link mono" href={`/networks/${encodeURIComponent(n.name)}`}>
                              {n.name}
                            </Link>
                            {n.composeKey && n.composeKey !== n.name && <span className="subtle">Compose: {n.composeKey}</span>}
                            {n.internal && <span className="tag">Internal</span>}
                            {!n.dns && (
                              <span className="tag" data-tone="warn" title="Containers here can reach each other by address but not by name.">
                                No names
                              </span>
                            )}
                          </span>
                        </th>
                        <td className="mono">
                          {n.ip ?? <span className="muted">No address while stopped</span>}
                          {n.aliases.length > 0 && <span className="muted"> · answers to {n.aliases.join(", ")}</span>}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
              {net && net.ports.length > 0 && <p className="summary-empty net-ports">Ports it declares or publishes: {net.ports.join(", ")}</p>}
            </Section>
          </div>
        );
      }}
    </OverviewState>
  );
}

/** An app's Network tab: findings across its services, and traces between them. */
export function AppNetworkPanel({ name }: { name: string }) {
  const query = useNetOverview({ kind: "app", name });
  return (
    <OverviewState query={query}>
      {(overview) => {
        const mine = overview.endpoints.filter((e) => e.project === name);
        return (
          <div className="summary">
            <FindingsSection overview={overview} refetch={() => void query.refetch()} isRefetching={query.isRefetching} scopeLabel={name} />
            <Section id="net-trace" title="Trace a Request">
              {mine.some((e) => e.running) ? (
                <TracePanel overview={overview} sources={mine} traceKey={`app:${name}`} href={`/apps/${encodeURIComponent(name)}?tab=network`} />
              ) : (
                <p className="summary-empty">Start {name} to trace requests between its services.</p>
              )}
            </Section>
          </div>
        );
      }}
    </OverviewState>
  );
}

/** Trace between any two containers, from the Networks page or the command palette. */
export function TraceDialog({ isOpen, onClose }: { isOpen: boolean; onClose: () => void }) {
  const query = useNetOverview(isOpen ? { kind: "all" } : null);
  return (
    <ModalOverlay className="modal-overlay" isOpen={isOpen} onOpenChange={(o) => !o && onClose()} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog">
          {({ close }) => (
            <>
              <div>
                <Heading slot="title" className="dialog-title">
                  Trace a Request
                </Heading>
                <Text className="muted">Find out why one container can't reach another, step by step, from inside the source's network.</Text>
              </div>
              <OverviewState query={query}>
                {(overview) =>
                  overview.endpoints.some((e) => e.running) ? (
                    <TracePanel overview={overview} traceKey="all" />
                  ) : (
                    <p className="muted">Start a container to trace requests from it.</p>
                  )
                }
              </OverviewState>
              <div className="dialog-actions">
                <Button onPress={close}>Close</Button>
              </div>
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
