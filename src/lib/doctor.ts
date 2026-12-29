import { Channel } from "@tauri-apps/api/core";
import { useQuery } from "@tanstack/react-query";
import { useCallback, useEffect, useSyncExternalStore } from "react";
import { call, engineNames, type EngineErrorPayload, type EngineKind } from "./api";
import { useActivity } from "./activity";
import { useActiveKind } from "./engine";
import { t } from "./i18n";
import { formatProbeTime, stepStatusLabel, type StepStatus } from "./netdiag";
import type { CertificateInfo } from "./network";
export { DEFAULT_TARGET, doctorHref, imageTarget, isNetworkError, registryTarget, transferReference } from "./doctorLinks";

/**
 * Network Doctor (docs/specs/w2-network-doctor.md, `src-tauri/src/netdiag/doctor`): the way out
 * from a container, through where its engine runs and this computer, past the proxy, to a host on
 * the internet. It runs as an Activity job, so leaving the page doesn't stop it.
 */

export type Hop = "container" | "engine" | "host" | "proxy" | "target";
export const HOPS: Hop[] = ["container", "engine", "host", "proxy", "target"];

export interface DoctorStep {
  id: string;
  hop: Hop;
  title: string;
  status: StepStatus;
  summary: string;
  explanation: string | null;
  evidence: { command: string; output: string }[];
  elapsedMs: number | null;
}

export interface HopView {
  hop: Hop;
  label: string;
  status: StepStatus;
}

export type FixKind = "applyProxy" | "passProxy" | "trustCertificate" | "changeSubnet" | "setDns" | "freePort" | "manual";

export interface DoctorFix {
  kind: FixKind;
  title: string;
  detail: string;
  snippet: string | null;
  engine: EngineKind | null;
  certificate: CertificateInfo | null;
  network: string | null;
  subnet: string | null;
  avoid: string[];
  href: string | null;
}

export interface DoctorVerdict {
  status: StepStatus;
  summary: string;
  /** The first hop where the way out breaks. */
  hop: Hop | null;
  fixes: DoctorFix[];
}

export interface DoctorReport {
  engine: EngineKind;
  source: string | null;
  sourceLabel: string;
  target: string;
  host: string;
  port: number;
  tls: boolean;
  url: string;
  helperImage: string;
  proxy: string | null;
  hops: HopView[];
  startedMs: number;
  elapsedMs: number | null;
  steps: DoctorStep[];
  verdict: DoctorVerdict | null;
}

export interface DoctorRequest {
  /** A running container by ID or name; null starts a new container. */
  source: string | null;
  target: string | null;
  allowPull: boolean;
}

export interface DoctorContext {
  helperImage: string;
  helperInstalled: boolean;
  defaultTarget: string;
}

/** Starting from an existing container: Apple's containers can't, each being a VM of its own. */
export const SOURCE_CAPABILITY = "network.doctor.source";

export const doctorApi = {
  context: (engine: EngineKind) => call<DoctorContext>("netdiag_doctor_context", { engine }),
  run: (engine: EngineKind, request: DoctorRequest, jobId: string, onProgress: (report: DoctorReport) => void) => {
    const channel = new Channel<DoctorReport>();
    channel.onmessage = onProgress;
    return call<DoctorReport>("netdiag_doctor", { engine, request, jobId, onProgress: channel });
  },
  /** Adds a certificate a recent run found at the top of a chain that isn't public. */
  trust: (fingerprint: string) => call<void>("netdiag_doctor_trust", { fingerprint }),
};

export const doctorContextKey = (engine: EngineKind) => [engine, "netdiag", "doctor"];

export function useDoctorContext(enabled = true) {
  const engine = useActiveKind();
  return useQuery({ queryKey: doctorContextKey(engine), queryFn: () => doctorApi.context(engine), enabled, staleTime: 60_000, refetchOnWindowFocus: false });
}

// ───────────── Words ─────────────

/** "WSL Containers' network", "api's network". */
export const possessive = (name: string) => (name.endsWith("s") ? `${name}'` : `${name}'s`);

