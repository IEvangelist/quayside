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
import { T, t, useT } from "../lib/i18n";
import { formatList } from "../lib/lists";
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
import { ContainerConnections } from "./Connections";
import { Section } from "./Section";
import { Snippet } from "./Snippet";
import { Lamp, type LampSpec } from "./status";
import { Banner, Button, DialogBody, Segmented, SkeletonRows } from "./ui";
import { useAssist } from "./ai/useAssist";
import { traceFacts } from "../lib/aiAssist";

export const severityLamp: Record<FindingSeverity, LampSpec> = {
  problem: {
    tone: "danger",
    get label() {
      return t("netDiagPanel.severity.problem", "Problem");
    },
    icon: TriangleExclamationPoint,
  },
  warning: {
    tone: "warn",
    get label() {
      return t("netDiagPanel.severity.warning", "Warning");
    },
    icon: CircleAlert,
  },
  note: {
    tone: "info",
    get label() {
      return t("netDiagPanel.severity.note", "Note");
    },
    icon: Info,
  },
};

// The labels are read when shown, so they follow the language.
export const stepLamp: Record<StepStatus, LampSpec> = {
  pending: {
    tone: "idle",
    get label() {
      return stepStatusLabel.pending;
    },
    icon: Circle,
  },
  running: {
    tone: "info",
    get label() {
      return stepStatusLabel.running;
    },
    icon: LoaderCircle,
    spin: true,
  },
  pass: {
    tone: "ok",
    get label() {
      return stepStatusLabel.pass;
    },
    icon: CircleCheck,
  },
  warn: {
    tone: "warn",
    get label() {
      return stepStatusLabel.warn;
    },
    icon: TriangleExclamationPoint,
  },
  fail: {
    tone: "danger",
    get label() {
      return stepStatusLabel.fail;
    },
    icon: CircleX,
  },
  skipped: {
    tone: "idle",
    get label() {
      return stepStatusLabel.skipped;
    },
    icon: CircleDashed,
  },
};


/** Known-failure findings, most serious first, each with what it means and how to fix it. */
export function FindingsList({ findings, extra }: { findings: NetFinding[]; extra?: (finding: NetFinding) => ReactNode }) {
  const t = useT();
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
            <span className="finding-fix-label">{t("netDiagPanel.finding.fix", "Fix:")}</span> {f.fix}
          </p>
          {f.snippet && <Snippet text={f.snippet} label={t("netDiagPanel.copyFix", "Copy fix")} />}
          {f.containers.length > 1 && <p className="finding-involves subtle">{t("netDiagPanel.finding.involves", "Involves {{containers}}", { containers: f.containers.join(", ") })}</p>}
          {extra?.(f)}
        </li>
      ))}
    </ul>
  );
}

function FindingCounts({ findings }: { findings: NetFinding[] }) {
  const t = useT();
  const c = countFindings(findings);
  const parts = [
    c.problem && t("netDiagPanel.findings.problems", { one: "{{count}} problem", other: "{{count}} problems" }, { count: c.problem }),
    c.warning && t("netDiagPanel.findings.warnings", { one: "{{count}} warning", other: "{{count}} warnings" }, { count: c.warning }),
    c.note && t("netDiagPanel.findings.notes", { one: "{{count}} note", other: "{{count}} notes" }, { count: c.note }),
  ].filter(Boolean);
  return <>{parts.join(" · ")}</>;
}

function proxyLine(p: ProxyCheck): string {
  const files = p.files.map((f) => f.split("/").pop()).join(", ");
  const note = p.note ? ` ${p.note}` : "";
  switch (p.kind) {
    case "traefik": {
      const read = t(
        "netDiagPanel.proxy.traefik",
        { one: "Read {{container}}'s Traefik labels: {{count}} router.", other: "Read {{container}}'s Traefik labels: {{count}} routers." },
        { container: p.container, count: p.targets },
      );
      return p.note ? `${read} ${t("netDiagPanel.proxy.traefikRoutes", "Routes {{note}}.", { note: p.note })}` : read;
    }
    case "caddy":
      return p.files.length > 0
        ? `${t(
            "netDiagPanel.proxy.caddy",
            { one: "Read {{container}}'s Caddyfile ({{files}}): {{count}} upstream.", other: "Read {{container}}'s Caddyfile ({{files}}): {{count}} upstreams." },
            { container: p.container, files, count: p.targets },
          )}${note}`
        : (p.note ?? "");
    default:
      return p.files.length > 0
        ? `${t(
            "netDiagPanel.proxy.nginx",
            { one: "Read {{container}}'s nginx config ({{files}}): {{count}} proxy target.", other: "Read {{container}}'s nginx config ({{files}}): {{count}} proxy targets." },
            { container: p.container, files, count: p.targets },
          )}${note}`
        : (p.note ?? "");
  }
}

