import { Channel } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { call, type EngineKind } from "./api";
import type { ApplyRow, EngineTopic } from "./engineNetwork";
import { t } from "./i18n";
import { bindListener } from "./listen";
import { formatLocale } from "./locale";
import type { CertificateInfo, TestStep, TestStepStatus } from "./network";
import { POLICY_EVENT } from "./policy";

/**
 * Registry mirrors (`src-tauri/src/engine/mirrors`): for a registry such as Docker Hub, other
 * registries that serve its images, tried in order before it. Quayside's own reads use them at once;
 * engines get them from Apply on each engine's row, as the proxy does in Settings > Network.
 */

/** What Quayside's reads found at a mirror since it started. */
export interface MirrorUsage {
  served: number;
  passed: number;
  lastServedMs: number | null;
  problem: string | null;
  problemMs: number | null;
  skippedUntilMs: number | null;
}

export interface Mirror {
  /** `https://mirror.gcr.io`, `https://harbor.contoso.com/dockerhub-proxy`. */
  url: string;
  scheme: "https" | "http";
  host: string;
  /** The path that holds the registry's repositories inside the mirror. */
  namespace: string | null;
  usage: MirrorUsage;
}

export interface MirrorRegistry {
  /** `docker.io`, `ghcr.io`. */
  upstream: string;
  /** "Docker Hub", or the host. */
  label: string;
  mirrors: Mirror[];
  /** The organization's policy sets these mirrors, so they can't change here. */
  locked: boolean;
  source: string | null;
}

export interface MirrorsView {
  registries: MirrorRegistry[];
  /** The organization's policy sets mirrors: locked ones can't change; unlocked ones are where Quayside starts. */
  policy: { locked: boolean; source: string } | null;
}

export type MirrorHealthState = "ok" | "warn" | "down";

export interface MirrorHealth {
  url: string;
  upstream: string;
  health: MirrorHealthState;
  summary: string;
  latencyMs: number | null;
  /** The connection used TLS; null when there was no connection. */
  tls: boolean | null;
  checkedMs: number;
}

export type MirrorAction = "signIn" | "trustCertificate";

export interface MirrorVerdict {
  status: TestStepStatus;
  summary: string;
  fix: string | null;
  action: MirrorAction | null;
  certificate: CertificateInfo | null;
}

export interface MirrorReport {
  url: string;
  upstream: string;
  steps: TestStep[];
  verdict: MirrorVerdict | null;
}

/** An engine's mirrors, as Settings > Registries shows them. */
export interface EngineMirrors extends ApplyRow {
  /** What the engine uses for Docker Hub now, when Quayside can tell. */
  mirrors: string[] | null;
}

/** One registry's list as `registry_mirrors_save` takes it. */
export interface SavedRegistry {
  upstream: string;
  mirrors: string[];
}

export const mirrorsApi = {
  get: () => call<MirrorsView>("registry_mirrors_get"),
  save: (registries: SavedRegistry[]) => call<MirrorsView>("registry_mirrors_save", { registries }),
  health: (refresh: boolean) => call<MirrorHealth[]>("registry_mirrors_health", { refresh }),
  test: (upstream: string, url: string, jobId: string, onReport: (report: MirrorReport) => void) => {
    const channel = new Channel<MirrorReport>();
    channel.onmessage = onReport;
    return call<MirrorReport>("registry_mirror_test", { upstream, url, jobId, onReport: channel });
  },
  trust: (fingerprint: string) => call<MirrorsView>("registry_mirror_trust", { fingerprint }),
  engineStatus: (engine: EngineKind, refresh: boolean) => call<EngineMirrors>("registry_mirrors_engine_status", { engine, refresh }),
  engineApply: (engine: EngineKind, restart: boolean) => call<EngineMirrors>("registry_mirrors_engine_apply", { engine, restart }),
};

