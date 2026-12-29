import { Channel } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Circle, CircleDashed, CircleX, TriangleExclamationPoint } from "lucide-react";
import { useEffect } from "react";
import type { LampSpec } from "../components/status";
import { call } from "./api";
import { t } from "./i18n";
import { bindListener } from "./listen";

/** Docker inside WSL distros (`src-tauri/src/distros`, docs/specs/w1-wsl-integration.md). */

export interface WslOptions {
  /** Make `quayside` the Docker context `docker` uses. */
  currentContext: boolean;
  /** Set DOCKER_HOST in new shells, for tools that don't read contexts. */
  dockerHost: boolean;
  /** Link /var/run/docker.sock to the relay's socket, as root. */
  rootSocket: boolean;
}

export const DEFAULT_OPTIONS: WslOptions = { currentContext: true, dockerHost: false, rootSocket: false };

export type WslStart = "systemd" | "profile";

/** What the relay in a distro says about itself. */
export interface RelayStatus {
  version: string;
  running: boolean;
  answers: boolean;
  startedMs: number | null;
  lastConnectionMs: number | null;
  fastPath: boolean;
  interop: boolean;
  bridgeFound: boolean;
  lastLog: string | null;
}

export interface WslDistro {
  name: string;
  default: boolean;
  version: number;
  running: boolean;
  enabled: boolean;
  enabledAtMs: number | null;
  start: WslStart | null;
  options: WslOptions | null;
  relay: RelayStatus | null;
  /** Quayside ships a different relay, or moved, since the distro was turned on. */
  outdated: boolean;
  /** Why the relay's status couldn't be read. */
  problem: string | null;
  /** What turning it off undoes, in sentences. */
  changes: string[];
}

export interface WslOverview {
  /** Why distros can't be turned on here (another OS, no WSL, no relay in this build). */
  unavailable: string | null;
  engine: string | null;
  /** The distro whose Docker Engine every distro reaches directly while it's the engine. */
  fastPath: string | null;
  distros: WslDistro[];
  /** Turned on in Quayside's record, but WSL no longer has them. */
  missing: string[];
}

export interface PlanStep {
  id: string;
  title: string;
  detail: string;
  root: boolean;
}

export interface WslPlan {
  distro: string;
  user: string;
  home: string;
  start: WslStart;
  options: WslOptions;
  rootSocket: { available: boolean; reason: string | null };
  /** The Docker context in use now, which quayside would replace. */
  replacesContext: string | null;
  steps: PlanStep[];
  blocked: string | null;
  notes: string[];
}

export type WslStepStatus = "pending" | "running" | "pass" | "warn" | "fail" | "skip";

export interface WslStep {
  id: string;
  title: string;
  detail: string | null;
  root: boolean;
  status: WslStepStatus;
  summary: string;
  elapsedMs: number | null;
}

export type WslAction = "turnOn" | "turnOff" | "test";

export interface WslReport {
  action: WslAction;
  distro: string;
  startedMs: number;
  steps: WslStep[];
  verdict: { status: WslStepStatus; summary: string; fix: string | null; action: "update" | "dockerApi" | null } | null;
}

function streamed(command: string, args: Record<string, unknown>, onReport: (report: WslReport) => void) {
  const channel = new Channel<WslReport>();
  channel.onmessage = onReport;
  return call<WslReport>(command, { ...args, onReport: channel });
}

export const wslApi = {
  overview: () => call<WslOverview>("wsl_distros"),
  plan: (name: string, options: WslOptions) => call<WslPlan>("wsl_distro_plan", { name, options }),
  enable: (name: string, options: WslOptions, jobId: string, onReport: (report: WslReport) => void) => streamed("wsl_distro_enable", { name, options, jobId }, onReport),
  disable: (name: string, jobId: string, onReport: (report: WslReport) => void) => streamed("wsl_distro_disable", { name, jobId }, onReport),
  test: (name: string, jobId: string, onReport: (report: WslReport) => void) => streamed("wsl_distro_test", { name, jobId }, onReport),
  forget: (name: string) => call<WslOverview>("wsl_distro_forget", { name }),
};

export const WSL_KEY = ["wsl-distros"];
export const WSL_EVENT = "wsl-distros://changed";

/**
 * The distros and what Quayside knows about each. Read when Settings opens and after a change; no
 * polling, since asking means running wsl.exe. The fast path follows the engine, so a switch reads
 * it again.
 */
export function useWslDistros() {
  const client = useQueryClient();
  useEffect(() => {
    const refresh = () => void client.invalidateQueries({ queryKey: WSL_KEY });
    const unlisten = [bindListener(listen(WSL_EVENT, refresh), WSL_EVENT), bindListener(listen("engine://active", refresh), "engine://active")];
    return () => unlisten.forEach((u) => u());
  }, [client]);
  return useQuery({ queryKey: WSL_KEY, queryFn: wslApi.overview, staleTime: 60_000, refetchOnWindowFocus: false });
}

const MINUTE = 60_000;

