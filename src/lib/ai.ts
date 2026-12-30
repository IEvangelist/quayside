import { Channel, invoke } from "@tauri-apps/api/core";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useSyncExternalStore } from "react";
import { toEngineError, type EngineKind, type McpPrompt } from "./api";
import { recordIpc } from "./diagnostics";
import { t } from "./i18n";
import type { TraceReport } from "./netdiag";

/** AI in Quayside (docs/ai.md): settings, the assistant (its panel opens with `openAssist`), and Fix with AI's diff. */

export type ProviderKind = "off" | "copilot" | "openAi" | "local";
export type LocalPreset = "ollama" | "foundryLocal" | "other";
export type WireApi = "completions" | "responses";
export type GitHubAuth = "automatic" | "token";
export type SecretKind = "providerKey" | "gitHubToken";

export interface AiSettings {
  provider: ProviderKind;
  preview: boolean;
  /** Empty is Auto. */
  copilotModel: string;
  githubAuth: GitHubAuth;
  endpoint: string;
  endpointModel: string;
  wireApi: WireApi;
  localPreset: LocalPreset;
  /** Empty uses the preset's usual address. */
  localEndpoint: string;
  localModel: string;
  /** Which speech-to-text the mic in Ask Quayside uses. */
  dictation: Dictation;
  /** Diagnose new problems in the background with read-only tools. Off by default. */
  backgroundDiagnosis: boolean;
}

export type Dictation = "auto" | "system" | "model" | "off";

/** What this computer offers for dictation (docs/ai.md). */
export interface VoiceStatus {
  /** The system's recognizer that Quayside drives itself: Windows speech recognition on Windows. */
  system: { kind: "windows" | null; available: boolean; note: string | null };
  /** The on-device model Quayside downloads on first use; `diskBytes` and `folder` once it's installed. */
  model: { installed: boolean; supported: boolean; name: string; runtime: string; downloadBytes: number | null; diskBytes: number | null; folder: string | null };
}

/** What a recognizer heard. The on-device model also says when it takes audio (`started`) and when it's loaded (`ready`). */
export type VoiceEvent = { kind: "started" } | { kind: "ready" } | { kind: "partial"; text: string } | { kind: "final"; text: string };

export interface RuntimeStatus {
  installed: boolean;
  version: string;
  sdkVersion: string;
  /** "quayside" is Quayside's own copy; "sdk" is the SDK's build cache on a development machine. */
  source: "quayside" | "sdk" | null;
  downloadBytes: number | null;
  supported: boolean;
}

export interface AiView {
  settings: AiSettings;
  hasProviderKey: boolean;
  hasGithubToken: boolean;
  credentialStore: boolean;
  runtime: RuntimeStatus;
  /** "GitHub Copilot · Auto" once the provider is set up and the runtime is here. */
  ready: string | null;
  /** The providers an organization's managed settings allow (none when it turned AI off), and where it says so. */
  managed?: { allowed: ProviderKind[]; source: string } | null;
}

export interface CopilotStatus {
  signedIn: boolean;
  login: string | null;
  source: string | null;
  message: string | null;
}

export interface ModelOption {
  id: string;
  name: string;
}

export interface ConnectionTest {
  ok: boolean;
  message: string;
  models: string[];
}

export type AssistKind =
  | "failure"
  | "logEntry"
  | "trace"
  | "fix"
  | "containerStopped"
  | "containerUnhealthy"
  | "app"
  | "kubeApp"
  | "vulnerability"
  | "insight"
  | "ask"
  | "dockerfile"
  | "harden"
  | "space"
  | "performance"
  | "containerize";

export interface JobFacts {
  kind: string;
  title: string;
  error: string;
  detail?: string | null;
  output?: string[];
  failedStep?: { instruction: string; output: string[] } | null;
  startedMs?: number;
  endedMs?: number;
}

export interface LogFacts {
  container: string;
  image?: string | null;
  level?: string | null;
  timestamp?: string | null;
  format?: string | null;
  message: string;
  raw: string;
  trace: string[];
  fields: [string, string][];
  before: string[];
  after: string[];
}

export interface TraceFacts {
  source: string;
  target: string;
  host: string;
  port: number | null;
  protocol: "tcp" | "udp";
  url: string | null;
  targetContainer: string | null;
  steps: { title: string; status: string; summary: string; explanation: string | null; evidence: { command: string; output: string }[] }[];
  verdict: { status: string; summary: string; fix: string | null; snippet: string | null } | null;
}