/** Findings with what was checked, for a container or an app. */
function FindingsSection({ overview, refetch, isRefetching, scopeLabel }: { overview: NetOverview; refetch: () => void; isRefetching: boolean; scopeLabel: string }) {
  const t = useT();
  return (
    <Section
      id="net-findings"
      title={t("netDiagPanel.findings.title", "Findings")}
      count={overview.findings.length || undefined}
      actions={
        <Button size="sm" variant="quiet" icon={RotateCw} isPending={isRefetching} onPress={refetch}>
          {t("netDiagPanel.findings.checkAgain", "Check Again")}
        </Button>
      }
    >
      <div className="net-stack">
        {overview.findings.length === 0 ? (
          <p className="summary-empty">
            <CircleCheck size={14} aria-hidden="true" className="net-ok-icon" />{" "}
            {t(
              "netDiagPanel.findings.none",
              "No known networking problems in {{scope}}. Quayside checks settings that point at localhost, names that can't resolve, port mismatches and conflicts, internal networks, duplicate aliases, and nginx, Caddy and Traefik proxy settings.",
              { scope: scopeLabel },
            )}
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
  const t = useT();
  return (
    <div className="trace-detail">
      {step.explanation && <p className="trace-explanation">{step.explanation}</p>}
      {step.evidence.map((e, i) => (
        <div key={i} className="trace-evidence">
          <div className="trace-command" data-copy-scope="">
            <code className="mono" translate="no">
              {e.command}
            </code>
            <CopyButton value={e.command} label={t("netDiagPanel.evidence.copy", "Copy command")} />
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
  useT();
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
  pass: {
    tone: "ok",
    icon: CircleCheck,
    get word() {
      return t("netDiagPanel.trace.verdict.pass", "Reachable");
    },
  },
  warn: {
    tone: "warn",
    icon: TriangleExclamationPoint,
    get word() {
      return t("netDiagPanel.trace.verdict.warn", "Reachable, with a warning");
    },
  },
  fail: {
    tone: "danger",
    icon: CircleX,
    get word() {
      return t("netDiagPanel.trace.verdict.fail", "Not reachable");
    },
  },
} as const;

/** The live step list, then the verdict and a concrete fix. */
function TraceResult({ report, running, onDoctor }: { report: TraceReport; running: boolean; onDoctor?: (target: string) => void }) {
  const t = useT();
  const { notify } = useActivity();
  const [toggled, setToggled] = useState<Record<string, boolean>>({});
  useEffect(() => setToggled({}), [report.startedMs]);
  const verdict = report.verdict;
  const look = verdict && verdict.status in verdictBanner ? verdictBanner[verdict.status as keyof typeof verdictBanner] : null;
  const latest = [...report.steps].reverse().find((s) => s.status !== "pending" && s.status !== "running");
  const copy = () => void navigator.clipboard.writeText(traceMarkdown(report)).then(() => notify({ tone: "ok", title: t("netDiagPanel.trace.copied", "Copied the trace report") }, "info"));
  const why = useAssist({
    label: t("netDiagPanel.trace.diagnose", "Diagnose"),
    subject: t("netDiagPanel.trace.subject", "{{source}} to {{target}}", { source: report.source, target: report.target }),
    enabled: !!report.verdict && report.verdict.status !== "pass",
    input: () => ({ assist: "trace", engine: report.engine, trace: traceFacts(report) }),
  });
  const explainable = !!verdict && verdict.status !== "pass";
  // A host outside the engine that can't be reached: the way out is what to check next.
  const outside = verdict?.status === "fail" && report.protocol === "tcp" && !report.targetContainer && /\.|:/.test(report.host);
  return (
    <div className="trace-result">
      <p className="visually-hidden" role="status">
        {verdict
          ? t("netDiagPanel.trace.status.verdict", "{{verdict}}. {{summary}}", { verdict: look?.word ?? "", summary: verdict.summary })
          : latest
            ? t("netDiagPanel.trace.status.step", "{{step}}: {{status}}. {{summary}}", { step: latest.title, status: stepStatusLabel[latest.status], summary: latest.summary })
            : t("netDiagPanel.trace.starting", "Starting the trace")}
      </p>
      {verdict && look && (
        <Banner
          tone={look.tone}
          icon={look.icon}
          title={t("netDiagPanel.trace.verdictTitle", "{{verdict}}: {{summary}}", { verdict: look.word, summary: verdict.summary })}
          quiet
          actions={
            <>
              {explainable && why.button}
              {outside && onDoctor && (
                <Button size="sm" icon={Stethoscope} onPress={() => onDoctor(report.url ?? `${report.host}${report.port != null ? `:${report.port}` : ""}`)}>
                  {t("netDiagPanel.trace.runDoctor", "Run Network Doctor")}
                </Button>
              )}
              <Button size="sm" icon={Copy} onPress={copy}>
                {t("netDiagPanel.trace.copyReport", "Copy Report")}
              </Button>
            </>
          }
        >
          {verdict.fix && <p className="trace-fix">{verdict.fix}</p>}
          {verdict.snippet && <Snippet text={verdict.snippet} label={t("netDiagPanel.copyFix", "Copy fix")} />}
        </Banner>
      )}
      {explainable && why.panel}
      <ol className="steps trace-steps" aria-label={t("netDiagPanel.trace.steps", "Steps tracing {{source}} to {{target}}", { source: report.source, target: report.target })} aria-busy={running || undefined}>
        {report.steps.map((step, i) => {
          const open = toggled[step.id] ?? step.status === "fail";
          return <StepRow key={step.id} step={step} index={i + 1} open={open} onToggle={() => setToggled((t) => ({ ...t, [step.id]: !open }))} />;
        })}
      </ol>
      {!verdict && !running && (
        <div className="trace-actions">
          <Button size="sm" icon={Copy} onPress={copy}>
            {t("netDiagPanel.trace.copyReport", "Copy Report")}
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
  const t = useT();
  const [params] = useSearchParams();
  const [mode, setMode] = useState<TraceMode>(params.get("trace") === "host" ? "host" : "between");
  const [doctorTarget, setDoctorTarget] = useState<string | null>(null);
  const fixed = sourceId ? overview.endpoints.find((e) => e.id === sourceId) : undefined;
  const choices = (sources ?? overview.endpoints).map((e) => ({ id: e.id, name: sourceLabel(e), running: e.running, hint: e.running ? e.networks.join(", ") : t("netDiagPanel.state.stopped", "Stopped") }));
  return (
    <div className="trace-modes">
      <Segmented
        label={t("netDiagPanel.mode.label", "Where the request goes")}
        value={mode}
        onChange={setMode}
        options={[
          { id: "between", label: t("netDiagPanel.mode.between", "Between Containers") },
          { id: "host", label: t("netDiagPanel.mode.host", "Through the Host") },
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
        <Suspense fallback={<SkeletonRows rows={2} label={t("netDiagPanel.mode.loadingDoctor", "Loading Network Doctor")} />}>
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
  const t = useT();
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
    if (!source) return setError(t("netDiagPanel.trace.error.noSource", "Choose a container to trace from."));
    if (!source.running) return setError(t("netDiagPanel.trace.error.stopped", "Start {{name}} to trace from it.", { name: source.name }));
    if (!target.trim()) return setError(t("netDiagPanel.trace.error.noTarget", "Enter a container, service, host:port or URL to trace to."));
    let chosenPort: number | null = null;
    if (typed.port == null && port.trim()) {
      const n = Number(port.trim());
      if (!PORT_RANGE.test(port.trim()) || n < 1 || n > 65535) return setError(t("netDiagPanel.trace.error.portRange", "Ports run from 1 to 65535."));
      chosenPort = n;
    }
    if (typed.port == null && chosenPort == null) {
      if (match && knownPorts.length > 1)
        return setError(
          t(
            "netDiagPanel.trace.error.manyPorts",
            { udp: "{{target}} uses more than one UDP port. Choose one: {{ports}}.", other: "{{target}} uses more than one port. Choose one: {{ports}}." },
            { select: udp ? "udp" : "tcp", target: match.value, ports: knownPorts.join(", ") },
          ),
        );
      if (!match) return setError(t("netDiagPanel.trace.error.noPort", "Add a port, like {{host}}:443, or enter a URL.", { host: typed.host || t("netDiagPanel.trace.error.host", "host") }));
    }
    const to = target.trim();
    start(
      { source: source.id, target: to, port: chosenPort, allowPull: !helper.installed },
      t("netDiagPanel.trace.job", "Trace {{source}} → {{target}}", { source: source.service ?? source.name, target: chosenPort != null ? `${to}:${chosenPort}` : to }),
    );
  };

  return (
    <div className="trace">
      <form className="trace-form" onSubmit={submit} aria-label={t("netDiagPanel.trace.form", "Trace a request")}>
        {!sourceId && (
          <Select
            className="field trace-source"
            selectedKey={chosen}
            onSelectionChange={(k: Key | null) => setChosen(k == null ? null : String(k))}
            placeholder={t("netDiagPanel.trace.chooseSource", "Choose a container…")}
          >
            <Label className="field-label">{t("netDiagPanel.trace.from", "From")}</Label>
            <AriaButton className="input select-trigger">
              <SelectValue>
                {({ selectedText, isPlaceholder }) => <span className={isPlaceholder ? "subtle" : "truncate"}>{isPlaceholder ? t("netDiagPanel.trace.chooseSource", "Choose a container…") : selectedText}</span>}
              </SelectValue>
              <ChevronDown size={14} aria-hidden="true" className="subtle" />
            </AriaButton>
            <Popover className="popover" placement="bottom start">
              <ListBox className="menu" items={choices}>
                {(e) => (
                  <ListBoxItem id={e.id} className="menu-item" textValue={sourceLabel(e)} isDisabled={!e.running}>
                    <Lamp
                      spec={{ tone: e.running ? "ok" : "idle", label: e.running ? t("netDiagPanel.state.running", "Running") : t("netDiagPanel.state.stopped", "Stopped"), icon: Circle, filled: e.running }}
                      hideLabel
                      size={12}
                    />
                    <span className="menu-item-label">{sourceLabel(e)}</span>
                    <span className="menu-item-hint">{e.running ? e.networks.join(", ") : t("netDiagPanel.state.stopped", "Stopped")}</span>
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
          <Label className="field-label">{t("netDiagPanel.trace.to", "To")}</Label>
          <div className="combo">
            <Input
              className="input mono"
              placeholder={formatList(["db", "db:5432", "http://web/health"], "or")}
              spellCheck={false}
              autoComplete="off"
            />
            <AriaButton className="btn btn-icon btn-quiet btn-sm combo-toggle" aria-label={t("netDiagPanel.trace.showTargets", "Show containers")}>
              <ChevronDown size={14} aria-hidden="true" />
            </AriaButton>
          </div>
          <Popover className="popover combo-popover" placement="bottom start">
            <ListBox className="menu">
              {(o: (typeof options)[number]) => (
                <ListBoxItem id={o.id} className="menu-item" textValue={o.value}>
                  <Lamp
                    spec={{
                      tone: o.endpoint.running ? "ok" : "idle",
                      label: o.endpoint.running ? t("netDiagPanel.state.running", "Running") : t("netDiagPanel.state.stopped", "Stopped"),
                      icon: Circle,
                      filled: o.endpoint.running,
                    }}
                    hideLabel
                    size={12}
                  />
                  <span className="menu-item-label mono">{o.value}</span>
                  <span className="menu-item-hint">
                    {[
                      o.endpoint.ports.length || o.endpoint.udpPorts.length ? [...o.endpoint.ports.map(String), ...o.endpoint.udpPorts.map((p) => `${p}/udp`)].join(", ") : null,
                      o.shared ? null : t("netDiagPanel.trace.notShared", "Not on a shared network"),
                      o.endpoint.running ? null : t("netDiagPanel.state.stopped", "Stopped"),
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
          <Label className="field-label">{t("netDiagPanel.trace.port", "Port")}</Label>
          <Input className="input mono" placeholder={knownPorts.length === 1 ? String(knownPorts[0]) : t("netDiagPanel.trace.port", "Port")} />
        </TextField>
        <div className="trace-buttons">
          {running ? (
            <Button key="cancel" onPress={cancel}>
              {t("netDiagPanel.cancel", "Cancel")}
            </Button>
          ) : (
            <Button key="trace" type="submit" variant="primary" icon={Route}>
              {helper.installed ? t("netDiagPanel.trace.run", "Trace") : t("netDiagPanel.trace.pullAndRun", "Pull Helper and Trace")}
            </Button>
          )}
        </div>
        <p id={`${idBase}-target-hint`} className="field-description trace-hint">
          {match && knownPorts.length > 1 && typed.port == null ? (
            <span
              className="trace-port-picks"
              role="group"
              aria-label={t("netDiagPanel.trace.portPicks.label", { udp: "UDP ports {{target}} uses", other: "Ports {{target}} uses" }, { select: udp ? "udp" : "tcp", target: match.value })}
            >
              {t("netDiagPanel.trace.portPicks.text", { udp: "UDP ports {{target}} uses:", other: "Ports {{target}} uses:" }, { select: udp ? "udp" : "tcp", target: match.value })}
              {knownPorts.map((p) => (
                <Button key={p} size="sm" variant="quiet" onPress={() => setPort(String(p))}>
                  {String(p)}
                </Button>
              ))}
            </span>
          ) : match && !match.shared ? (
            source ? (
              t("netDiagPanel.trace.notSharedHint", "{{target}} isn't on a network {{source}} is on. Trace anyway to see what that means.", { target: match.value, source: source.service ?? source.name })
            ) : (
              t("netDiagPanel.trace.notSharedHintHere", "{{target}} isn't on a network this container is on. Trace anyway to see what that means.", { target: match.value })
            )
          ) : (
            t("netDiagPanel.trace.targetHint", "A container or service name, host:port, or an http:// or https:// URL. Add /udp for UDP, like dns:53/udp.")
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
            <T
              id="netDiagPanel.trace.helperNote"
              message="Traces run from a small helper container that joins the source's network, so they work with any image. The first trace pulls {{image}} (about 2 MB); each helper is removed when its trace ends."
              values={{ image: <span className="mono">{helper.image}</span> }}
            />
          </span>
        </p>
      )}
      {overview.support.note && <p className="trace-note subtle">{overview.support.note}</p>}

      {state.phase === "error" && (
        <Banner tone="danger" icon={TriangleExclamationPoint} title={t("netDiagPanel.trace.failed", "Couldn't trace")}>
          {state.error.message}
        </Banner>
      )}
      {state.phase === "cancelled" && <p className="trace-note subtle">{t("netDiagPanel.trace.cancelled", "Trace cancelled. Its helper was removed.")}</p>}
      {running && !report && <SkeletonRows rows={2} label={t("netDiagPanel.trace.starting", "Starting the trace")} />}
      {report && <TraceResult report={report} running={running} onDoctor={onDoctor} />}
    </div>
  );
}

function OverviewState({ query, children }: { query: ReturnType<typeof useNetOverview>; children: (overview: NetOverview) => React.ReactNode }) {
  const t = useT();
  if (query.error)
    return (
      <Banner
        tone="danger"
        icon={TriangleExclamationPoint}
        title={t("netDiagPanel.overview.failed", "Couldn't check the network")}
        actions={
          <Button size="sm" onPress={() => void query.refetch()}>
            {t("netDiagPanel.overview.retry", "Try Again")}
          </Button>
        }
      >
        {query.error.message}
      </Banner>
    );
  if (!query.data) return <SkeletonRows rows={4} label={t("netDiagPanel.overview.loading", "Checking the network")} />;
  return <>{children(query.data)}</>;
}

/** A container's Network tab: trace from it, what's wrong, and the networks it's on. */
export function ContainerNetworkPanel({ id, name, running }: { id: string; name: string; running: boolean }) {
  const t = useT();
  const query = useNetOverview({ kind: "container", id });
  return (
    <OverviewState query={query}>
      {(overview) => {
        const net = overview.container;
        return (
          <div className="summary">
            <Section id="net-trace" title={t("netDiagPanel.trace.title", "Trace a Request")}>
              {running ? (
                <TracePanel overview={overview} sourceId={id} traceKey={`container:${id}`} href={`/containers/${encodeURIComponent(id)}?tab=network`} />
              ) : (
                <p className="summary-empty">{t("netDiagPanel.trace.startContainer", "Start {{name}} to trace requests from it. A stopped container has no network to test from.", { name })}</p>
              )}
            </Section>
            <ContainerConnections id={id} name={name} running={running} />
            <FindingsSection overview={overview} refetch={() => void query.refetch()} isRefetching={query.isRefetching} scopeLabel={name} />
            <Section id="net-networks" title={t("netDiagPanel.networks.title", "Networks")} count={net?.networks.length || undefined}>
              {!net || net.networks.length === 0 ? (
                <p className="summary-empty">
                  {net?.networkMode === "none"
                    ? t("netDiagPanel.networks.off", "Networking is turned off for this container.")
                    : net?.networkMode?.startsWith("container:")
                      ? t("netDiagPanel.networks.shared", "It shares the network of {{container}}.", { container: net.networkMode.slice("container:".length) })
                      : t("netDiagPanel.networks.none", "It isn't on any network.")}
                </p>
              ) : (
                <table className="kv">
                  <thead className="visually-hidden">
                    <tr>
                      <th>{t("netDiagPanel.networks.network", "Network")}</th>
                      <th>{t("netDiagPanel.networks.addresses", "Address and names")}</th>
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
                            {n.composeKey && n.composeKey !== n.name && <span className="subtle">{t("netDiagPanel.networks.compose", "Compose: {{name}}", { name: n.composeKey })}</span>}
                            {n.internal && <span className="tag">{t("netDiagPanel.networks.internal", "Internal")}</span>}
                            {!n.dns && (
                              <span className="tag" data-tone="warn" title={t("netDiagPanel.networks.noNamesHint", "Containers here can reach each other by address but not by name.")}>
                                {t("netDiagPanel.networks.noNames", "No names")}
                              </span>
                            )}
                          </span>
                        </th>
                        <td className="mono">
                          {n.ip ?? <span className="muted">{t("netDiagPanel.networks.noAddress", "No address while stopped")}</span>}
                          {n.aliases.length > 0 && <span className="muted"> · {t("netDiagPanel.networks.aliases", "answers to {{aliases}}", { aliases: n.aliases.join(", ") })}</span>}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
              {net && net.ports.length > 0 && <p className="summary-empty net-ports">{t("netDiagPanel.networks.ports", "Ports it declares or publishes: {{ports}}", { ports: net.ports.join(", ") })}</p>}
            </Section>
          </div>
        );
      }}
    </OverviewState>
  );
}

/** An app's Network tab: findings across its services, and traces between them. */
export function AppNetworkPanel({ name }: { name: string }) {
  const t = useT();
  const query = useNetOverview({ kind: "app", name });
  return (
    <OverviewState query={query}>
      {(overview) => {
        const mine = overview.endpoints.filter((e) => e.project === name);
        return (
          <div className="summary">
            <FindingsSection overview={overview} refetch={() => void query.refetch()} isRefetching={query.isRefetching} scopeLabel={name} />
            <Section id="net-trace" title={t("netDiagPanel.trace.title", "Trace a Request")}>
              {mine.some((e) => e.running) ? (
                <TracePanel overview={overview} sources={mine} traceKey={`app:${name}`} href={`/apps/${encodeURIComponent(name)}?tab=network`} />
              ) : (
                <p className="summary-empty">{t("netDiagPanel.trace.startApp", "Start {{name}} to trace requests between its services.", { name })}</p>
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
  const t = useT();
  const query = useNetOverview(isOpen ? { kind: "all" } : null);
  return (
    <ModalOverlay className="modal-overlay" isOpen={isOpen} onOpenChange={(o) => !o && onClose()} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog">
          {({ close }) => (
            <>
              <div className="dialog-header">
                <Heading slot="title" className="dialog-title">
                  {t("netDiagPanel.trace.title", "Trace a Request")}
                </Heading>
                <Text className="muted">{t("netDiagPanel.dialog.intro", "Find out why one container can't reach another, step by step, from inside the source's network.")}</Text>
              </div>
              <DialogBody>
              <OverviewState query={query}>
                {(overview) =>
                  overview.endpoints.some((e) => e.running) ? (
                    <TracePanel overview={overview} traceKey="all" />
                  ) : (
                    <p className="muted">{t("netDiagPanel.dialog.empty", "Start a container to trace requests from it.")}</p>
                  )
                }
              </OverviewState>
              </DialogBody>
              <div className="dialog-actions">
                <Button onPress={close}>{t("netDiagPanel.dialog.close", "Close")}</Button>
              </div>
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