export const verdictWord: Record<"pass" | "warn" | "fail", string> = {
  get pass() { return t("doctor.verdict.pass", "The way out works"); },
  get warn() { return t("doctor.verdict.warn", "The way out works, with a warning"); },
  get fail() { return t("doctor.verdict.fail", "The way out is broken"); },
};

export function verdictTitle(verdict: DoctorVerdict): string {
  const word = verdict.status in verdictWord ? verdictWord[verdict.status as keyof typeof verdictWord] : stepStatusLabel[verdict.status];
  return `${word}: ${verdict.summary}`;
}

/** Group headings: where along the way each set of steps looks, from the hop labels the run sends. */
export function hopHeading(hop: Hop, report: Pick<DoctorReport, "hops" | "engine">): string {
  const label = report.hops.find((h) => h.hop === hop)?.label;
  switch (hop) {
    case "container":
      return !label || label === "New container" ? t("doctor.hop.newContainer", "A new container") : label;
    case "engine":
      return t("doctor.hop.engine", "Where {{engine}} runs", { engine: engineNames[report.engine] });
    case "host":
      return label ?? t("doctor.hop.host", "This computer");
    case "proxy":
      return label && label !== "No proxy" ? t("doctor.hop.proxyAt", "The proxy at {{proxy}}", { proxy: label }) : t("doctor.hop.proxy", "The proxy");
    case "target":
      return label ?? t("doctor.hop.target", "The target");
  }
}

const finished = (s: StepStatus) => s === "pass" || s === "warn" || s === "fail" || s === "skipped";

/** A finished step as one line of the job's output in Activity. */
export function stepLine(step: DoctorStep): string {
  return `${stepStatusLabel[step.status]}: ${step.title}.${step.summary ? ` ${step.summary}` : ""}`;
}

const fence = (text: string) => {
  const ticks = text.includes("```") ? "````" : "```";
  return `${ticks}\n${text}\n${ticks}`;
};

/** A run as Markdown, for issues and chat. */
export function doctorMarkdown(report: DoctorReport): string {
  const lines = [
    `# ${t("doctor.markdown.title", "Network Doctor: {{from}} to {{to}}", { from: report.sourceLabel, to: report.target })}`,
    "",
    `- ${t("doctor.markdown.engine", "Engine: {{engine}}", { engine: engineNames[report.engine] })}`,
    `- ${t("doctor.markdown.from", "From: {{from}}", { from: report.sourceLabel })}`,
    `- ${t("doctor.markdown.to", "To: {{to}}", { to: report.url })}`,
    `- ${report.proxy != null ? t("doctor.markdown.proxy", "Proxy: {{proxy}}", { proxy: report.proxy }) : t("doctor.markdown.noProxy", "Proxy: none")}`,
    `- ${t("doctor.markdown.when", "When: {{time}}", { time: new Date(report.startedMs).toISOString() })}${report.elapsedMs != null ? `, ${formatProbeTime(report.elapsedMs)}` : ""}`,
    "",
  ];
  if (report.verdict) {
    lines.push(`**${verdictTitle(report.verdict)}**`, "");
    for (const fix of report.verdict.fixes) {
      lines.push(`- **${fix.title}.** ${fix.detail}`);
      if (fix.snippet) lines.push("", fence(fix.snippet).replace(/^/gm, "  "), "");
    }
    lines.push("");
  }
  for (const hop of HOPS) {
    const steps = report.steps.filter((s) => s.hop === hop);
    if (!steps.length) continue;
    lines.push(`## ${hopHeading(hop, report)}`, "");
    for (const step of steps) {
      const time = formatProbeTime(step.elapsedMs);
      lines.push(`- **${step.title}**: ${stepStatusLabel[step.status]}.${step.summary ? ` ${step.summary}.`.replace(/\.\.$/, ".") : ""}${time ? ` (${time})` : ""}`);
      if (step.explanation) lines.push(`  ${step.explanation}`);
      for (const e of step.evidence) lines.push("", fence(`$ ${e.command}${e.output ? `\n${e.output}` : ""}`).replace(/^/gm, "  "));
    }
    lines.push("");
  }
  return lines.join("\n").replace(/\n{3,}/g, "\n\n").trimEnd() + "\n";
}

// ───────────── Runs ─────────────

