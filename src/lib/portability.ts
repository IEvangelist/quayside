import { useQuery, useQueryClient } from "@tanstack/react-query";
import { createElement, useCallback, useMemo } from "react";
import type { DiffLine } from "./ai";
import { call, engineNames, type AppModel, type EngineInfo, type EngineKind } from "./api";
import { useEngine } from "./engine";
import { useUi } from "./ui";

/** What an engine does with one setting (`src-tauri/src/portability/facts.rs`). */
export type Verdict = "blocker" | "issue" | "unchecked" | "note" | "works";
/** The worst an engine's report found, for its chip. */
export type PortabilityStatus = "ready" | "unchecked" | "issues" | "blockers";

export interface PortabilityFinding {
  /** The setting it's about, as the facts table names it, or `left-out` for what Move leaves behind. */
  key: string;
  verdict: Verdict;
  services: string[];
  title: string;
  detail: string;
  fix: string;
  snippet?: string;
  /** Changes Quayside can make to the compose file for it, by id. */
  fixes?: string[];
  fixTitle?: string;
}

export interface PortabilityCounts {
  blockers: number;
  issues: number;
  unchecked: number;
  notes: number;
}

export interface EnginePortability {
  engine: EngineKind;
  /** Whether this computer can run the engine. */
  here: boolean;
  status: PortabilityStatus;
  counts: PortabilityCounts;
  /** Most serious first. */
  findings: PortabilityFinding[];
  caveat?: string;
}

/** One setting the app uses, with each engine's verdict in `ENGINES` order (`portabilityView.ts`). */
export interface PortabilityRow {
  key: string;
  setting: string;
  services: string[];
  verdicts: Verdict[];
}

export interface PortabilityReport {
  kind: "app" | "container";
  name: string;
  file?: string;
  /** The engines this computer runs first. */
  engines: EnginePortability[];
  rows: PortabilityRow[];
  /** How many settings the check looks at. */
  checked: number;
  tookUs: number;
}

export interface PortabilityFixPreview {
  file: string;
  /** The file's fingerprint when the preview was made; applying refuses a file that changed since. */
  hash: string;
  fixes: { id: string; title: string; refused?: string }[];
  diff: DiffLine[];
  /** Why nothing can be written, when nothing can. */
  blocked?: string;
}

export interface PortabilityFixApplied {
  file: string;
  title: string;
  fixed: number;
  undo: string;
}

/** What detection found an engine can do, as the check reads it. */
export interface DetectedEngine {
  kind: EngineKind;
  capabilities: { feature: string; support: string; reason?: string }[];
}

/** Capabilities a fact follows; nothing else detection found changes a verdict. */
const FOLLOWED = new Set(["builds.secrets", "builds.platforms", "containers.limits"]);

export const portabilityApi = {
  /** Reads the compose file and checks it against every engine. No engine is asked anything. */
  app: (file: string, detected: DetectedEngine[]) => call<PortabilityReport>("app_portability", { file, detected }),
  fixPreview: (file: string, fixes: string[]) => call<PortabilityFixPreview>("portability_fix_preview", { file, fixes }),
  fixApply: (file: string, fixes: string[], hash: string) => call<PortabilityFixApplied>("portability_fix_apply", { file, fixes, hash }),
  fixUndo: (undo: string) => call<{ file: string; title: string }>("portability_fix_undo", { undo }),
};

/** The ready engines' capabilities that settle a fact, such as a rootless Podman's limits. */
export function detectedOf(engines: EngineInfo[]): DetectedEngine[] {
  return engines
    .filter((e) => e.state.kind === "ready")
    .map((e) => ({
      kind: e.kind,
      capabilities: e.capabilities.filter((c) => FOLLOWED.has(c.feature)).map((c) => (c.support === "unsupported" ? { feature: c.feature, support: c.support, reason: c.reason } : { feature: c.feature, support: c.support })),
    }))
    .sort((a, b) => a.kind.localeCompare(b.kind));
}

/** A short, stable key for what detection found, so a change to it checks again. */
export function detectedKey(detected: DetectedEngine[]): string {
  return detected.map((d) => `${d.kind}:${d.capabilities.map((c) => `${c.feature}=${c.support}`).join(",")}`).join(";");
}

export function useDetected(): DetectedEngine[] {
  const { engines } = useEngine();
  return useMemo(() => detectedOf(engines), [engines]);
}

/** Under the compose file's own key, so whatever refreshes the file refreshes this too. */
export const portabilityKey = (file: string | null | undefined, detected: DetectedEngine[]) => ["compose", file, "portability", detectedKey(detected)] as const;

export function appPortabilityQuery(file: string, detected: DetectedEngine[]) {
  return { queryKey: portabilityKey(file, detected), queryFn: () => portabilityApi.app(file, detected), staleTime: 30_000, retry: false } as const;
}

/** An app's report, read from its compose file. It reads the file only and makes no engine calls. */
export function useAppPortability(file: string | null | undefined) {
  const detected = useDetected();
  return useQuery({ ...appPortabilityQuery(file ?? "", detected), enabled: !!file });
}

/** What stops each app on an engine, for asking before switching or moving to it. */
export function blockersOn(reports: PortabilityReport[], engine: EngineKind): { name: string; findings: PortabilityFinding[] }[] {
  return reports.flatMap((r) => {
    const findings = r.engines.find((e) => e.engine === engine)?.findings.filter((f) => f.verdict === "blocker") ?? [];
    return findings.length ? [{ name: r.name, findings }] : [];
  });
}

/** "web", "web and api", "web, api and db". */
export function namesList(list: string[]): string {
  return list.length < 2 ? (list[0] ?? "") : `${list.slice(0, -1).join(", ")} and ${list.at(-1)}`;
}

/**
 * Before switching engines: when an app on the engine in use has something the new one refuses,
 * asks first, with what and how to fix it. It reads the apps the window already listed and their
 * compose files, so it asks no engine anything, and with nothing in the way it switches at once.
 * Resolves true to go ahead. The dialog's body loads only when it's needed.
 */
export function useAskBeforeSwitch() {
  const queryClient = useQueryClient();
  const { active } = useEngine();
  const { confirm } = useUi();
  const detected = useDetected();
  return useCallback(
    /** `beforeAsk` runs only when there's something to ask about, such as closing the popover the switch came from. */
    async (kind: EngineKind, beforeAsk?: () => void): Promise<boolean> => {
      if (!active || active.kind === kind) return true;
      const apps = queryClient.getQueryData<AppModel[]>([active.kind, "apps"]) ?? [];
      const files = [...new Set(apps.flatMap((a) => (a.file && !a.missing ? [a.file] : [])))];
      if (!files.length) return true;
      const reports = await Promise.all(files.map((f) => queryClient.fetchQuery(appPortabilityQuery(f, detected)).catch(() => null)));
      const blocked = blockersOn(
        reports.filter((r): r is PortabilityReport => !!r),
        kind,
      );
      if (!blocked.length) return true;
      const { PortabilityBlockers } = await import("../components/Portability");
      const one = blocked.length === 1;
      const lead = `${namesList(blocked.map((b) => b.name))} won't start on ${engineNames[kind]} as ${one ? "it's" : "they're"} written. Switching changes nothing in ${one ? "its" : "their"} files; each app's Portability tab shows what to change.`;
      beforeAsk?.();
      return confirm({ title: `Switch to ${engineNames[kind]}?`, body: createElement(PortabilityBlockers, { lead, apps: blocked }), confirmLabel: "Switch Anyway", tone: "primary" });
    },
    [active, queryClient, confirm, detected],
  );
}
