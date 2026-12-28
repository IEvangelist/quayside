/**
 * Local models (Labs flag `local-models`, docs: local-models): the model servers on this computer
 * and the models each keeps, from src-tauri/src/models. Quayside asks each server on 127.0.0.1, and
 * only while the Models page or AI setup is on screen: nothing polls otherwise.
 */
import { Channel } from "@tauri-apps/api/core";
import { useQuery } from "@tanstack/react-query";
import { BrainCircuit, CircleAlert, CircleCheck, CircleDashed, Contrast, Cpu, KeyRound, LoaderCircle, TriangleExclamationPoint } from "lucide-react";
import type { LampSpec } from "../components/status";
import type { AiSettings, AiView, LocalPreset } from "./ai";
import { call, type PullProgress } from "./api";
import { useFeature } from "./features";
import { formatBytes, formatCount, pluralize } from "./format";
import { usePageVisible } from "./queries";

/** The Models page's glyph. The sidebar loads it from here, with the rest of this module, so it isn't in startup. */
export const ModelsIcon = BrainCircuit;

export type Provider = "ollama" | "modelRunner" | "lmStudio" | "foundryLocal" | "aiLab" | "llamaCpp";

export type ServerState = { kind: "running" } | { kind: "notFound" } | { kind: "needsKey" } | { kind: "checking" } | { kind: "error"; message: string };

/** A server that answers beyond this computer and takes requests without a key. */
export interface Exposure {
  /** Where it listens, as the OS reports it: `0.0.0.0:11434`. */
  listens: string[];
  fix: string;
  snippet?: string;
}

export type FitLamp = "unknown" | "fits" | "partly" | "cpu";

export interface Fit {
  lamp: FitLamp;
  /** About how much memory it needs: its weights, the context's cache and buffers. */
  needBytes?: number;
  /** The context, in tokens, the estimate assumes. */
  context?: number;
  /** The share of it in GPU memory, from 0 to 1. */
  onGpu?: number;
  /** The server's own numbers, for a model it has loaded. */
  measured: boolean;
}

export interface Loaded {
  bytes?: number;
  gpuBytes?: number;
  context?: number;
  /** When the server unloads it, unless it's used again (RFC 3339). */
  until?: string;
}

export interface Model {
  /** What requests name it: `smollm:135m`, `ai/smollm2:latest`. */
  id: string;
  family?: string;
  parameters?: string;
  quantization?: string;
  format?: string;
  sizeBytes?: number;
  contextLength?: number;
  kind: "chat" | "embedding";
  /** Trained to call tools, which Quayside's assists use. Absent when the server doesn't say. */
  tools?: boolean;
  vision?: boolean;
  loaded?: Loaded;
  fit: Fit;
  modified?: string;
}

export interface Server {
  provider: Provider;
  name: string;
  state: ServerState;
  /** Where it answers, or where Quayside looked while it isn't found. */
  address: string;
  /** Its OpenAI-style API, for apps and Quayside's AI. */
  api: string;
  version?: string;
  models: Model[];
  exposure?: Exposure;
  /** The program holding its port. */
  process?: string;
  /** Quayside pulls and removes its models. */
  manages: boolean;
  note?: string;
  ms: number;
}

export interface GpuSummary {
  name: string;
  memoryBytes: number;
  /** Memory it shares with the system (Apple silicon). */
  shared: boolean;
}

export interface ModelsView {
  servers: Server[];
  gpu?: GpuSummary;
  checkedMs: number;
  tookMs: number;
}

export interface ServerRef {
  provider: Provider;
  address: string;
}

export interface TestResult {
  prompt: string;
  reply: string;
  tokens?: number;
  tokensPerSecond?: number;
  firstTokenMs?: number;
  loadMs?: number;
  totalMs: number;
  /** It stopped at the token limit rather than finishing. */
  cutShort: boolean;
}

export type TestEvent = { kind: "text"; text: string };

/** Who serves an app's model (Compose `models:`). */
export type ServedBy = { kind: "modelRunner" } | { kind: "ollama"; service: string; name: string | null };

/** One model an app's compose file declares, for its graph and Services tab. */
export interface AppModelInfo {
  key: string;
  model: string;
  usedBy: string[];
  /** Absent until the app starts with Local models on. */
  servedBy?: ServedBy;
  contextSize?: number;
}

export const modelsApi = {
  scan: (refresh = false) => call<ModelsView>("models_scan", { refresh }),
  /** Sends Test's one prompt; the reply streams to `onText` in batches. */
  test: (server: ServerRef, model: string, jobId: string, onText: (text: string) => void) => {
    const channel = new Channel<TestEvent>();
    channel.onmessage = (e) => onText(e.text);
    return call<TestResult>("models_test", { server, model, jobId, onEvent: channel });
  },
  pull: (server: ServerRef, model: string, jobId: string, onProgress: (progress: PullProgress) => void) => {
    const channel = new Channel<PullProgress>();
    channel.onmessage = onProgress;
    return call<void>("models_pull", { server, model, jobId, onProgress: channel });
  },
  remove: (server: ServerRef, model: string) => call<ModelsView>("models_remove", { server, model }),
};

