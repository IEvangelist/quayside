/**
 * Resource saver (docs/specs/w2-resource-saver.md, src-tauri/src/saver): the engine in use rests
 * after it sits idle and wakes when something needs it. The view is read once and then arrives
 * with every change on `resource-saver://changed`; nothing polls.
 *
 * While the engine rests, `gate` (set into `call` in api.ts) holds the window's reads of it until
 * it wakes, so a page refreshing never wakes it, and wakes it before an action, which then runs.
 * While it's awake, an action counts as use, so it doesn't rest under someone working in Quayside.
 */
import { listen } from "@tauri-apps/api/event";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { CircleExclamationPoint, LoaderCircle, Moon, Sun } from "lucide-react";
import { useEffect, useRef } from "react";
import type { LampSpec } from "../components/status";
import { useActivity } from "./activity";
import { call, engineNames, setCallGate, type EngineKind } from "./api";
import { formatBytes } from "./format";
import { t } from "./i18n";
import { bindListener } from "./listen";
import { formatLocale } from "./locale";

export type SaverPhase = "awake" | "stopping" | "resting" | "waking";

export interface SaverSettings {
  /** Minutes idle before each engine rests, by engine; missing means 10. */
  minutes: Partial<Record<EngineKind, number>>;
  /** Stay awake while Quayside's Kubernetes cluster runs. */
  awakeForCluster: boolean;
  /** Stay awake while Watch follows an app. */
  awakeForWatch: boolean;
}

export interface SaverEngine {
  engine: EngineKind;
  rests: boolean;
  /** What resting does, or why it doesn't. */
  how: string;
  minutes: number;
  /** WSL Containers' own idle timeout, in seconds. */
  ownIdleSeconds: number | null;
  budgetMs: number | null;
}

export interface SaverActive {
  engine: EngineKind;
  generation: number;
  phase: SaverPhase;
  sinceMs: number;
  /** When it rests if nothing uses it first. */
  restsAtMs: number | null;
  /** What keeps it in use now: "1 container is running". */
  inUse: string | null;
  /** Who is waking it, or woke it last: "docker". Null for Quayside's window. */
  waker: string | null;
  /** Why it didn't rest last time it could have. */
  skipped: string | null;
  /** Why the last rest or wake failed. */
  error: string | null;
}

export interface RestNote {
  engine: EngineKind;
  atMs: number;
  freedBytes: number | null;
  /** Minutes it sat idle first; null when someone asked. */
  idleMinutes: number | null;
  by: string | null;
}

export interface WakeNote {
  engine: EngineKind;
  atMs: number;
  tookMs: number;
  by: string | null;
  budgetMs: number | null;
}

export interface SaverView {
  on: boolean;
  settings: SaverSettings;
  engines: SaverEngine[];
  active: SaverActive | null;
  lastRest: RestNote | null;
  lastWake: WakeNote | null;
  wakes: WakeNote[];
}

export const SAVER_EVENT = "resource-saver://changed";
export const SAVER_KEY = ["resource-saver"];
export const MINUTE_CHOICES = [5, 10, 15, 30, 60] as const;

export const saverApi = {
  status: () => call<SaverView>("resource_saver_status"),
  set: (settings: SaverSettings) => call<SaverView>("resource_saver_set", { settings }),
  rest: (engine: EngineKind) => call<SaverView>("engine_rest", { engine }),
  wake: (engine: EngineKind) => call<SaverView>("engine_wake", { engine }),
  touch: () => call<void>("resource_saver_touch"),
};

// ───────────── The gate ─────────────

/** Commands that take an engine but read only Quayside's own records, or never wake it: never held. */
const OWN = new Set([
  "engine_rest",
  "engine_wake",
  "resource_saver_status",
  "resource_saver_set",
  "resource_saver_touch",
  "diagnostics_health",
  "diagnostics_export",
  "engine_resources",
  "builds_list",
  "builds_clear",
  "security_reports",
  "security_report",
  "watch_list",
  "app_notes",
  "app_note_add",
  "app_note_delete",
  "registries_list",
  "insights_detect",
  "endpoints_list",
  "templates_catalog",
  "templates_launches",
  "timeline_list",
  "timeline_clear",
  "image_updates",
  // Looks for the Dev Container CLI, Node.js and VS Code, and how Rebuild would reach the engine.
  "devcontainer_tools",
]);

