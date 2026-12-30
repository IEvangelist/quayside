/**
 * Windows containers (`src-tauri/src/engine/windows`): Docker's Windows engine as a service of
 * Quayside's own, its setup timeline, and whether a Windows image's build runs on this PC. The fit
 * rules themselves are in `windowsFit.ts`, which the demo's fixtures share.
 */
import { Channel } from "@tauri-apps/api/core";
import { useQuery } from "@tanstack/react-query";
import { Ban, Circle, CircleCheck, CircleDashed, CircleX, Layers, RotateCw, TriangleExclamationPoint } from "lucide-react";
import type { LampSpec } from "../components/status";
import { call, type EngineKind } from "./api";
import { isOn, useFeatures } from "./features";
import { t } from "./i18n";
import { platform } from "./platform";
import type { Fit } from "./windowsFit";

export const WINDOWS_ROUTE = "/windows-containers";
export const WINDOWS_DOCS = "engines#windows-containers";

export type StepId = "edition" | "containers" | "hyperv" | "engine" | "service";
export type StepLamp = "ok" | "todo" | "warn" | "fail" | "off";

export interface SetupFact {
  label: string;
  value: string;
}

export interface SetupStep {
  id: StepId;
  title: string;
  lamp: StepLamp;
  /** What's true now, in a sentence. */
  result: string;
  /** What Quayside read to say so. */
  evidence: SetupFact[];
}

export type SetupVerdict =
  | { kind: "blocked"; reason: string }
  | { kind: "setup" }
  | { kind: "restart" }
  | { kind: "stopped" }
  | { kind: "ready"; version: string }
  | { kind: "broken"; reason: string }
  /** Set up, but something other than the engine's service holds its pipe's name: setting up again doesn't help. */
  | { kind: "held"; reason: string };

/** One thing Set Up changes. */
export interface SetupChange {
  text: string;
  admin: boolean;
  restart: boolean;
}

export interface HostFacts {
  product: string;
  edition: string;
  release: string | null;
  build: number;
  revision: number;
  server: boolean;
  /** `x64` or `arm64`. */
  arch: string;
}

export interface EngineFacts {
  service: string;
  pipe: string;
  programDir: string;
  dataRoot: string;
  /** The version Set Up installs. */
  pinned: string;
  installed: string | null;
  download: string | null;
  sha256: string | null;
  account: string | null;
}

export interface WindowsStatus {
  host: HostFacts;
  steps: SetupStep[];
  verdict: SetupVerdict;
  changes: SetupChange[];
  /** Turning on Hyper-V, offered beside Set Up; null when it's on or can't be. */
  hypervChange: SetupChange | null;
  /** Which isolation containers can use here. */
  process: boolean;
  hyperv: boolean;
  engine: EngineFacts;
  /**
   * What the setup or removal that just ran did with folders it didn't trust: one it moved aside,
   * or a data root it left. Only on the status those return.
   */
  notes?: string[];
}

export interface SetupProgress {
  /** The step under way, as the timeline names it, or `files` and `data` while removing. */
  step: string | null;
  line: string;
}

/** An image's OS as Windows containers read it, and how it fits this PC. */
export interface ImageOs {
  os: string;
  osVersion: string | null;
  arch: string | null;
  build: number | null;
  release: string | null;
  fit: Fit;
  reason: string;
}

export interface HostFit {
  host: HostFacts;
  hyperv: boolean;
}

export const windowsApi = {
  status: (fresh: boolean) => call<WindowsStatus>("windows_engine_status", { fresh }),
  setup: (jobId: string, hyperv: boolean, onProgress: (p: SetupProgress) => void) => {
    const channel = new Channel<SetupProgress>();
    channel.onmessage = onProgress;
    return call<WindowsStatus>("windows_engine_setup", { jobId, hyperv, onProgress: channel });
  },
  remove: (jobId: string, data: boolean, onProgress: (p: SetupProgress) => void) => {
    const channel = new Channel<SetupProgress>();
    channel.onmessage = onProgress;
    return call<WindowsStatus>("windows_engine_remove", { jobId, data, onProgress: channel });
  },
  service: (run: boolean) => call<WindowsStatus>("windows_engine_service", { run }),
  imagesOs: (engine: EngineKind, ids: string[]) => call<Record<string, ImageOs>>("windows_images_os", { engine, ids }),
  host: () => call<HostFit>("windows_host"),
};

export const WINDOWS_STATUS_KEY = ["windows-containers", "status"];

/** Whether Windows containers show in Quayside: on Windows, with their Labs flag on. */
export function useWindowsOn(): boolean {
  const features = useFeatures();
  return platform === "windows" && isOn(features.data, "windows-containers");
}