export const MODELS_KEY = ["models"] as const;
/** How often a page that shows the servers asks them again, while the window is visible. */
export const SCAN_INTERVAL = 30_000;
/** How soon to ask again while a server is still saying where it listens (Foundry Local's CLI). */
export const CHECKING_INTERVAL = 3_000;
/** The one prompt Test sends, and the most it lets a model answer (src-tauri/src/models/mod.rs). */
export const TEST_PROMPT = "In one short sentence, what does a container image hold?";
export const TEST_TOKENS = 64;

/**
 * The servers and their models, while `enabled` (the page or row showing them is on screen), the
 * flag is on and the window is visible: every 30 seconds then, and never otherwise.
 */
export function useModels(enabled = true) {
  const on = useFeature("local-models");
  const visible = usePageVisible();
  return useQuery({
    queryKey: MODELS_KEY,
    queryFn: () => modelsApi.scan(),
    enabled: on && enabled && visible,
    refetchInterval: (query) => (query.state.data?.servers.some((s) => s.state.kind === "checking") ? CHECKING_INTERVAL : SCAN_INTERVAL),
    refetchIntervalInBackground: false,
    refetchOnWindowFocus: false,
    staleTime: 5_000,
    retry: false,
  });
}

/** The Activity job title of a model pull, which the page reads back to show it under its server. */
export const pullTitle = (model: string, server: Pick<Server, "name">) => `Pull ${model} into ${server.name}`;

/** The model and server name a pull's job title names, or null for any other job. */
export function pullOf(title: string): { model: string; server: string } | null {
  const m = /^Pull (\S+) into (.+)$/.exec(title);
  return m ? { model: m[1], server: m[2] } : null;
}

export const refOf = (s: Pick<Server, "provider" | "address">): ServerRef => ({ provider: s.provider, address: s.address });