/** "just now", "5 minutes ago", "3 hours ago", "2 days ago". */
export function ago(ms: number, now = Date.now()): string {
  const minutes = Math.max(0, Math.floor((now - ms) / MINUTE));
  if (minutes < 1) return t("wslIntegration.ago.justNow", "just now");
  if (minutes < 60) return t("wslIntegration.ago.minutes", { one: "{{count}} minute ago", other: "{{count}} minutes ago" }, { count: minutes });
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return t("wslIntegration.ago.hours", { one: "{{count}} hour ago", other: "{{count}} hours ago" }, { count: hours });
  const days = Math.floor(hours / 24);
  return t("wslIntegration.ago.days", { one: "{{count}} day ago", other: "{{count}} days ago" }, { count: days });
}

/** The distro's state as a lamp: shape plus a word, per the Lamp Rule. */
export function distroLamp(d: WslDistro): LampSpec {
  if (!d.enabled) return { tone: "idle", label: t("wslIntegration.distroLamp.off", "Off"), icon: Circle };
  if (d.problem) return { tone: "danger", label: t("wslIntegration.distroLamp.problem", "Problem"), icon: CircleX };
  if (d.outdated) return { tone: "warn", label: t("wslIntegration.distroLamp.updateNeeded", "Update needed"), icon: TriangleExclamationPoint };
  if (!d.running) return { tone: "idle", label: t("wslIntegration.distroLamp.distroStopped", "On, distro stopped"), icon: CircleDashed };
  if (d.relay?.running && d.relay.answers) return { tone: "ok", label: t("wslIntegration.distroLamp.on", "On"), icon: Circle, filled: true };
  if (d.start === "profile") return { tone: "idle", label: t("wslIntegration.distroLamp.waitingForShell", "On, waiting for a shell"), icon: CircleDashed };
  return { tone: "warn", label: t("wslIntegration.distroLamp.relayStopped", "Relay stopped"), icon: TriangleExclamationPoint };
}

/** The row's one-line hint: WSL version, then where Docker in it goes, then when it was last used. */
export function distroHint(d: WslDistro, overview: Pick<WslOverview, "engine" | "fastPath">, now = Date.now()): string {
  const version = t("wslIntegration.distroHint.version", "WSL {{version}}.", { version: String(d.version) });
  if (!d.enabled) return `${version} ${t("wslIntegration.distroHint.off", "Docker here doesn't reach Quayside.")}`;
  if (d.problem) return `${version} ${d.problem}`;
  // The relay knows whether it can open the shared socket; without its word, WSL 2 distros can.
  const direct = !!overview.fastPath && (d.relay ? d.relay.fastPath : d.version === 2);
  const parts = [
    version,
    direct
      ? t("wslIntegration.distroHint.direct", "Docker here reaches {{distro}}'s Docker Engine directly.", { distro: overview.fastPath ?? "" })
      : overview.engine != null
        ? t("wslIntegration.distroHint.throughQuayside", "Docker here reaches {{engine}} through Quayside.", { engine: overview.engine })
        : t("wslIntegration.distroHint.selectedThroughQuayside", "Docker here reaches the engine selected in Quayside through Quayside."),
  ];
  if (d.outdated) parts.push(t("wslIntegration.distroHint.newerRelay", "Quayside has a newer relay for it."));
  else if (!d.running) parts.push(d.start === "systemd" ? t("wslIntegration.distroHint.startsWithDistro", "The relay starts with the distro.") : t("wslIntegration.distroHint.startsWithShell", "The relay starts when a shell opens."));
  else if (!d.relay?.running && d.start === "profile") parts.push(t("wslIntegration.distroHint.startsWithShell", "The relay starts when a shell opens."));
  const last = d.relay?.lastConnectionMs;
  if (last) parts.push(t("wslIntegration.distroHint.lastUsed", "Last used {{when}}.", { when: ago(last, now) }));
  return parts.join(" ");
}

/** What a verdict's tone and word are. */
export const verdictWord: Record<WslAction, Partial<Record<WslStepStatus, string>>> = {
  turnOn: {
    get pass() { return t("wslIntegration.verdictWord.turnedOn", "Turned on"); },
    get warn() { return t("wslIntegration.verdictWord.turnedOnWithWarning", "Turned on, with a warning"); },
    get fail() { return t("wslIntegration.verdictWord.turnOnFailed", "Couldn't turn it on"); },
  },
  turnOff: {
    get pass() { return t("wslIntegration.verdictWord.turnedOff", "Turned off"); },
    get warn() { return t("wslIntegration.verdictWord.turnedOffWithNote", "Turned off, with a note"); },
    get fail() { return t("wslIntegration.verdictWord.turnOffFailed", "Couldn't turn it all off"); },
  },
  test: {
    get pass() { return t("wslIntegration.verdictWord.works", "Works"); },
    get warn() { return t("wslIntegration.verdictWord.worksWithWarning", "Works, with a warning"); },
    get fail() { return t("wslIntegration.verdictWord.doesNotWork", "Doesn't work"); },
  },
};