export interface FindingFacts {
  id: string;
  kind: string;
  severity: string;
  containers: string[];
  title: string;
  detail: string;
  fix: string;
  snippet: string | null;
}

export type AssistInput =
  | { assist: "failure"; engine: EngineKind; job: JobFacts }
  | { assist: "logEntry"; engine: EngineKind; entry: LogFacts }
  | { assist: "trace"; engine: EngineKind; trace: TraceFacts }
  | { assist: "fix"; engine: EngineKind; file: string; finding: FindingFacts }
  /** Quayside reads the container's state, health log and recent logs itself; `at` is a moment picked on its timeline (Diagnose From Here). */
  | { assist: "container"; engine: EngineKind; id: string; trouble: ContainerTrouble; at?: number }
  /** Quayside reads the app's containers, their logs and its checks itself; `at` is a moment picked on its timeline. */
  | { assist: "app"; engine: EngineKind; name: string; at?: number }
  /** Quayside reads the Kubernetes app's workloads, pods, events and troubled containers' logs itself. */
  | { assist: "kubeApp"; engine: EngineKind; id: string }
  | { assist: "vulnerability"; engine: EngineKind; image: string; vulnerability: VulnFacts }
  /** One of Quayside's own insights (lib/insights.ts); for a container, Quayside adds its state and recent logs. */
  | { assist: "insight"; engine: EngineKind; insight: InsightFacts }
  /** A question from Ask Quayside, with the page it was asked on; Quayside adds what it knows about both. */
  | { assist: "ask"; engine: EngineKind; question: string; context: AskContext }
  /** Smaller, faster images: Quayside reads the build's Dockerfile, .dockerignore and the image's layers itself. */
  | { assist: "dockerfile"; engine: EngineKind; build: string }
  /** Healthchecks, restart policies, limits and the like: Quayside reads the app and its compose file itself. */
  | { assist: "harden"; engine: EngineKind; name: string }
  /** What's safe to delete: Quayside reads disk use and what uses each image and volume itself. */
  | { assist: "space"; engine: EngineKind }
  /** Why a container is slow: Quayside reads its limits, a stats sample and its logs itself. */
  | { assist: "performance"; engine: EngineKind; id: string }
  /** Refine with AI on Containerize a Folder: the drafts as the page holds them; Quayside reads the folder again itself. */
  | { assist: "containerize"; engine: EngineKind; folder: string; files: { name: string; text: string }[] };

/** Where a question was asked: the page in words, its route, and the object on it. */
export interface AskContext {
  page: string;
  route: string;
  subject: AskSubject | null;
}

export interface AskSubject {
  kind: "container" | "app" | "image" | "volume" | "network" | "build";
  id: string;
  name: string;
}

/** An insight as the AI receives it: what Quayside noticed, its evidence and its recommendation. */
export interface InsightFacts {
  id: string;
  kind: string;
  severity: "info" | "warning" | "problem";
  subject: { kind: "container" | "app" | "image" | "volume" | "engine" | "pod"; id: string; name: string };
  title: string;
  detail: string;
  recommendation: string;
  evidence: string[];
}

export type ContainerTrouble = "stopped" | "unhealthy";

export interface VulnFacts {
  id: string;
  severity: string;
  package: string;
  installed: string;
  fixed: string | null;
  title: string | null;
  url: string | null;
}

/** A request exactly as it will be sent. */
export interface AssistPreview {
  id: string;
  assist: AssistKind;
  name: string;
  provider: string;
  model: string;
  system: string;
  prompt: string;
  redactions: number;
  /** Whether to show this before sending ("Show each request before sending" on the AI page). Off by default. */
  confirm: boolean;
}

export type AgentStepStatus = "running" | "done" | "failed" | "denied" | "unanswered";

/** One tool call the assistant made, as the panel's timeline shows it. */
export interface AgentStep {
  id: number;
  tool: string;
  /** In plain words: "Read the last 100 lines of logs from api". */
  title: string;
  status: AgentStepStatus;
  effect: "read" | "change" | "destroy";
  /** What the model read, redacted and cut short. */
  evidence: string | null;
}

/** What an approval card asks: exactly what will happen, and for a file edit the diff. Same shape as an MCP prompt. */
export type AgentPrompt = McpPrompt;

/** What streams in while the assistant works: one turn's events, in order. */
export type AssistEvent =
  | { kind: "status"; text: string }
  | { kind: "delta"; text: string }
  /** What it said before using tools: the answer so far moves into the timeline. */
  | { kind: "note"; text: string }
  | { kind: "step"; step: AgentStep }
  /** A tool call waits for Approve or Deny; `step` is the call. */
  | { kind: "approval"; step: number; prompt: AgentPrompt }
  | { kind: "approvalClosed"; promptId: number }
  /** The question used all its tool calls. */
  | { kind: "limit"; text: string };