/** `127.0.0.1:11434`, from `http://127.0.0.1:11434`. */
export function hostPort(address: string): string {
  return address.replace(/^https?:\/\//, "").replace(/\/$/, "");
}

export const isRunning = (s: Server) => s.state.kind === "running";
/** Servers that answered, whatever they said. */
export const foundServers = (view: ModelsView | undefined) => view?.servers.filter((s) => s.state.kind !== "notFound") ?? [];
export const missingServers = (view: ModelsView | undefined) => view?.servers.filter((s) => s.state.kind === "notFound") ?? [];
/** Running servers Quayside can pull into: Ollama and Docker Model Runner. */
export const pullTargets = (view: ModelsView | undefined) => view?.servers.filter((s) => s.manages && isRunning(s)) ?? [];

/** "4 models on 2 servers", for the page title's meta. */
export function summary(view: ModelsView): string {
  const servers = foundServers(view);
  const models = servers.reduce((n, s) => n + s.models.length, 0);
  if (servers.length === 0) return "No servers running";
  return `${pluralize(models, "model")} on ${pluralize(servers.length, "server")}`;
}

export function serverLamp(s: Server): LampSpec {
  switch (s.state.kind) {
    case "running":
      return s.exposure ? { tone: "warn", label: "Open to your network", icon: TriangleExclamationPoint } : { tone: "ok", label: "Running", icon: CircleCheck };
    case "needsKey":
      return { tone: "warn", label: "Needs a key", icon: KeyRound };
    case "checking":
      return { tone: "info", label: "Checking", icon: LoaderCircle, spin: true };
    case "error":
      return { tone: "danger", label: "Can't read it", icon: CircleAlert };
    default:
      return { tone: "idle", label: "Not running", icon: CircleDashed };
  }
}

/** A model's GPU fit as a lamp and a word (the Lamp Rule), the line under it and how full its meter is. */
export function fitOf(model: Model, gpu: GpuSummary | undefined): { lamp: LampSpec; line: string | null; fill: number | null; over: boolean } {
  const { fit } = model;
  const need = fit.needBytes;
  const fill = need && gpu?.memoryBytes ? Math.min(1, need / gpu.memoryBytes) : null;
  const over = !!(need && gpu?.memoryBytes && need > gpu.memoryBytes);
  const needs = need ? (fit.measured ? `Uses ${formatBytes(need)}` : `Needs about ${formatBytes(need)}`) : null;
  switch (fit.lamp) {
    case "fits":
      return { lamp: { tone: "ok", label: "Fits the GPU", icon: CircleCheck }, line: needs && gpu ? `${needs} of ${formatBytes(gpu.memoryBytes)}` : needs, fill, over };
    case "partly": {
      const share = Math.round((fit.onGpu ?? 0) * 100);
      return { lamp: { tone: "warn", label: `${share}% on the GPU`, icon: Contrast }, line: needs && gpu ? `${needs}, more than ${formatBytes(gpu.memoryBytes)}` : needs, fill, over };
    }
    case "cpu":
      return { lamp: { tone: "idle", label: "Runs on the CPU", icon: Cpu }, line: gpu ? (needs ? `${needs}, more than the GPU has` : null) : needs, fill: gpu ? fill : null, over };
    default:
      return { lamp: { tone: "idle", label: "Size unknown", icon: CircleDashed }, line: null, fill: null, over: false };
  }
}

/** What the fit estimate takes into account, for its tooltip. */
export function fitExplained(model: Model): string {
  const { fit } = model;
  if (fit.measured) return "What the server reports for the model it has loaded.";
  if (!fit.needBytes) return "The server doesn't say how big this model is.";
  return `An estimate: the model's ${formatBytes(model.sizeBytes)} of weights, the cache for a ${formatCount(fit.context ?? 4096)}-token context and working buffers.`;
}

/** "1.2 GB · Q4_K_M", the size and quantization under a model's name. */
export function modelFacts(m: Model): string {
  return [m.parameters ? `${m.parameters} parameters` : null, m.family ?? null, m.quantization ?? null].filter(Boolean).join(" · ");
}

const TOKENS = new Intl.NumberFormat(undefined, { notation: "compact", maximumFractionDigits: 0 });
/** 131072 → "131K", for the Context column. */
export const contextText = (tokens: number | undefined) => (tokens ? TOKENS.format(tokens) : "");

/** Where a pull downloads from, so the dialog can say. */
export const PULL_SOURCE: Partial<Record<Provider, string>> = {
  ollama: "Ollama downloads it from its library at ollama.com and keeps it with its other models.",
  modelRunner: "Docker Model Runner downloads it from Docker Hub, or Hugging Face for an hf.co name, and keeps it with its other models.",
};

/** Small models worth starting with, by server: names only, since sizes change with each release. */
export const SUGGESTED: Partial<Record<Provider, string[]>> = {
  ollama: ["qwen3:0.6b", "llama3.2:1b", "gemma3:1b", "smollm2:360m"],
  modelRunner: ["ai/qwen3:0.6B-Q4_K_M", "ai/llama3.2:1B-Q4_K_M", "ai/gemma3:1B-Q4_K_M", "ai/smollm2:360M-Q4_K_M"],
};

/** What's wrong with a name before it's sent, in the backend's words (src-tauri/src/models/mod.rs `model_name`). */
export function nameProblem(raw: string): string | null {
  const name = raw.trim();
  if (!name) return "Type the model's name.";
  const ok =
    name.length <= 256 && !/^[-/.]/.test(name) && !name.includes("..") && !name.includes("//") && /^[A-Za-z0-9._\-:/@+]+$/.test(name);
  return ok ? null : `${name.slice(0, 80)} isn't a model name Quayside can use.`;
}

/** The AI settings preset for a server: Ollama and Foundry Local have their own, the rest are OpenAI-style. */
export function presetFor(provider: Provider): LocalPreset {
  return provider === "ollama" ? "ollama" : provider === "foundryLocal" ? "foundryLocal" : "other";
}

/** The change Use for Quayside AI saves through the AI settings: the server's API and the model. */
export function aiPatch(server: Pick<Server, "provider" | "api">, model: string): Pick<AiSettings, "provider" | "localPreset" | "localEndpoint" | "localModel"> {
  return { provider: "local", localPreset: presetFor(server.provider), localEndpoint: server.api, localModel: model };
}

/** Whether Quayside's AI already uses this model on this server. */
export function usedForAi(view: AiView | undefined, server: Pick<Server, "provider" | "api">, model: string): boolean {
  const s = view?.settings;
  if (!s || s.provider !== "local" || s.localModel !== model) return false;
  return s.localEndpoint.replace(/\/$/, "") === server.api.replace(/\/$/, "") && s.localPreset === presetFor(server.provider);
}

/** Why Use for Quayside AI can't be chosen for a model, or null when it can. */
export function aiBlock(view: AiView | undefined, model: Model): string | null {
  if (model.kind === "embedding") return `${model.id} is an embedding model: it turns text into vectors and doesn't answer prompts.`;
  if (view?.managed && !view.managed.allowed.includes("local")) return "Your organization's settings don't allow local models for Quayside's AI.";
  return null;
}

/** A model node's lamp in an app's graph: provided once the app starts with Local models on. */
export function appModelLamp(m: AppModelInfo): LampSpec {
  return m.servedBy ? { tone: "ok", label: "Provided", icon: CircleCheck } : { tone: "idle", label: "Not provided", icon: CircleDashed };
}

/** Who serves an app's model, in a few words. */
export function servedByText(m: AppModelInfo, on: boolean): string {
  if (!m.servedBy) return on ? "Provided when the app starts" : "Local models is off";
  if (m.servedBy.kind === "modelRunner") return "Docker Model Runner";
  return m.servedBy.name && m.servedBy.name !== m.model ? `Ollama, as ${m.servedBy.name}` : "Ollama";
}

/** Test's numbers, in a line: "64 tokens at 91 tokens a second, the first after 0.96 s". */
const SECONDS = new Intl.NumberFormat(undefined, { style: "unit", unit: "second", unitDisplay: "narrow", maximumFractionDigits: 2 });
export const seconds = (ms: number) => SECONDS.format(ms / 1000);
