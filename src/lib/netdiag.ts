import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useRef, useState } from "react";
import { api, engineNames, type EngineErrorPayload, type EngineKind } from "./api";
import { useActiveKind } from "./engine";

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
  ports: number[];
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

export interface NetOverview {
  findings: NetFinding[];
  endpoints: NetEndpoint[];
  container: { networkMode: string | null; networks: NetworkView[]; ports: number[] } | null;
  nginx: { container: string; files: string[]; targets: number; note: string | null }[];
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

/** Splits what someone typed into host and port, the way the backend reads it. */
export function splitTarget(input: string): { host: string; port: number | null; url: boolean } {
  const text = input.trim();
  const url = /^https?:\/\//i.test(text);
  const authority = text.replace(/^https?:\/\//i, "").split(/[/?#]/)[0] ?? "";
  const v6 = authority.match(/^\[([^\]]+)\](?::(\d+))?$/);
  const [host, port] = v6 ? [v6[1], v6[2]] : authority.split(":");
  const parsed = port && /^\d+$/.test(port) ? Number(port) : null;
  return { host: host ?? "", port: parsed ?? (url ? (/^https:/i.test(text) ? 443 : 80) : null), url };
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
  pending: "Waiting",
  running: "Running",
  pass: "Passed",
  warn: "Warning",
  fail: "Failed",
  skipped: "Skipped",
};

export function formatProbeTime(ms: number | null): string {
  if (ms == null) return "";
  return ms === 0 ? "<10 ms" : ms < 1000 ? `${ms} ms` : `${(ms / 1000).toFixed(1)} s`;
}

const fence = (text: string, lang = "") => {
  const ticks = text.includes("```") ? "````" : "```";
  return `${ticks}${lang}\n${text}\n${ticks}`;
};

/** A trace as Markdown, for issues and chat. */
export function traceMarkdown(report: TraceReport): string {
  const target = report.port != null && !report.url && !report.target.includes(":") ? `${report.target}:${report.port}` : report.target;
  const lines = [
    `# Trace: ${report.source} → ${target}`,
    "",
    `- Engine: ${engineNames[report.engine]}`,
    `- From: ${report.source}`,
    `- To: ${report.target}${report.targetContainer && report.targetContainer !== report.target ? ` (${report.targetContainer})` : ""}${report.port != null ? `, port ${report.port}` : ""}`,
    `- When: ${new Date(report.startedMs).toISOString()}`,
    "",
  ];
  if (report.verdict) {
    lines.push(`**${report.verdict.status === "pass" ? "Reachable" : report.verdict.status === "warn" ? "Reachable, with a warning" : "Not reachable"}.** ${report.verdict.summary}`, "");
    if (report.verdict.fix) lines.push(`**Fix:** ${report.verdict.fix}`, "");
    if (report.verdict.snippet) lines.push(fence(report.verdict.snippet), "");
  }
  lines.push("## Steps", "");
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

/** Runs one trace at a time as a cancellable job; leaving the page cancels it, which removes its helpers. */
export function useTrace() {
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const [state, setState] = useState<TraceState>({ phase: "idle" });
  const job = useRef<string | null>(null);

  const cancel = useCallback(() => {
    if (job.current) void api.cancelJob(job.current);
  }, []);

  useEffect(() => cancel, [cancel]);

  const start = useCallback(
    (request: TraceRequest) => {
      cancel();
      const id = crypto.randomUUID();
      job.current = id;
      setState({ phase: "running", report: null });
      const mine = () => job.current === id;
      api
        .netdiagTrace(engine, request, id, (report) => {
          if (mine()) setState({ phase: "running", report });
        })
        .then((report) => {
          if (mine()) setState({ phase: "done", report });
        })
        .catch((error: EngineErrorPayload) => {
          if (!mine()) return;
          setState((s) => {
            const report = "report" in s ? s.report : null;
            return error.code === "cancelled" ? { phase: "cancelled", report } : { phase: "error", error, report };
          });
        })
        .finally(() => {
          if (mine()) job.current = null;
          // The helper image may have just been pulled.
          if (request.allowPull) void queryClient.invalidateQueries({ queryKey: [engine, "netdiag"] });
        });
    },
    [cancel, engine, queryClient],
  );

  const reset = useCallback(() => {
    cancel();
    job.current = null;
    setState({ phase: "idle" });
  }, [cancel]);

  return { state, start, cancel, reset };
}