export interface DiffLine {
  kind: "context" | "add" | "remove" | "gap";
  old: number | null;
  new: number | null;
  text: string;
}

export interface FixProposal {
  file: string;
  hash: string;
  patched: string;
  diff: DiffLine[];
  canApply: boolean;
  note: string | null;
  resolves: boolean | null;
}

export interface AssistAnswer {
  text: string;
  fix: FixProposal | null;
  /** For Refine with AI, the drafts with the answer's changes made. */
  refine?: import("./containerize").Refinement | null;
  /** Where follow-ups go while the conversation stays open. */
  conversation: string | null;
  /** Tool calls this turn. */
  steps: number;
  /** Values hidden from tool results (and the question) this turn. */
  hidden: number;
  /** Tokens this turn, and Copilot's charge in AI credits when it reported one for every call; null when the provider didn't say. */
  usage: AnswerUsage | null;
}

export interface AnswerUsage {
  inputTokens: number;
  outputTokens: number;
  credits: number | null;
}

async function call<T>(command: string, args?: Record<string, unknown> | Uint8Array): Promise<T> {
  const at = Date.now();
  const started = performance.now();
  try {
    const result = await invoke<T>(command, args);
    recordIpc(command, at, performance.now() - started, null);
    return result;
  } catch (error) {
    const engineError = toEngineError(error);
    recordIpc(command, at, performance.now() - started, engineError);
    throw engineError;
  }
}

export const aiApi = {
  settings: () => call<AiView>("ai_settings"),
  save: (settings: AiSettings) => call<AiView>("ai_settings_save", { settings }),
  saveSecret: (secret: SecretKind, value: string) => call<AiView>("ai_secret_save", { secret, value }),
  forgetSecret: (secret: SecretKind) => call<AiView>("ai_secret_forget", { secret }),
  installRuntime: (jobId: string, onOutput: (line: string) => void) => {
    const channel = new Channel<string>();
    channel.onmessage = onOutput;
    return call<AiView>("ai_runtime_install", { jobId, onOutput: channel });
  },
  removeRuntime: () => call<AiView>("ai_runtime_remove"),
  copilotStatus: () => call<CopilotStatus>("ai_copilot_status"),
  models: () => call<ModelOption[]>("ai_models"),
  test: () => call<ConnectionTest>("ai_test"),
  detectLocal: (preset: LocalPreset) => call<string | null>("ai_local_detect", { preset }),
  prepare: (input: AssistInput) => call<AssistPreview>("ai_assist_prepare", { input }),
  run: (id: string, jobId: string, onEvent: (event: AssistEvent) => void, background = false) => {
    const channel = new Channel<AssistEvent>();
    channel.onmessage = onEvent;
    return call<AssistAnswer>("ai_assist_run", { id, jobId, onEvent: channel, background });
  },
  /** A follow-up in the same conversation, with its own job id for Stop. */
  followUp: (conversation: string, question: string, jobId: string, onEvent: (event: AssistEvent) => void) => {
    const channel = new Channel<AssistEvent>();
    channel.onmessage = onEvent;
    return call<AssistAnswer>("ai_assist_follow_up", { conversation, question, jobId, onEvent: channel });
  },
  /** Approve or Deny on an approval card in the turn running as `jobId`. */
  decide: (jobId: string, promptId: number, approve: boolean) => call<void>("ai_agent_decide", { jobId, promptId, approve }),
  /** Ends a conversation when its panel closes. */
  end: (conversation: string) => call<void>("ai_assist_end", { conversation }),
  applyFix: (file: string, hash: string, patched: string) => call<void>("ai_fix_apply", { file, hash, patched }),
  voiceStatus: () => call<VoiceStatus>("ai_voice_status"),
  installVoiceModel: (jobId: string, onOutput: (line: string) => void) => {
    const channel = new Channel<string>();
    channel.onmessage = onOutput;
    return call<VoiceStatus>("ai_voice_model_install", { jobId, onOutput: channel });
  },
  removeVoiceModel: () => call<VoiceStatus>("ai_voice_model_remove"),
  /** Dictates with the on-device model until the job is cancelled, taking audio from `feedVoice`. */
  streamVoice: (jobId: string, onEvent: (event: VoiceEvent) => void) => {
    const channel = new Channel<VoiceEvent>();
    channel.onmessage = onEvent;
    return call<void>("ai_voice_stream", { jobId, onEvent: channel });
  },
  /** 16 kHz mono 16-bit PCM for a running `streamVoice`, sent raw after the job id. */
  feedVoice: (jobId: string, pcm: Uint8Array) => {
    const body = new Uint8Array(jobId.length + pcm.length);
    body.set(new TextEncoder().encode(jobId));
    body.set(pcm, jobId.length);
    return call<void>("ai_voice_feed", body);
  },
  /** Listens with the system recognizer until the job is cancelled. */
  listen: (jobId: string, onEvent: (event: VoiceEvent) => void) => {
    const channel = new Channel<VoiceEvent>();
    channel.onmessage = onEvent;
    return call<void>("ai_voice_listen", { jobId, onEvent: channel });
  },
};