export type DoctorState =
  | { phase: "idle" }
  | { phase: "running"; jobId: string | null; report: DoctorReport | null }
  | { phase: "done"; report: DoctorReport }
  | { phase: "cancelled"; report: DoctorReport | null }
  | { phase: "error"; error: EngineErrorPayload; report: DoctorReport | null };

const IDLE: DoctorState = { phase: "idle" };
const runs = new Map<string, DoctorState>();
const listeners = new Set<() => void>();
const onScreen = new Map<string, number>();

function setRun(key: string, state: DoctorState) {
  runs.set(key, state);
  listeners.forEach((l) => l());
}

const subscribe = (l: () => void) => (listeners.add(l), () => void listeners.delete(l));

/**
 * Network Doctor for one panel (`key`: Diagnostics, or a container's or app's trace), as an
 * Activity job. Coming back to the panel shows the run, still going or finished; a result that
 * lands while it's on screen needs no toast.
 */
export function useDoctor(key: string, href: string) {
  const engine = useActiveKind();
  const scoped = `${engine}:${key}`;
  const read = () => runs.get(scoped) ?? IDLE;
  const state = useSyncExternalStore(subscribe, read, read);
  const { runTask, cancel, notify } = useActivity();

  useEffect(() => {
    onScreen.set(scoped, (onScreen.get(scoped) ?? 0) + 1);
    return () => {
      const n = (onScreen.get(scoped) ?? 1) - 1;
      if (n > 0) onScreen.set(scoped, n);
      else onScreen.delete(scoped);
    };
  }, [scoped]);

  const running = state.phase === "running" ? state.jobId : null;

  const start = useCallback(
    (request: DoctorRequest, label: { from: string; to: string }) => {
      if (running) cancel(running);
      let latest: DoctorReport | null = null;
      setRun(scoped, { phase: "running", jobId: null, report: null });
      runTask(
        engine,
        t("doctor.job.title", "Network Doctor: {{from}} to {{to}}", { from: label.from, to: label.to }),
        async (jobId, onOutput) => {
          setRun(scoped, { phase: "running", jobId, report: null });
          const said = new Set<string>();
          let over = false;
          const show = (report: DoctorReport) => {
            for (const step of report.steps) {
              if (finished(step.status) && !said.has(step.id)) {
                said.add(step.id);
                onOutput(stepLine(step));
              }
            }
          };
          try {
            const report = await doctorApi.run(engine, request, jobId, (r) => {
              if (over) return;
              latest = r;
              show(r);
              setRun(scoped, { phase: "running", jobId, report: r });
            });
            over = true;
            show(report);
            if (report.verdict) onOutput(verdictTitle(report.verdict));
            setRun(scoped, { phase: "done", report });
            const verdict = report.verdict;
            if (verdict && !onScreen.has(scoped)) {
              notify(
                {
                  tone: verdict.status === "pass" ? "ok" : verdict.status === "warn" ? "warn" : "danger",
                  title: t("doctor.toast.verdict", { pass: "Network Doctor: the way out works", warn: "Network Doctor: the way out works, with a warning", other: "Network Doctor: the way out is broken" }, { select: verdict.status }),
                  description: verdict.summary,
                  action: { label: t("doctor.toast.viewResult", "View Result"), href },
                },
                verdict.status === "fail" ? "failure" : "success",
              );
            }
          } catch (e) {
            over = true;
            const error = e as EngineErrorPayload;
            setRun(scoped, error.code === "cancelled" ? { phase: "cancelled", report: latest } : { phase: "error", error, report: latest });
            throw e;
          }
        },
        // The run's own toast above carries the verdict; the job's success toast would only repeat it.
        { title: t("doctor.job.checked", "Network Doctor checked the way to {{to}}", { to: label.to }), invalidate: ["netdiag"], quiet: () => true, quietFailure: () => onScreen.has(scoped) },
      );
    },
    [cancel, engine, href, notify, running, runTask, scoped],
  );

  const stop = useCallback(() => {
    if (running) cancel(running);
  }, [cancel, running]);

  return { state, start, cancel: stop };
}

/** Test hook: forgets every run. */
export function resetDoctorRuns() {
  runs.clear();
  onScreen.clear();
  listeners.forEach((l) => l());
}