/** Commands that only read the engine. While it rests they wait for it to wake rather than wake it. */
export const READS = new Set([
  "containers_list",
  "containers_stats",
  "containers_gpus",
  "images_list",
  "volumes_list",
  "volumes_used_by",
  "networks_list",
  "object_inspect",
  "apps_list",
  "devcontainers_list",
  "app_preflight",
  "logs_follow",
  "timeline_logs",
  "image_history",
  "image_packages",
  "image_packages_compare",
  "layers_local",
  "craft_image_readiness",
  "container_files",
  "container_debug_options",
  "file_read",
  "volume_files",
  "volume_size",
  "volume_users",
  "mounts_view",
  "network_members",
  "network_space",
  "network_suggest_subnet",
  "network_engine_status",
  "netdiag_overview",
  "netdiag_doctor_context",
  "registry_mirrors_engine_status",
  "disk_usage",
  "buildx_builders",
  "explorers_list",
  "gpu_engine",
  "cloudnet_list",
  "sandboxes_list",
  "sandbox_isolation",
  "savepoints_list",
  "savepoint_restore_plan",
  "backups_list",
  "otel_dashboard_status",
  "engine_reset_preview",
  "move_plan",
  // A container's Portability tab reads its inspect; a move across SSH counts its volumes first.
  "container_portability",
  "move_volume_sizes",
  "templates_plan",
  "container_duplicate_plan",
  "image_update_preview",
  // Also run by the daily or weekly schedule, which waits for a resting engine rather than waking it.
  "images_check_updates",
  "bake_read",
  "builder_plan",
  "buildkit_history",
  "buildkit_history_inspect",
  "endpoints_inside",
  "podman_pods",
  "podman_pod",
  "podman_pod_plan",
  "podman_kube_plan",
  "podman_kube_generate",
  "podman_secrets",
  "podman_quadlet_status",
  "podman_quadlet_units",
  "podman_quadlet_preview",
  // Which test sessions' containers are still there, as the Tests page opens.
  "tests_check",
  // USB devices where the engine's containers run, and which containers have them.
  "usb_engine",
  "containers_devices",
  // The Engines page's glance at each engine, and its images for a search.
  "overview_glance",
  "overview_images",
]);

/** Commands that name the engine as `kind`. */
const BY_KIND = new Set(["engine_select", "engine_prepare", "engine_install"]);
/** An action counts as use once in this long, which is plenty against a rest of minutes. */
const TOUCH_EVERY = 30_000;

let view: SaverView | null = null;
const held = new Set<() => void>();
let waking: Promise<void> | null = null;
let touchedAt = 0;
/** The command that woke the engine last, for tests that hold a page to waking nothing. */
export let lastWakeCause: string | null = null;

/** Whether the engine of this kind rests, or is on its way to or from resting. */
export function restingIn(v: SaverView | null | undefined, engine: EngineKind | undefined): boolean {
  return !!v?.on && !!engine && v.active?.engine === engine && v.active.phase !== "awake";
}

/** Takes a fresh view: reads held while the engine rested go once it's awake. */
export function applyView(next: SaverView) {
  view = next;
  if (!restingIn(next, next.active?.engine)) {
    for (const release of held) release();
    held.clear();
  }
}

function hold(): Promise<void> {
  return new Promise((resolve) => held.add(resolve));
}

function wakeFirst(engine: EngineKind, command: string): Promise<void> {
  lastWakeCause = command;
  waking ??= saverApi
    .wake(engine)
    .then(applyView)
    .finally(() => {
      waking = null;
    });
  return waking;
}