export const VOICE_KEY = ["ai", "voice"] as const;

/** What this computer offers for dictation. */
export function useVoice(enabled = true) {
  return useQuery({ queryKey: VOICE_KEY, queryFn: aiApi.voiceStatus, staleTime: 5 * 60_000, enabled });
}

export const AI_KEY = ["ai", "settings"] as const;

/** AI settings and status, shared by Settings and every assist button. */
export function useAi() {
  return useQuery({ queryKey: AI_KEY, queryFn: aiApi.settings, staleTime: Infinity });
}

/** Whether assists should show at all: a provider is chosen. Off shows nothing, anywhere. */
export function useAiOn(): boolean {
  const { data } = useAi();
  return !!data && data.settings.provider !== "off";
}

/** AI's state in a few words, for Settings and the status bar. The AI page says more. */
export function aiStateLine(view: AiView | undefined): { tone: "ok" | "warn" | "idle"; text: string } | null {
  if (!view) return null;
  if (view.settings.provider === "off") return { tone: "idle", text: t("ai.stateLine.off", "Off") };
  return view.ready && view.runtime.installed ? { tone: "ok", text: t("ai.stateLine.ready", "Ready: {{provider}}", { provider: view.ready }) } : { tone: "warn", text: t("ai.stateLine.almostReady", "Almost ready") };
}

/** Saves a change and updates everything that reads the settings. */
export function useAiUpdate() {
  const queryClient = useQueryClient();
  return useCallback(
    async (change: AiView | Promise<AiView>) => {
      const view = await change;
      queryClient.setQueryData(AI_KEY, view);
      void queryClient.invalidateQueries({ queryKey: ["ai"], predicate: (q) => q.queryKey[1] !== "settings" });
      return view;
    },
    [queryClient],
  );
}