export const MIRRORS_KEY = ["mirrors"];
export const MIRRORS_HEALTH_KEY = ["mirrors", "health"];
export const MIRRORS_ENGINE_KEY = ["mirrors", "engine"];
export const mirrorsEngineKey = (engine: EngineKind) => [...MIRRORS_ENGINE_KEY, engine];

/** Settings > Registries' Engines rows: each engine's mirrors, applied the way the proxy is. */
export const mirrorsTopic: EngineTopic<EngineMirrors> = {
  get label() { return t("mirrors.topic.label", "Engine mirrors"); },
  key: mirrorsEngineKey,
  status: (engine, refresh) => mirrorsApi.engineStatus(engine, refresh),
  apply: (engine, restart) => mirrorsApi.engineApply(engine, restart),
  get reads() { return t("mirrors.topic.reads", "Quayside's mirrors"); },
  get empty() { return t("mirrors.topic.empty", "No engine is installed here yet. Once one is, its mirrors show here."); },
  reloadLabel: (row) => (row.engine === "podman" ? t("mirrors.topic.restartPodman", "Restart Podman's Service") : t("mirrors.topic.reloadDocker", "Reload Docker Engine")),
  checkLabel: (name) => t("mirrors.topic.check", "Check {{name}}'s mirrors again", { name }),
};

/** The list. Read when Settings shows it, and again when a policy read again changes it; nothing polls. */
export function useMirrors() {
  const client = useQueryClient();
  useEffect(() => bindListener(listen(POLICY_EVENT, () => void client.invalidateQueries({ queryKey: MIRRORS_KEY })), POLICY_EVENT), [client]);
  return useQuery({ queryKey: MIRRORS_KEY, queryFn: mirrorsApi.get, staleTime: 60_000, refetchOnWindowFocus: false });
}

/** Each mirror's health. The backend keeps an answer for ten minutes, and so does this. */
export function useMirrorHealth(enabled: boolean) {
  return useQuery({ queryKey: MIRRORS_HEALTH_KEY, queryFn: () => mirrorsApi.health(false), enabled, staleTime: 10 * 60_000, refetchOnWindowFocus: false });
}

/** After the list changes: the list everywhere, then each engine's row and the health, which depend on it. */
export function useMirrorsSaved() {
  const client = useQueryClient();
  return (view: MirrorsView) => {
    client.setQueryData(MIRRORS_KEY, view);
    void client.invalidateQueries({ queryKey: MIRRORS_ENGINE_KEY });
    void client.invalidateQueries({ queryKey: MIRRORS_HEALTH_KEY });
  };
}

// ───────────── Changing the list ─────────────

/** The list as `registry_mirrors_save` takes it. */
export function toSaved(view: MirrorsView): SavedRegistry[] {
  return view.registries.map((r) => ({ upstream: r.upstream, mirrors: r.mirrors.map((m) => m.url) }));
}

/** The list with `url` added at the end of `upstream`'s mirrors, adding the registry when it's new. */
export function withMirror(list: SavedRegistry[], upstream: string, url: string): SavedRegistry[] {
  const at = list.findIndex((r) => r.upstream === upstream);
  if (at < 0) return [...list, { upstream, mirrors: [url.trim()] }];
  return list.map((r, i) => (i === at ? { ...r, mirrors: [...r.mirrors, url.trim()] } : r));
}

/** The list without one mirror; a registry left with none goes too. */
export function withoutMirror(list: SavedRegistry[], upstream: string, url: string): SavedRegistry[] {
  return list.map((r) => (r.upstream === upstream ? { ...r, mirrors: r.mirrors.filter((m) => m !== url) } : r)).filter((r) => r.mirrors.length > 0);
}

/** The list with one of `upstream`'s mirrors moved up (-1) or down (+1); unchanged at the ends. */
export function withMirrorMoved(list: SavedRegistry[], upstream: string, url: string, by: -1 | 1): SavedRegistry[] {
  return list.map((r) => {
    if (r.upstream !== upstream) return r;
    const from = r.mirrors.indexOf(url);
    const to = from + by;
    if (from < 0 || to < 0 || to >= r.mirrors.length) return r;
    const mirrors = [...r.mirrors];
    [mirrors[from], mirrors[to]] = [mirrors[to], mirrors[from]];
    return { ...r, mirrors };
  });
}