/** What `call` does with a command before it goes: held, preceded by a wake, or let through. */
export function gate(command: string, args?: Record<string, unknown>): Promise<void> | undefined {
  if (!view?.on || OWN.has(command) || command.startsWith("kube_")) return undefined;
  const engine = (args?.engine ?? (BY_KIND.has(command) ? args?.kind : undefined)) as EngineKind | undefined;
  if (typeof engine !== "string") return undefined;
  if (!restingIn(view, engine)) {
    if (!READS.has(command) && view.active?.engine === engine && Date.now() - touchedAt > TOUCH_EVERY) {
      touchedAt = Date.now();
      void saverApi.touch().catch(() => undefined);
    }
    return undefined;
  }
  return READS.has(command) ? hold() : wakeFirst(engine, command);
}

setCallGate(gate);

// ───────────── Reading it ─────────────

/** The view, read once and kept fresh by the backend's event. */
export function useResourceSaver() {
  return useQuery({ queryKey: SAVER_KEY, queryFn: saverApi.status, staleTime: Infinity, refetchOnWindowFocus: false });
}

/** The active engine's state, while Resource saver is on and follows it. */
export function useSaverActive(engine: EngineKind | undefined): SaverActive | null {
  const data = useResourceSaver().data;
  return data?.on && data.active && data.active.engine === engine ? data.active : null;
}

let clock: { locale: string | undefined; format: Intl.DateTimeFormat } | null = null;

/** A time of day in the window's language, as the rest and wake lines say it. */
export function timeText(ms: number): string {
  const locale = formatLocale();
  if (!clock || clock.locale !== locale) clock = { locale, format: new Intl.DateTimeFormat(locale, { timeStyle: "short" }) };
  return clock.format.format(new Date(ms));
}

export function minutesText(minutes: number): string {
  if (minutes >= 60 && minutes % 60 === 0) return t("resourceSaver.hours", { one: "{{count}} hour", other: "{{count}} hours" }, { count: minutes / 60 });
  return t("resourceSaver.minutes", { one: "{{count}} minute", other: "{{count}} minutes" }, { count: minutes });
}

/** The status bar's lamp while the engine isn't simply awake. */
export function saverLamp(active: SaverActive | null): LampSpec | null {
  if (!active) return null;
  switch (active.phase) {
    case "awake":
      return null;
    case "stopping":
      return { tone: "info", label: t("resourceSaver.lamp.stopping", "Going to rest"), icon: LoaderCircle, spin: true };
    case "waking":
      return { tone: "info", label: t("resourceSaver.lamp.waking", "Waking"), icon: LoaderCircle, spin: true };
    case "resting":
      return active.error ? { tone: "warn", label: t("resourceSaver.lamp.didntWake", "Didn't wake"), icon: CircleExclamationPoint } : { tone: "info", label: t("resourceSaver.lamp.resting", "Resting"), icon: Moon };
  }
}

/** Settings' lamp for the engine in use. */
export function phaseLamp(active: SaverActive): LampSpec {
  return saverLamp(active) ?? { tone: "ok", label: t("resourceSaver.lamp.awake", "Awake"), icon: Sun };
}

/** "Waking Docker Engine for docker". */
export function wakingTitle(engine: EngineKind, waker: string | null): string {
  return waker
    ? t("resourceSaver.waking.for", "Waking {{engine}} for {{waker}}", { engine: engineNames[engine], waker })
    : t("resourceSaver.waking.title", "Waking {{engine}}", { engine: engineNames[engine] });
}

