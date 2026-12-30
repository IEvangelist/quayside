import { useQuery } from "@tanstack/react-query";
import { useCallback, useEffect } from "react";
import { useActivity, useJobs, watchedTraces, type Job } from "./activity";
import { api, engineNames, type EngineErrorPayload, type EngineKind } from "./api";
import { useActiveKind } from "./engine";
import { t, useT } from "./i18n";

/** Network diagnostics: known-failure findings, nginx checks and request traces. */

export type FindingSeverity = "problem" | "warning" | "note";

export interface NetFinding {
  id: string;
  kind: string;
  severity: FindingSeverity;
  /** The containers it's about, by name. */
  containers: string[];
  title: string;
  detail: string;
  fix: string;
  /** Config or a command that applies the fix. */
  snippet: string | null;
}

export interface NetEndpoint {
  id: string;
  name: string;
  service: string | null;
  project: string | null;
  running: boolean;
  /** TCP ports it declares or publishes. */
  ports: number[];
  udpPorts: number[];
  networks: string[];
}

export interface NetworkView {
  name: string;
  composeKey: string | null;
  driver: string;
  internal: boolean;
  dns: boolean;
  ip: string | null;
  gateway: string | null;
  aliases: string[];
}

export interface ProxyCheck {
  kind: "nginx" | "caddy" | "traefik";
  container: string;
  files: string[];
  /** Upstreams for nginx and Caddy, routers for Traefik. */
  targets: number;
  note: string | null;
}

export interface NetOverview {
  findings: NetFinding[];
  endpoints: NetEndpoint[];
  container: { networkMode: string | null; networks: NetworkView[]; ports: number[] } | null;
  proxies: ProxyCheck[];
  helper: { image: string; installed: boolean };
  support: { verified: boolean; note: string | null };
}

export type NetScope = { kind: "container"; id: string } | { kind: "app"; name: string } | { kind: "all" };

export type StepStatus = "pending" | "running" | "pass" | "warn" | "fail" | "skipped";

export interface TraceStep {
  id: "probe" | "resolve" | "network" | "listen" | "connect" | "http";
  title: string;
  status: StepStatus;
  summary: string;
  explanation: string | null;
  evidence: { command: string; output: string }[];
  /** Measured inside the container, to 10 ms. */
  elapsedMs: number | null;
}

export interface TraceVerdict {
  status: StepStatus;
  summary: string;
  fix: string | null;
  snippet: string | null;
}

export interface TraceReport {
  engine: EngineKind;
  source: string;
  target: string;
  host: string;
  port: number | null;
  /** UDP for DNS queries and UDP ports; everything else is TCP. */
  protocol: "tcp" | "udp";
  url: string | null;
  targetContainer: string | null;
  helperImage: string;
  startedMs: number;
  steps: TraceStep[];
  verdict: TraceVerdict | null;
}

export interface TraceRequest {
  source: string;
  target: string;
  port: number | null;
  allowPull: boolean;
}

export const severityOrder: Record<FindingSeverity, number> = { problem: 0, warning: 1, note: 2 };

export function countFindings(findings: NetFinding[]) {
  const counts = { problem: 0, warning: 0, note: 0 };
  for (const f of findings) counts[f.severity]++;
  return counts;
}

/** Splits what someone typed into host, port and protocol (`dns:53/udp`), the way the backend reads it. */
export function splitTarget(input: string): { host: string; port: number | null; url: boolean; protocol: "tcp" | "udp" | null } {
  const text = input.trim();
  const url = /^https?:\/\//i.test(text);
  const authority = text.replace(/^https?:\/\//i, "").split(/[/?#]/)[0] ?? "";
  const v6 = authority.match(/^\[([^\]]+)\](?::(\d+))?$/);
  const [host, port] = v6 ? [v6[1], v6[2]] : authority.split(":");
  const parsed = port && /^\d+$/.test(port) ? Number(port) : null;
  const suffix = url ? null : (text.match(/\/(udp|tcp)$/i)?.[1]?.toLowerCase() as "tcp" | "udp" | undefined);
  return { host: host ?? "", port: parsed ?? (url ? (/^https:/i.test(text) ? 443 : 80) : null), url, protocol: suffix ?? null };
}