/** What people call a registry, before the backend has named it. */
export function registryLabel(upstream: string): string {
  // i18n-ignore-start: product names
  const known: Record<string, string> = {
    "docker.io": "Docker Hub",
    "ghcr.io": "GitHub Container Registry",
    "quay.io": "Quay",
    "mcr.microsoft.com": "Microsoft Artifact Registry",
    "gcr.io": "Google Container Registry",
    "registry.k8s.io": t("mirrors.registry.kubernetes", "Kubernetes registry"),
    "public.ecr.aws": "Amazon ECR Public",
  };
  // i18n-ignore-end
  return known[upstream] ?? upstream;
}

/** The registry as people type it, tidied the way the backend reads it: `https://index.docker.io/v1/` is `docker.io`. */
export function tidyUpstream(text: string): string {
  const host = text.trim().replace(/^https?:\/\//i, "").split("/")[0].toLowerCase();
  return ["index.docker.io", "registry-1.docker.io", "registry.hub.docker.com", ""].includes(host) && text.trim() ? "docker.io" : host;
}

// ───────────── Words ─────────────

const timeOfDay = (ms: number) => new Intl.DateTimeFormat(formatLocale(), { timeStyle: "short" }).format(ms);

/** "Served 12 reads, the last 3 min. ago." or what went wrong, for a mirror's row; null when there's nothing to say. */
export function usageSentence(usage: MirrorUsage, now = Date.now(), ago: (at: number, now: number) => string = defaultAgo): string | null {
  if (usage.skippedUntilMs && usage.skippedUntilMs > now) {
    const time = timeOfDay(usage.skippedUntilMs);
    return usage.problem ? t("mirrors.usage.skippedFor", "Skipped until {{time}}: {{problem}}.", { time, problem: usage.problem.replace(/\.$/, "") }) : t("mirrors.usage.skipped", "Skipped until {{time}}.", { time });
  }
  if (usage.served > 0) {
    return usage.lastServedMs
      ? t("mirrors.usage.servedLast", { one: "Served {{count}} read for Quayside, the last {{ago}}.", other: "Served {{count}} reads for Quayside, the last {{ago}}." }, { count: usage.served, ago: ago(usage.lastServedMs, now) })
      : t("mirrors.usage.served", { one: "Served {{count}} read for Quayside.", other: "Served {{count}} reads for Quayside." }, { count: usage.served });
  }
  return null;
}

function defaultAgo(at: number, now: number): string {
  const relative = new Intl.RelativeTimeFormat(formatLocale(), { numeric: "auto", style: "short" });
  const s = Math.max(0, Math.round((now - at) / 1000));
  if (s < 60) return relative.format(-s, "second");
  if (s < 3600) return relative.format(-Math.floor(s / 60), "minute");
  if (s < 86400) return relative.format(-Math.floor(s / 3600), "hour");
  return relative.format(-Math.floor(s / 86400), "day");
}

/** The word a mirror's lamp shows. */
export function healthWord(health: MirrorHealth | undefined): string {
  if (!health) return t("mirrors.health.checking", "Checking");
  switch (health.health) {
    case "ok":
      return t("mirrors.health.reachable", "Reachable");
    case "warn":
      return health.tls === false ? t("mirrors.health.plainHttp", "Plain HTTP") : t("mirrors.health.warning", "Warning");
    case "down":
      return health.latencyMs == null ? t("mirrors.health.cantConnect", "Can't connect") : t("mirrors.health.notWorking", "Not working");
  }
}

/** How mirrors split between engines: what Docker Engine takes and what it leaves to Quayside and Podman. */
export function dockerTakes(registry: Pick<MirrorRegistry, "upstream">, mirror: Pick<Mirror, "namespace">): boolean {
  return registry.upstream === "docker.io" && !mirror.namespace;
}
