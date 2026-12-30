import { useQuery, useQueryClient } from "@tanstack/react-query";
import { createElement, useCallback, useMemo } from "react";
import type { DiffLine } from "./ai";
import { call, engineNames, type AppModel, type EngineInfo, type EngineKind } from "./api";
import { useEngine } from "./engine";
import { t, useT } from "./i18n";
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
  /** For a container: what Duplicate changes in a copy of it for this finding (`loopback`, `drop:init`, `restart:always`). */
  duplicate?: string[];
  /** The images an image-platform finding is about, for Check Images. */
  images?: string[];
}

export interface PortabilityCounts {
  blockers: number;
  issues: number;
  unchecked: number;
  notes: number;
}

export interface EnginePortability {
  /** The column: the engine's kind, or `remote:<id>` for a remote engine. */
  id?: string;
  engine: EngineKind;
  /** Whether this computer can run the engine. A remote engine runs on another computer. */
  here: boolean;
  /** Which remote engine, for a remote engine's column; its summary is what its host's info said, once a test read it. */
  remote?: { id: string; name: string; label: string; summary?: string };
  status: PortabilityStatus;
  counts: PortabilityCounts;
  /** Most serious first. */
  findings: PortabilityFinding[];
  caveat?: string;
}

/** One setting the app uses, with each column's verdict in the report's `columns` order. */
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
  /** The engines this computer runs first, then each remote engine. */
  engines: EnginePortability[];
  /** The columns a row's verdicts are in: `wslc`, `docker`, `podman`, `apple`, then `remote:<id>` for each remote engine. */
  columns?: string[];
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

/** Under the compose file's own key, so whatever refreshes the file refreshes this too. `remotes` is the remote engines' stamp (`remoteStamp`), so a new host reading checks again. */
export const portabilityKey = (file: string | null | undefined, detected: DetectedEngine[], remotes = "") => ["compose", file, "portability", detectedKey(detected), remotes] as const;

export function appPortabilityQuery(file: string, detected: DetectedEngine[], remotes = "") {
  return { queryKey: portabilityKey(file, detected, remotes), queryFn: () => portabilityApi.app(file, detected), staleTime: 30_000, retry: false } as const;
}

/** The remote engines and what their last tests read, as `portabilityKey` follows them. */
export function useRemotesKey(): string {
  const { remotes } = useEngine();
  return useMemo(() => (remotes ?? []).map((r) => `${r.id}:${r.facts?.readMs ?? 0}`).join(","), [remotes]);
}

/** An app's report, read from its compose file. It reads the file only and makes no engine calls. */
export function useAppPortability(file: string | null | undefined) {
  const detected = useDetected();
  const remotes = useRemotesKey();
  return useQuery({ ...appPortabilityQuery(file ?? "", detected, remotes), enabled: !!file });
}

/** What stops each app on an engine (`docker`, or `remote:<id>`), for asking before switching or moving to it. */
export function blockersOn(reports: PortabilityReport[], column: string): { name: string; findings: PortabilityFinding[] }[] {
  return reports.flatMap((r) => {
    const findings = r.engines.find((e) => (e.id ?? e.engine) === column)?.findings.filter((f) => f.verdict === "blocker") ?? [];
    return findings.length ? [{ name: r.name, findings }] : [];
  });
}

/** "web", "web and api", "web, api and db". */
export function namesList(list: string[]): string {
  return list.length < 2 ? (list[0] ?? "") : t("portability.names.list", "{{names}} and {{last}}", { names: list.slice(0, -1).join(", "), last: list[list.length - 1] });
}

/** An engine to switch to: one of this computer's, by kind, or a remote engine. */
export type SwitchTarget = EngineKind | { remote: string; name: string };

/**
 * Before switching engines: when an app on the engine in use has something the new one refuses,
 * asks first, with what and how to fix it. It reads the apps the window already listed and their
 * compose files, so it asks no engine anything, and with nothing in the way it switches at once.
 * A remote engine's verdicts come from what its last connection test read of its host. Resolves
 * true to go ahead. The dialog's body loads only when it's needed.
 */
export function useAskBeforeSwitch() {
  const queryClient = useQueryClient();
  const { active } = useEngine();
  const { confirm } = useUi();
  const detected = useDetected();
  const remotes = useRemotesKey();
  const t = useT();
  return useCallback(
    /** `beforeAsk` runs only when there's something to ask about, such as closing the popover the switch came from. */
    async (target: SwitchTarget, beforeAsk?: () => void): Promise<boolean> => {
      const column = typeof target === "string" ? target : `remote:${target.remote}`;
      const name = typeof target === "string" ? engineNames[target] : target.name;
      const current = active?.remote ? `remote:${active.remote.id}` : active?.kind;
      if (!active || current === column) return true;
      const apps = queryClient.getQueryData<AppModel[]>([active.kind, "apps"]) ?? [];
      const files = [...new Set(apps.flatMap((a) => (a.file && !a.missing ? [a.file] : [])))];
      if (!files.length) return true;
      const reports = await Promise.all(files.map((f) => queryClient.fetchQuery(appPortabilityQuery(f, detected, remotes)).catch(() => null)));
      const blocked = blockersOn(
        reports.filter((r): r is PortabilityReport => !!r),
        column,
      );
      if (!blocked.length) return true;
      const { PortabilityBlockers } = await import("../components/Portability");
      const lead = t(
        "portability.switch.lead",
        {
          one: "{{names}} won't start on {{engine}} as it's written. Switching changes nothing in its files; each app's Portability tab shows what to change.",
          other: "{{names}} won't start on {{engine}} as they're written. Switching changes nothing in their files; each app's Portability tab shows what to change.",
        },
        { count: blocked.length, names: namesList(blocked.map((b) => b.name)), engine: name },
      );
      beforeAsk?.();
      return confirm({
        title: t("portability.switch.title", "Switch to {{name}}?", { name }),
        body: createElement(PortabilityBlockers, { lead, apps: blocked }),
        confirmLabel: t("portability.switch.confirm", "Switch Anyway"),
        tone: "primary",
      });
    },
    [active, queryClient, confirm, detected, remotes, t],
  );
}