/** The name a container is reached by from `source`: its service name inside the same app, else its container name. */
export function reachName(target: NetEndpoint, source: NetEndpoint | undefined): string {
  return target.service && source?.project && target.project === source.project ? target.service : target.name;
}

export interface TargetOption {
  id: string;
  value: string;
  endpoint: NetEndpoint;
  shared: boolean;
}

/** Targets worth suggesting from `source`: running containers first, ones on a shared network before others. */
export function targetOptions(endpoints: NetEndpoint[], source: NetEndpoint | undefined): TargetOption[] {
  return endpoints
    .filter((e) => e.id !== source?.id)
    .map((e) => ({ id: e.id, value: reachName(e, source), endpoint: e, shared: !!source && e.networks.some((n) => source.networks.includes(n)) }))
    .sort((a, b) => Number(b.endpoint.running) - Number(a.endpoint.running) || Number(b.shared) - Number(a.shared) || a.value.localeCompare(b.value));
}

/** The endpoint a typed target names, from `source`'s point of view. */
export function matchTarget(options: TargetOption[], input: string): TargetOption | undefined {
  const host = splitTarget(input).host.toLowerCase();
  if (!host) return undefined;
  return options.find((o) => o.value.toLowerCase() === host || o.endpoint.name.toLowerCase() === host || o.endpoint.service?.toLowerCase() === host);
}

export const stepStatusLabel: Record<StepStatus, string> = {
  get pending() { return t("netdiag.stepStatus.pending", "Waiting"); },
  get running() { return t("netdiag.stepStatus.running", "Running"); },
  get pass() { return t("netdiag.stepStatus.pass", "Passed"); },
  get warn() { return t("netdiag.stepStatus.warn", "Warning"); },
  get fail() { return t("netdiag.stepStatus.fail", "Failed"); },
  get skipped() { return t("netdiag.stepStatus.skipped", "Skipped"); },
};

export function formatProbeTime(ms: number | null): string {
  if (ms == null) return "";
  return ms === 0 ? t("netdiag.probeTime.under", "<10 ms") : ms < 1000 ? t("netdiag.probeTime.ms", "{{ms}} ms", { ms }) : t("netdiag.probeTime.seconds", "{{seconds}} s", { seconds: (ms / 1000).toFixed(1) });
}

const fence = (text: string, lang = "") => {
  const ticks = text.includes("```") ? "````" : "```";
  return `${ticks}${lang}\n${text}\n${ticks}`;
};

/** A trace as Markdown, for issues and chat. */
export function traceMarkdown(report: TraceReport): string {
  const udp = report.protocol === "udp";
  const bare = report.target.replace(/\/(udp|tcp)$/i, "");
  const target = report.port != null && !report.url && !bare.includes(":") ? `${bare}:${report.port}${udp ? "/udp" : ""}` : report.target;
  const to = report.targetContainer && report.targetContainer !== report.target ? `${report.target} (${report.targetContainer})` : report.target;
  const toLine =
    report.port == null
      ? t("netdiag.markdown.to", "To: {{target}}", { target: to })
      : t("netdiag.markdown.toPort", { udp: "To: {{target}}, UDP port {{port}}", other: "To: {{target}}, port {{port}}" }, { select: udp ? "udp" : "tcp", target: to, port: String(report.port) });
  const lines = [
    `# ${t("netdiag.markdown.title", "Trace: {{source}} → {{target}}", { source: report.source, target })}`,
    "",
    `- ${t("netdiag.markdown.engine", "Engine: {{engine}}", { engine: engineNames[report.engine] })}`,
    `- ${t("netdiag.markdown.from", "From: {{source}}", { source: report.source })}`,
    `- ${toLine}`,
    `- ${t("netdiag.markdown.when", "When: {{time}}", { time: new Date(report.startedMs).toISOString() })}`,
    "",
  ];
  if (report.verdict) {
    const verdict = t("netdiag.markdown.verdict", { pass: "Reachable", warn: "Reachable, with a warning", other: "Not reachable" }, { select: report.verdict.status });
    lines.push(`**${verdict}.** ${report.verdict.summary}`, "");
    if (report.verdict.fix) lines.push(`**${t("netdiag.markdown.fix", "Fix:")}** ${report.verdict.fix}`, "");
    if (report.verdict.snippet) lines.push(fence(report.verdict.snippet), "");
  }
  lines.push(`## ${t("netdiag.markdown.steps", "Steps")}`, "");
  report.steps.forEach((step, i) => {
    const time = formatProbeTime(step.elapsedMs);
    lines.push(`${i + 1}. **${step.title}**: ${stepStatusLabel[step.status]}.${step.summary ? ` ${step.summary}.`.replace(/\.\.$/, ".") : ""}${time ? ` (${time})` : ""}`);
    if (step.explanation) lines.push(`   ${step.explanation}`);
    for (const e of step.evidence) {
      lines.push("", fence(`$ ${e.command}${e.output ? `\n${e.output}` : ""}`).replace(/^/gm, "   "));
    }
  });
  return lines.join("\n").replace(/\n{3,}/g, "\n\n") + "\n";
}