/** One line on a rest: "Quayside stopped it at 10:42 after 10 minutes idle and freed 1.2 GB." */
export function restText(note: RestNote | null): string {
  if (!note) return t("resourceSaver.rest.whileIdle", "Quayside stopped it while it was idle.");
  const values = {
    select: note.idleMinutes != null ? "idle" : note.by === "you" ? "you" : note.by ? "asked" : "other",
    time: timeText(note.atMs),
    idle: note.idleMinutes != null ? minutesText(note.idleMinutes) : "",
    by: note.by ?? "",
  };
  if (!note.freedBytes) {
    return t(
      "resourceSaver.rest.stopped",
      {
        idle: "Quayside stopped it at {{time}} after {{idle}} idle.",
        you: "Quayside stopped it at {{time}} when you asked.",
        asked: "Quayside stopped it at {{time}} when {{by}} asked.",
        other: "Quayside stopped it at {{time}}.",
      },
      values,
    );
  }
  return t(
    "resourceSaver.rest.freed",
    {
      idle: "Quayside stopped it at {{time}} after {{idle}} idle and freed {{size}}.",
      you: "Quayside stopped it at {{time}} when you asked and freed {{size}}.",
      asked: "Quayside stopped it at {{time}} when {{by}} asked and freed {{size}}.",
      other: "Quayside stopped it at {{time}} and freed {{size}}.",
    },
    { ...values, size: formatBytes(note.freedBytes) },
  );
}

/** One line on a wake: "It woke in 3.8 s for docker." */
export function wakeText(note: WakeNote): string {
  // A string, so it keeps its one decimal: "4.0 s".
  const seconds = (note.tookMs / 1000).toFixed(1);
  return note.by ? t("resourceSaver.wake.for", "It woke in {{seconds}} s for {{by}}.", { seconds, by: note.by }) : t("resourceSaver.wake.text", "It woke in {{seconds}} s.", { seconds });
}

/**
 * Keeps the gate's view fresh and notes each rest and wake in Activity: a toast while it wakes,
 * and the memory it freed and how long waking took once it's done.
 */
export function useResourceSaverBridge() {
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const saver = useResourceSaver();
  const last = useRef<SaverActive | null>(null);
  const said = useRef<string | null>(null);

  useEffect(() => {
    if (!saver.data) return;
    applyView(saver.data);
    last.current ??= saver.data.on ? saver.data.active : null;
  }, [saver.data]);

  useEffect(
    () =>
      bindListener(
        listen<SaverView>(SAVER_EVENT, ({ payload }) => {
          applyView(payload);
          queryClient.setQueryData(SAVER_KEY, payload);
          const before = last.current;
          const now = payload.on ? payload.active : null;
          last.current = now;
          if (!now || !before || before.engine !== now.engine) return;
          const name = engineNames[now.engine];
          if (now.phase === "waking" && before.phase !== "waking") {
            // Quayside's own window shows waking in its banner; a toast names anything else that woke it.
            if (now.waker) notify({ tone: "info", title: wakingTitle(now.engine, now.waker) }, "info");
          } else if (now.phase === "resting" && before.phase === "stopping") {
            notify({ tone: "info", title: t("resourceSaver.notify.resting", "{{engine}} is resting", { engine: name }), description: restText(payload.lastRest) }, "info");
          } else if (now.phase === "awake" && before.phase === "waking") {
            void queryClient.invalidateQueries({ queryKey: [now.engine] });
            notify({ tone: "ok", title: t("resourceSaver.notify.awake", "{{engine}} is awake", { engine: name }), description: payload.lastWake ? wakeText(payload.lastWake) : undefined }, "info");
          } else if (now.phase === "resting" && before.phase === "waking" && now.error) {
            notify({ tone: "danger", title: t("resourceSaver.notify.didntWake", "{{engine}} didn't wake", { engine: name }), description: now.error }, "failure");
          } else if (now.phase === "awake" && before.phase === "stopping" && now.skipped && said.current !== now.skipped) {
            said.current = now.skipped;
            notify({ tone: "info", title: t("resourceSaver.notify.staysAwake", "{{engine}} stays awake", { engine: name }), description: now.skipped }, "info");
          }
        }),
        SAVER_EVENT,
      ),
    [queryClient, notify],
  );
}

/** Wakes the engine from the window, as Wake Now does. */
export async function wakeNow(engine: EngineKind): Promise<SaverView> {
  const next = await saverApi.wake(engine);
  applyView(next);
  return next;
}