/** The setup timeline. Read when the page opens and after each change; nothing polls it. */
export function useWindowsStatus(enabled: boolean) {
  return useQuery({ queryKey: WINDOWS_STATUS_KEY, queryFn: () => windowsApi.status(false), enabled, staleTime: 30_000, refetchOnWindowFocus: false });
}

/** This PC's Windows build and whether Hyper-V is on, for Explore and the Run dialog. */
export function useWindowsHost(enabled: boolean) {
  return useQuery({ queryKey: ["windows-containers", "host"], queryFn: windowsApi.host, enabled, staleTime: Infinity, refetchOnWindowFocus: false });
}

/** Each image's Windows build and fit, by ID. An image's OS never changes, so it's read once. */
export function useImagesOs(engine: EngineKind | undefined, ids: string[]) {
  const sorted = [...ids].sort();
  return useQuery({
    queryKey: ["windows", "images-os", sorted.join(",")],
    queryFn: () => windowsApi.imagesOs("windows", sorted),
    enabled: engine === "windows" && sorted.length > 0,
    staleTime: Infinity,
    refetchOnWindowFocus: false,
  });
}

// ───────────── Which images run here ─────────────

export { buildFromTag, buildOf, fit, releaseName, tagFit, type Fit } from "./windowsFit";

/** A fit's chip, in a word or two, as the Lamp Rule wants: what it means, not only a color. */
export function fitWord(f: Fit, hypervOn: boolean): string {
  if (f === "process") return t("windowsContainers.fitWord.runsHere", "Runs here");
  if (f === "hyperv") return hypervOn ? t("windowsContainers.fitWord.hypervOnly", "Hyper-V only") : t("windowsContainers.fitWord.needsHyperv", "Needs Hyper-V");
  return t("windowsContainers.fitWord.wontRun", "Won't run here");
}

export function fitLamp(f: Fit, hypervOn: boolean): LampSpec {
  const label = fitWord(f, hypervOn);
  if (f === "process") return { tone: "ok", label, icon: CircleCheck };
  if (f === "hyperv") return { tone: hypervOn ? "info" : "warn", label, icon: hypervOn ? Layers : TriangleExclamationPoint };
  return { tone: "idle", label, icon: Ban };
}

/** Setup's verdict as a lamp, for the page's banner and Settings. */
export function verdictLamp(v: SetupVerdict): LampSpec {
  switch (v.kind) {
    case "ready":
      return { tone: "ok", label: t("windowsContainers.verdictLamp.running", "Running"), icon: Circle, filled: true };
    case "stopped":
      return { tone: "idle", label: t("windowsContainers.verdictLamp.stopped", "Stopped"), icon: Circle };
    case "setup":
      return { tone: "warn", label: t("windowsContainers.verdictLamp.notSetUp", "Not set up"), icon: CircleDashed };
    case "restart":
      return { tone: "warn", label: t("windowsContainers.verdictLamp.restartNeeded", "Restart needed"), icon: RotateCw };
    case "broken":
    case "held":
      return { tone: "danger", label: t("windowsContainers.verdictLamp.broken", "Can't be used"), icon: CircleX };
    case "blocked":
      return { tone: "idle", label: t("windowsContainers.verdictLamp.notAvailable", "Not available"), icon: Ban };
  }
}

/** What the verdict means, in a sentence. */
export function verdictSentence(v: SetupVerdict): string {
  switch (v.kind) {
    case "ready":
      return t("windowsContainers.verdictSentence.ready", "Docker's Windows engine {{version}} is running. Windows containers run beside your Linux engine.", { version: v.version });
    case "stopped":
      return t("windowsContainers.verdictSentence.stopped", "Set up. Its service is stopped, and Quayside starts it when you use Windows containers.");
    case "setup":
      return t("windowsContainers.verdictSentence.setup", "Set Up makes the changes below, behind one administrator prompt from Windows.");
    case "restart":
      return t("windowsContainers.verdictSentence.restart", "Restart Windows to finish turning on its Containers feature. After that, using Windows containers starts the engine.");
    case "broken":
    case "held":
    case "blocked":
      return v.reason;
  }
}

/** A Windows path inside a container: `C:\data`, `c:/data`, or a named pipe. */
export function windowsContainerPath(path: string): boolean {
  const drive = /^[a-z]:[\\/]/i.test(path) && !path.slice(2).includes(":");
  const pipe = path.length > 9 && (path.startsWith("\\\\.\\pipe\\") || path.startsWith("//./pipe/")) && !path.includes(":");
  return (drive || pipe) && ![...path].some((c) => c.charCodeAt(0) < 32 || c === ",");
}