export function useNetOverview(scope: NetScope | null) {
  const engine = useActiveKind();
  const key = scope ? (scope.kind === "container" ? scope.id : scope.kind === "app" ? scope.name : "all") : null;
  return useQuery({
    queryKey: [engine, "netdiag", scope?.kind, key],
    queryFn: () => api.netdiagOverview(engine, scope!),
    enabled: !!scope,
    staleTime: 10_000,
    // Checks run several engine commands (and read nginx configs), so they refresh on request.
    refetchOnWindowFocus: false,
  });
}

export type TraceState =
  | { phase: "idle" }
  | { phase: "running"; report: TraceReport | null }
  | { phase: "done"; report: TraceReport }
  | { phase: "cancelled"; report: TraceReport | null }
  | { phase: "error"; error: EngineErrorPayload; report: TraceReport | null };

/** A trace job's state, as the trace panel shows it. */
export function traceState(job: Job | undefined): TraceState {
  if (!job) return { phase: "idle" };
  const report = job.trace?.report ?? null;
  switch (job.status) {
    case "running":
      return { phase: "running", report };
    case "succeeded":
      return report ? { phase: "done", report } : { phase: "idle" };
    case "cancelled":
      return { phase: "cancelled", report };
    case "failed":
      return { phase: "error", error: job.error ?? { code: "command", message: t("netdiag.trace.failed", "The trace failed."), detail: null }, report };
  }
}

/** Marks a trace panel as on screen while the calling component is mounted. */
function useTraceWatch(key: string) {
  useEffect(() => {
    watchedTraces.set(key, (watchedTraces.get(key) ?? 0) + 1);
    return () => {
      const n = (watchedTraces.get(key) ?? 1) - 1;
      if (n > 0) watchedTraces.set(key, n);
      else watchedTraces.delete(key);
    };
  }, [key]);
}

/** The latest trace job a panel started, if any. */
const latestTrace = (jobs: Job[], key: string): Job | undefined => jobs.find((j) => j.kind === "trace" && j.trace?.key === key);

/**
 * Runs traces for one panel as Activity jobs. Leaving the page doesn't stop them: coming back
 * shows the latest one, still running or finished. Cancel stops it and removes its helpers.
 */
export function useTrace(key: string, href?: string) {
  const engine = useActiveKind();
  const { trace, cancel: cancelJob } = useActivity();
  // The state carries text of its own (a failed trace's fallback message), so it follows the language.
  useT();
  const scoped = `${engine}:${key}`;
  useTraceWatch(scoped);
  const job = useJobs((jobs) => latestTrace(jobs, scoped));
  const state = traceState(job);
  const running = job?.status === "running" ? job.id : null;

  const cancel = useCallback(() => {
    if (running) cancelJob(running);
  }, [cancelJob, running]);

  const start = useCallback(
    (request: TraceRequest, title: string) => {
      if (running) cancelJob(running);
      trace(engine, request, { key: scoped, title, href });
    },
    [cancelJob, engine, href, running, scoped, trace],
  );

  return { state, start, cancel };
}