/** The prose part of a Fix with AI answer while it streams: edit blocks are shown as a diff once done. */
export function visibleAnswer(text: string, assist: AssistKind | AssistInput["assist"]): { text: string; editing: boolean } {
  if (assist !== "fix" && assist !== "containerize") return { text, editing: false };
  // Refine with AI names each file its blocks change on a `File:` line before them.
  const at = text.search(assist === "containerize" ? /^\s*(?:<{7}|(?:\*\*)?File:)/m : /^\s*<{7}/m);
  if (at < 0) return { text, editing: false };
  const before = text.slice(0, at).replace(/\n\s*(```+|~~~+)[\w-]*\s*$/, "");
  return { text: before.trimEnd(), editing: true };
}

/** A trace report's facts, as the trace panel has them. */
export function traceFacts(report: TraceReport): TraceFacts {
  return {
    source: report.source,
    target: report.target,
    host: report.host,
    port: report.port,
    protocol: report.protocol,
    url: report.url,
    targetContainer: report.targetContainer,
    steps: report.steps.map((s) => ({ title: s.title, status: s.status, summary: s.summary, explanation: s.explanation, evidence: s.evidence })),
    verdict: report.verdict,
  };
}

/** A failed job's facts, as the Activity panel has them. */
export function jobFacts(job: {
  kind: string;
  title: string;
  error?: { message: string; detail: string | null } | null;
  output: string[];
  startedAt: number;
  endedAt?: number;
  build?: { steps: { status: string; instruction: string; output: string[] }[] } | null;
}): JobFacts {
  const failed = job.build?.steps.find((s) => s.status === "failed");
  return {
    kind: job.kind,
    title: job.title,
    // i18n-ignore: a fact for the model, which the backend's English prompt (src-tauri/src/ai/context.rs) names "Error"
    error: job.error?.message ?? "It failed without a message.",
    detail: job.error?.detail ?? null,
    output: job.output.slice(-60),
    failedStep: failed ? { instruction: failed.instruction, output: failed.output.slice(-60) } : null,
    startedMs: job.startedAt,
    endedMs: job.endedAt,
  };
}

/**
 * What's wrong with a container, when there's something an assist can explain: it exited with an
 * error, was killed for memory, keeps restarting, or fails its health check. `inspect` (raw JSON)
 * adds the exit code and out-of-memory flag the list's status text may not carry.
 */
export function containerTrouble(c: { state: string; health: string | null; status?: string }, inspect?: unknown): ContainerTrouble | null {
  if (c.health === "unhealthy") return "unhealthy";
  if (c.state === "restarting" || c.state === "dead") return "stopped";
  if (c.state !== "exited") return null;
  const root = inspect && typeof inspect === "object" ? (Array.isArray(inspect) ? inspect[0] : inspect) : null;
  const state = (root as { State?: { ExitCode?: unknown; OOMKilled?: unknown } } | null)?.State;
  if (state?.OOMKilled === true) return "stopped";
  const code = typeof state?.ExitCode === "number" ? state.ExitCode : Number(/exited \((-?\d+)\)/i.exec(c.status ?? "")?.[1] ?? NaN);
  return Number.isFinite(code) && code !== 0 ? "stopped" : null;
}

/** Each trouble's assist, as its button reads in the window's language; the AI history finds its answers by the assist, not this label. */
export const TROUBLE_LABEL: Record<ContainerTrouble, string> = {
  get stopped() {
    return t("ai.assist.diagnose", "Diagnose");
  },
  get unhealthy() {
    return t("ai.assist.diagnose", "Diagnose");
  },
};

/** What a build in the history is called: its first tag, or its folder. */
export function buildName(record: { spec: { tags: string[]; context: string } }): string {
  // i18n-ignore: part of a build's subject in the AI history, matched on later
  return record.spec.tags[0] || record.spec.context.split(/[\\/]/).filter(Boolean).pop() || "image";
}

/** Diagnose for a failed build in the history, the same from its page and the AI page. */
export function buildFailureRequest(record: {
  engine: EngineKind;
  spec: { tags: string[]; context: string };
  error: string | null;
  progress: { steps: { status: string; instruction: string; output: string[] }[]; error: string | null };
  startedMs: number;
  finishedMs: number | null;
}): AssistRequest {
  // i18n-ignore: the subject of its answer in the AI history, matched on later
  const title = `Build ${buildName(record)}`;
  return {
    label: t("ai.assist.diagnose", "Diagnose"),
    subject: title,
    input: () => ({
      assist: "failure",
      engine: record.engine,
      job: jobFacts({
        kind: "build",
        title,
        // i18n-ignore: a fact for the model, in the backend's English prompt
        error: { message: record.error ?? "The build failed.", detail: record.progress.error },
        output: [],
        startedAt: record.startedMs,
        endedAt: record.finishedMs ?? undefined,
        build: record.progress,
      }),
    }),
  };
}

/**
 * An assist someone can ask for: the button's label ("Diagnose", "Explain", "Fix with AI"), what it's
 * about, and its facts. `openAssist` opens it in a dialog; every one is a session with Quayside's tools,
 * so it can investigate further, propose changes as approval cards, and take follow-up questions.
 */
export interface AssistRequest {
  label: string;
  subject: string;
  input: () => AssistInput;
}

type Listener = () => void;

function store<T>(initial: T) {
  let value = initial;
  const listeners = new Set<Listener>();
  return {
    get: () => value,
    set: (next: T) => {
      value = next;
      listeners.forEach((l) => l());
    },
    subscribe: (l: Listener) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
  };
}

/** The assist open in a dialog: from a row's menu or the command palette, where there's no room inline. */
const dialog = store<(AssistRequest & { key: number }) | null>(null);

export function openAssist(request: AssistRequest) {
  dialog.set({ ...request, key: Date.now() });
}

export function closeAssist() {
  dialog.set(null);
}

export function useAssistDialog() {
  return useSyncExternalStore(dialog.subscribe, dialog.get);
}

/** Assists showing on screen right now, so the command palette can offer them. */
const shown = new Map<string, AssistRequest>();
const explainables = store<AssistRequest[]>([]);

export function registerExplainable(id: string, request: AssistRequest): () => void {
  shown.set(id, request);
  explainables.set([...shown.values()]);
  return () => {
    shown.delete(id);
    explainables.set([...shown.values()]);
  };
}

export const explainablesNow = explainables.get;
export const subscribeExplainables = explainables.subscribe;

export function useExplainables(): AssistRequest[] {
  return useSyncExternalStore(explainables.subscribe, explainables.get);
}
