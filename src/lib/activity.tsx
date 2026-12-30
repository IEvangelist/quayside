import { isPermissionGranted, requestPermission, sendNotification } from "@tauri-apps/plugin-notification";
import { listen } from "@tauri-apps/api/event";
import { useQueryClient, type QueryClient } from "@tanstack/react-query";
import { createContext, useCallback, useContext, useEffect, useRef, useState, useSyncExternalStore, type ReactNode } from "react";
import { flushSync } from "react-dom";
import { UNSTABLE_ToastQueue as ToastQueue } from "react-aria-components";
import {
  api,
  type EngineErrorPayload,
  type BuildProgress,
  type BuildSpec,
  type EngineInfo,
  type EngineKind,
  type ImageFileOp,
  type InstallAction,
  type McpJobEvent,
  type PullProgress,
  type WatchBuildNotice,
  type WatchNotice,
} from "./api";
import { bindListener } from "./listen";
import type { TraceReport, TraceRequest } from "./netdiag";
import { doctorHref, imageTarget, isNetworkError } from "./doctorLinks";
import { t } from "./i18n";
import { usePreferences, type Preferences } from "./preferences";
import { isAuthError, registryOf, requestSignIn } from "./registry";
import { requestRun } from "./runRequest";

export type Tone = "ok" | "danger" | "info" | "warn";

/** A toast's button. Activity's Notifications tab keeps it while it still applies (WCAG 2.2.1). */
export type ToastAction = ({ label: string; href: string } | { label: string; run: () => void }) & {
  /** Whether the button still does what it says, for one that stops working, such as a page's dialog or an Undo. Without it, it always does. */
  applies?: () => boolean;
  /** What the Notifications tab says in place of the button once it doesn't apply. */
  gone?: string;
};

export interface ToastContent {
  tone: Tone;
  title: string;
  description?: string;
  action?: ToastAction;
}

export const toastQueue = new ToastQueue<ToastContent>({
  maxVisibleToasts: 3,
  wrapUpdate(fn) {
    const reduced =
      document.documentElement.dataset.motion === "reduced" || window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    if ("startViewTransition" in document && !reduced) {
      document.startViewTransition(() => flushSync(fn)).ready.catch(() => {});
    } else {
      fn();
    }
  },
});

export type JobStatus = "running" | "succeeded" | "failed" | "cancelled";

export interface Transfer {
  bytes: number;
  total: number | null;
}

/** A task's work: it reports output lines, bytes when it moves a file, and layers when it pulls one (a model). */
export type TaskStart = (jobId: string, onOutput: (line: string) => void, onTransfer: (transfer: Transfer) => void, onProgress: (progress: PullProgress) => void) => Promise<unknown>;

/** A request trace running as a job, so it keeps going when you leave the page that started it. */
export interface TraceJob {
  /** Which panel shows it: a container, an app, or the trace dialog. */
  key: string;
  report: TraceReport | null;
  /** Where its result shows. */
  href?: string;
}

export interface Job {
  id: string;
  kind: "pull" | "push" | "prepare" | "task" | "build" | "trace";
  title: string;
  engine: EngineKind;
  status: JobStatus;
  progress?: PullProgress;
  build?: BuildProgress;
  trace?: TraceJob;
  /** Bytes a task has written so far, and how many it expects when it knows. */
  transfer?: Transfer;
  output: string[];
  error?: EngineErrorPayload;
  startedAt: number;
  endedAt?: number;
  /** What a task works on and does there, for finding it: its title is in the language of the moment it started. */
  subject?: JobSubject;
}

/** What a task works on and does there, in words no language changes, so a page finds the jobs on what it shows, whichever screen started them. */
export interface JobSubject {
  /** What it works on, such as `app:shop`. */
  of: string;
  /** What it does there, such as `down` or `scale`. */
  action: string;
}

export interface Notice {
  id: string;
  tone: Tone;
  title: string;
  description?: string;
  time: number;
  /** The toast's button, while it applies. */
  action?: ToastAction;
}

type NotifyCategory = "success" | "failure" | "disconnect" | "info";

/** A scheduled backup's job, as `savepoint://job` reports it. */
type SavePointJobEvent =
  | { phase: "started"; jobId: string; engine: EngineKind; title: string }
  | { phase: "progress"; jobId: string; line: string }
  | { phase: "finished"; jobId: string; engine: EngineKind; title: string; status: "done" | "failed" | "skipped"; message: string; schedule: string; volume: string };

/** What starts and stops jobs and sends notifications. It never changes, so reading it re-renders nothing; jobs are read with `useJobs`. */
interface ActivityActions {
  /** Pulls an image as a job; resolves true once it's on the engine, false when the pull failed or was cancelled. */
  pull: (engine: EngineKind, reference: string) => Promise<boolean>;
  push: (engine: EngineKind, reference: string) => void;
  /** Starts a build and returns its id, which is also its id in the build history. */
  build: (engine: EngineKind, spec: BuildSpec) => string;
  runTask: (
    engine: EngineKind,
    title: string,
    start: ImageFileOp | TaskStart,
    done: { title: string; action?: ToastContent["action"]; invalidate?: string[]; quiet?: () => boolean; quietFailure?: () => boolean; after?: () => void },
    subject?: JobSubject,
  ) => void;
  prepare: (engine: EngineKind, title: string) => Promise<EngineInfo | null>;
  /**
   * A job with a result: an image update or roll back (`pull`, with per-layer progress and a line
   * for each step), or a check (`task`, lines only). Resolves to what `start` returned, or null when
   * it failed or was cancelled; `done` says what to tell the user, or null for nothing.
   */
  transferTask: <T>(
    engine: EngineKind,
    title: string,
    start: (jobId: string, onProgress: (p: PullProgress) => void, onOutput: (line: string) => void) => Promise<T>,
    done: (result: T) => ToastContent | null,
    kind?: "pull" | "task",
  ) => Promise<T | null>;
  /** Starts a request trace as a job and returns its id; it runs until it ends or is cancelled. */
  trace: (engine: EngineKind, request: TraceRequest, meta: { key: string; title: string; href?: string }) => string;
  /** Installs or updates an engine, as a job with its output in Activity. */
  installEngine: (engine: EngineKind, action: InstallAction, version: string | null, title: string) => Promise<EngineInfo | null>;
  cancel: (id: string) => void;
  clearFinished: () => void;
  clearNotices: () => void;
  notify: (content: ToastContent, category: NotifyCategory) => void;
}

interface ActivityState {
  /** Newest first. */
  jobs: Job[];
  notices: Notice[];
}

/**
 * Jobs and notices live outside React state: a job reports progress up to 10 times a second, and
 * each report should re-render what shows that job (`useJobs`), not everything that can start one.
 */
interface ActivityStore {
  get: () => ActivityState;
  subscribe: (listener: () => void) => () => void;
  set: (next: (state: ActivityState) => ActivityState) => void;
}

function createStore(): ActivityStore {
  let state: ActivityState = { jobs: [], notices: [] };
  const listeners = new Set<() => void>();
  let queued = false;
  const tell = () => {
    queued = false;
    listeners.forEach((listener) => listener());
  };
  return {
    get: () => state,
    subscribe(listener) {
      listeners.add(listener);
      return () => void listeners.delete(listener);
    },
    set(next) {
      const updated = next(state);
      if (updated === state) return;
      state = updated;
      // Readers hear once the code that changed it has run, so changes made together arrive
      // together, and a task's `start`, which keeps its job's id, has kept it before a page looks.
      if (!queued) {
        queued = true;
        queueMicrotask(tell);
      }
    },
  };
}

const ActivityContext = createContext<{ actions: ActivityActions; store: ActivityStore } | null>(null);

const MAX_OUTPUT_LINES = 200;
const MAX_NOTICES = 100;
const MAX_FINISHED_JOBS = 200;

/** Running jobs always stay; past the cap, the finished jobs that ended longest ago drop off. */
export function capJobs(list: Job[], max = MAX_FINISHED_JOBS): Job[] {
  const finished = list.filter((j) => j.status !== "running");
  if (finished.length <= max) return list;
  const keep = new Set(finished.sort((a, b) => (b.endedAt ?? b.startedAt) - (a.endedAt ?? a.startedAt)).slice(0, max));
  return list.filter((j) => j.status === "running" || keep.has(j));
}

/**
 * Whether the calling component is still on screen, for a toast's button that works only while it
 * is: one that opens the component's own dialog (`ToastAction.applies`).
 */
export function useStillShown(): () => boolean {
  const shown = useRef(true);
  useEffect(() => {
    shown.current = true;
    return () => {
      shown.current = false;
    };
  }, []);
  return useCallback(() => shown.current, []);
}

/** Whether a notification's button still does what it says. */
export const actionApplies = (action: ToastAction) => action.applies?.() ?? true;

/** Trace panels on screen, by key, which `useTraceWatch` (netdiag.ts) keeps; a trace that finishes while its panel shows it needs no toast. */
export const watchedTraces = new Map<string, number>();

/** One line for a trace job: the step it's on, or how it ended. */
export function traceSummary(job: Job): string {
  const report = job.trace?.report;
  const verdict = report?.verdict;
  if (verdict && ["pass", "warn", "fail"].includes(verdict.status))
    return t("activity.trace.verdict", { pass: "Reachable. {{summary}}", warn: "Reachable, with a warning. {{summary}}", other: "Not reachable. {{summary}}" }, { select: verdict.status, summary: verdict.summary });
  const step = report?.steps.find((s) => s.status === "running");
  return step ? `${step.title}…` : t("activity.trace.starting", "Starting the trace…");
}

/**
 * The store, the actions and the listeners for jobs the backend starts, made once per provider. The
 * actions never change, so reading them (`useActivity`) re-renders nothing.
 */
function createActivity(queryClient: QueryClient, prefsRef: { readonly current: Preferences }) {
  const store = createStore();
  const recent = new Map<string, number>();

  const addJob = (job: Job) => store.set((s) => ({ ...s, jobs: capJobs([job, ...s.jobs]) }));

  const patchJob = (id: string, patch: Partial<Job> | ((job: Job) => Partial<Job>)) =>
    // A report for a job that's gone, such as one cleared from Activity, changes nothing.
    store.set((s) => (s.jobs.some((job) => job.id === id) ? { ...s, jobs: s.jobs.map((job) => (job.id === id ? { ...job, ...(typeof patch === "function" ? patch(job) : patch) } : job)) } : s));

  const notify = (content: ToastContent, category: NotifyCategory) => {
    const key = `${content.title}\u0000${content.description ?? ""}`;
    const now = Date.now();
    if (now - (recent.get(key) ?? 0) < 2000) return;
    for (const [seen, at] of recent) if (now - at >= 2000) recent.delete(seen);
    recent.set(key, now);

    store.set((s) => ({
      ...s,
      notices: [{ id: crypto.randomUUID(), tone: content.tone, title: content.title, description: content.description, time: now, action: content.action }, ...s.notices].slice(0, MAX_NOTICES),
    }));
    toastQueue.add(content, { timeout: content.tone === "danger" ? undefined : 6000 });

    const prefs = prefsRef.current;
    const enabled =
      category === "success" ? prefs.notifyOnSuccess : category === "failure" ? prefs.notifyOnFailure : category === "disconnect" ? prefs.notifyOnDisconnect : false;
    if (prefs.desktopNotifications && enabled && !document.hasFocus()) {
      void (async () => {
        let granted = await isPermissionGranted();
        if (!granted) granted = (await requestPermission()) === "granted";
        if (granted) sendNotification({ title: content.title, body: content.description });
      })();
    }
  };

  const finish = (id: string, status: JobStatus, error?: EngineErrorPayload) => patchJob(id, { status, error, endedAt: Date.now() });

  const transfer = (kind: "pull" | "push", engine: EngineKind, reference: string) => {
    const id = crypto.randomUUID();
    addJob({ id, kind, title: t("activity.transfer.title", { pull: "Pull {{reference}}", other: "Push {{reference}}" }, { select: kind, reference }), engine, status: "running", output: [], startedAt: Date.now(), progress: { layers: [], message: null } });
    return (kind === "pull" ? api.pull : api.push)(engine, reference, id, (progress) => patchJob(id, { progress }))
      .then(() => {
        finish(id, "succeeded");
        void queryClient.invalidateQueries({ queryKey: [engine, "images"] });
        notify(
          kind === "pull"
            ? { tone: "ok", title: t("activity.pull.done", "Pulled {{reference}}", { reference }), action: { label: t("activity.pull.run", "Run…"), run: () => requestRun(reference) } }
            : { tone: "ok", title: t("activity.push.done", "Pushed {{reference}}", { reference }), description: t("activity.push.available", "It's now available from {{registry}}.", { registry: registryOf(reference) }) },
          "success",
        );
        return true;
      })
      .catch((error: EngineErrorPayload) => {
        if (error.code === "cancelled") {
          finish(id, "cancelled");
          return false;
        }
        finish(id, "failed", error);
        const title = t("activity.transfer.failed", { pull: "Couldn't pull {{reference}}", other: "Couldn't push {{reference}}" }, { select: kind, reference });
        // The organization's registries refused it: its reason, and where the whole list is.
        if (error.code === "blocked") {
          notify({ tone: "danger", title, description: error.message, action: { label: t("activity.transfer.allowedRegistries", "See Allowed Registries"), href: "/settings?section=organization" } }, "failure");
                    return false;
        }
        const auth = isAuthError(error.message);
        const target = !auth && isNetworkError(error.message) ? imageTarget(reference) : null;
        notify(
          {
            tone: "danger",
            title,
            description: auth
              ? t(
                  "activity.transfer.refused",
                  {
                    pull: "{{registry}} turned the request down. Sign in if the image is private, and check the name and tag.",
                    other: "{{registry}} turned the push down. Sign in with an account that can write to this repository.",
                  },
                  { select: kind, registry: registryOf(reference) },
                )
              : error.message,
            action: auth
              ? { label: t("activity.transfer.signIn", "Sign In…"), run: () => requestSignIn(registryOf(reference)) }
              : target
                ? { label: t("activity.transfer.networkDoctor", "Run Network Doctor"), href: doctorHref({ target, run: true }) }
                : undefined,
          },
          "failure",
        );
        return false;
      });
  };
  const pull = (engine: EngineKind, reference: string) => transfer("pull", engine, reference);
  const push = (engine: EngineKind, reference: string) => transfer("push", engine, reference);

  const build = (engine: EngineKind, spec: BuildSpec) => {
    const id = crypto.randomUUID();
    const name = spec.tags[0] || spec.context.split(/[\\/]/).filter(Boolean).pop() || t("activity.build.unnamed", "image");
    addJob({ id, kind: "build", title: t("activity.build.title", "Build {{name}}", { name }), engine, status: "running", output: [], startedAt: Date.now(), build: { steps: [], exporting: false, error: null } });
    const refreshHistory = () => void queryClient.invalidateQueries({ queryKey: ["builds"] });
    let listed = false;
    api
      .build(engine, spec, id, (progress) => {
        patchJob(id, { build: progress });
        // The history record exists once the build starts reporting; show it in the list.
        if (!listed) (listed = true), refreshHistory();
      })
      .finally(refreshHistory)
      .then(() => {
        finish(id, "succeeded");
        void queryClient.invalidateQueries({ queryKey: [engine, "images"] });
        notify(
          {
            tone: "ok",
            title: t("activity.build.done", "Built {{name}}", { name }),
            action: spec.tags[0]
              ? { label: t("activity.build.viewImage", "View Image"), href: `/images/${encodeURIComponent(spec.tags[0])}` }
              : { label: t("activity.build.viewImages", "View Images"), href: "/images" },
          },
          "success",
        );
      })
      .catch((error: EngineErrorPayload) => {
        if (error.code === "cancelled") {
          finish(id, "cancelled");
          return;
        }
        finish(id, "failed", error);
        notify(
          { tone: "danger", title: t("activity.build.failed", "Couldn't build {{name}}", { name }), description: error.message, action: { label: t("activity.build.viewBuild", "View Build"), href: `/builds/${id}` } },
          "failure",
        );
      });
    return id;
  };

  const runTask = (
    engine: EngineKind,
    title: string,
    start: ImageFileOp | TaskStart,
    done: { title: string; action?: ToastContent["action"]; invalidate?: string[]; quiet?: () => boolean; quietFailure?: () => boolean; after?: () => void },
    subject?: JobSubject,
  ) => {
    const id = crypto.randomUUID();
    addJob({ id, kind: "task", title, engine, status: "running", output: [], startedAt: Date.now(), subject });
    const onOutput = (line: string) => patchJob(id, (job) => ({ output: [...job.output, line].slice(-MAX_OUTPUT_LINES) }));
    const onTransfer = (transfer: Transfer) => patchJob(id, { transfer });
    const onProgress = (progress: PullProgress) => patchJob(id, { progress });
    (typeof start === "function" ? start(id, onOutput, onTransfer, onProgress) : api.imageFileJob(engine, start, id, onOutput))
      .then(() => {
        finish(id, "succeeded");
        for (const key of done.invalidate ?? ["images"]) void queryClient.invalidateQueries({ queryKey: [engine, key] });
        done.after?.();
        // A result already on screen needs no toast; the job still lands in Activity.
        if (!done.quiet?.()) notify({ tone: "ok", title: done.title, action: done.action }, "success");
      })
      .catch((error: EngineErrorPayload) => {
        if (error.code === "cancelled") {
          finish(id, "cancelled");
          return;
        }
        finish(id, "failed", error);
        if (!done.quietFailure?.()) notify({ tone: "danger", title: t("activity.failure.title", "{{title}} failed", { title }), description: error.message }, "failure");
      });
  };
  /** A job that changes an engine itself (start, set up, install, update) and reports its output. */
  const engineJob = async (
    engine: EngineKind,
    title: string,
    work: (id: string, onOutput: (line: string) => void) => Promise<EngineInfo>,
    done: (info: EngineInfo) => string,
  ): Promise<EngineInfo | null> => {
    const id = crypto.randomUUID();
    addJob({ id, kind: "prepare", title, engine, status: "running", output: [], startedAt: Date.now() });
    try {
      const info = await work(id, (line) => patchJob(id, (job) => ({ output: [...job.output, line].slice(-MAX_OUTPUT_LINES) })));
      finish(id, "succeeded");
      notify({ tone: "ok", title: done(info) }, "success");
      return info;
    } catch (e) {
      const error = e as EngineErrorPayload;
      if (error.code === "cancelled") {
        finish(id, "cancelled");
        return null;
      }
      finish(id, "failed", error);
      notify({ tone: "danger", title: t("activity.failure.title", "{{title}} failed", { title }), description: error.message }, "failure");
      return null;
    }
  };
  const prepare = (engine: EngineKind, title: string) =>
    engineJob(engine, title, (id, onOutput) => api.prepare(engine, id, onOutput), (info) => t("activity.prepare.ready", "{{engine}} is ready", { engine: info.displayName }));
  const transferTask = async <T,>(
    engine: EngineKind,
    title: string,
    start: (jobId: string, onProgress: (p: PullProgress) => void, onOutput: (line: string) => void) => Promise<T>,
    done: (result: T) => ToastContent | null,
    kind: "pull" | "task" = "pull",
  ): Promise<T | null> => {
    const id = crypto.randomUUID();
    addJob({ id, kind, title, engine, status: "running", output: [], startedAt: Date.now(), ...(kind === "pull" ? { progress: { layers: [], message: null } } : {}) });
    try {
      const result = await start(
        id,
        (progress) => patchJob(id, { progress }),
        (line) => patchJob(id, (job) => ({ output: [...job.output, line].slice(-MAX_OUTPUT_LINES) })),
      );
      finish(id, "succeeded");
      // A pull changes what's on the engine; a check doesn't.
      if (kind === "pull") for (const key of ["images", "containers", "apps"]) void queryClient.invalidateQueries({ queryKey: [engine, key] });
      const content = done(result);
      if (content) notify(content, "success");
      return result;
    } catch (e) {
      const error = e as EngineErrorPayload;
      // Even a failed update may have pulled the image or replaced a container part way.
      if (kind === "pull") for (const key of ["images", "containers", "apps"]) void queryClient.invalidateQueries({ queryKey: [engine, key] });
      if (error.code === "cancelled") {
        finish(id, "cancelled");
        return null;
      }
      finish(id, "failed", error);
      notify({ tone: "danger", title: t("activity.failure.title", "{{title}} failed", { title }), description: error.message }, "failure");
      return null;
    }
  };
  const trace = (engine: EngineKind, request: TraceRequest, meta: { key: string; title: string; href?: string }) => {
    const id = crypto.randomUUID();
    const base = { key: meta.key, href: meta.href };
    addJob({ id, kind: "trace", title: meta.title, engine, status: "running", output: [], startedAt: Date.now(), trace: { ...base, report: null } });
    const quiet = () => watchedTraces.has(meta.key);
    api
      .netdiagTrace(engine, request, id, (report) => patchJob(id, { trace: { ...base, report } }))
      .then((report) => {
        patchJob(id, { trace: { ...base, report } });
        finish(id, "succeeded");
        if (quiet()) return;
        const status = report.verdict?.status;
        notify(
          {
            tone: status === "pass" ? "ok" : status === "warn" ? "warn" : "danger",
            title: t(
              "activity.trace.done",
              { pass: "{{title}}: reachable", warn: "{{title}}: reachable, with a warning", other: "{{title}}: not reachable" },
              { select: status ?? "fail", title: meta.title },
            ),
            description: report.verdict?.summary,
            action: meta.href ? { label: t("activity.trace.viewTrace", "View Trace"), href: meta.href } : undefined,
          },
          status === "fail" ? "failure" : "success",
        );
      })
      .catch((error: EngineErrorPayload) => {
        if (error.code === "cancelled") {
          finish(id, "cancelled");
          return;
        }
        finish(id, "failed", error);
        if (!quiet()) notify({ tone: "danger", title: t("activity.failure.title", "{{title}} failed", { title: meta.title }), description: error.message }, "failure");
      })
      .finally(() => {
        // The helper image may have just been pulled.
        if (request.allowPull) void queryClient.invalidateQueries({ queryKey: [engine, "netdiag"] });
      });
    return id;
  };
  const installEngine = async (engine: EngineKind, action: InstallAction, version: string | null, title: string) => {
    const info = await engineJob(
      engine,
      title,
      (id, onOutput) => api.engineInstall(engine, action, version, id, onOutput),
      (next) => t("activity.install.done", { install: "{{engine}} is installed", other: "{{engine}} is updated" }, { select: action, engine: next.displayName }),
    );
    void queryClient.invalidateQueries({ queryKey: ["engines", "versions"] });
    return info;
  };
  const cancel = (id: string) => void api.cancelJob(id);
  const clearFinished = () => store.set((s) => ({ ...s, jobs: s.jobs.filter((j) => j.status === "running") }));
  const clearNotices = () => store.set((s) => (s.notices.length ? { ...s, notices: [] } : s));

  // Watch sessions run in the background: their rebuilds join Activity like any build, and a
  // failure says so wherever you are.
  const bindEvents = () => {
    const offs = [
      bindListener(
        listen<WatchNotice>("watch://event", ({ payload }) => {
          void queryClient.invalidateQueries({ queryKey: [payload.engine, "watch"] });
          const event = payload.event;
          if (!event) return;
          const href = `/apps/${encodeURIComponent(payload.app)}?tab=watch`;
          if (event.kind === "rebuilding" && event.jobId) {
            addJob({
              id: event.jobId,
              kind: "build",
              title: t("activity.watch.rebuild", "Rebuild {{name}}", { name: event.service ?? payload.app }),
              engine: payload.engine,
              status: "running",
              output: [],
              startedAt: event.atMs,
              build: { steps: [], exporting: false, error: null },
            });
            void queryClient.invalidateQueries({ queryKey: ["builds"] });
          } else if (event.jobId && (event.kind === "rebuilt" || event.kind === "failed" || event.kind === "cancelled")) {
            finish(
              event.jobId,
              event.kind === "rebuilt" ? "succeeded" : event.kind === "cancelled" ? "cancelled" : "failed",
              event.kind === "failed" ? { code: "command", message: event.detail ?? event.message, detail: null } : undefined,
            );
            void queryClient.invalidateQueries({ queryKey: ["builds"] });
            void queryClient.invalidateQueries({ queryKey: [payload.engine, "images"] });
          }
          if (event.kind === "failed") {
            notify({ tone: "danger", title: event.message, description: event.detail ?? undefined, action: { label: t("activity.watch.viewWatch", "View Watch"), href } }, "failure");
          }
        }),
        "watch://event",
      ),
      bindListener(
        listen<WatchBuildNotice>("watch://build", ({ payload }) => patchJob(payload.jobId, { build: payload.progress })),
        "watch://build",
      ),
      // Agents act through Quayside's MCP server once you allow it; their actions join Activity too.
      bindListener(
        listen<McpJobEvent>("mcp://job", ({ payload: e }) => {
          if (e.phase === "started") {
            const progress = e.kind === "pull" ? { layers: [], message: null } : undefined;
            addJob({ id: e.jobId, kind: e.kind, title: t("activity.agentJob.title", "{{title}} · asked by {{client}}", { title: e.title, client: e.client }), engine: e.engine, status: "running", output: [], startedAt: Date.now(), progress });
          } else if (e.phase === "output") {
            patchJob(e.jobId, (job) => ({ output: [...job.output, e.line].slice(-MAX_OUTPUT_LINES) }));
          } else if (e.phase === "progress") {
            patchJob(e.jobId, { progress: e.progress });
          } else {
            finish(e.jobId, e.status, e.error ?? undefined);
            for (const key of ["containers", "images", "apps", "networks", "volumes", "preflight", "mounts", "security"]) {
              void queryClient.invalidateQueries({ queryKey: [e.engine, key] });
            }
            const askedBy = t("activity.agentJob.askedBy", "Asked by {{client}}.", { client: e.client });
            if (e.status === "succeeded") notify({ tone: "ok", title: e.title, description: askedBy }, "success");
            if (e.status === "failed") notify({ tone: "danger", title: e.title, description: e.error?.message ?? askedBy }, "failure");
          }
        }),
        "mcp://job",
      ),
      // Scheduled volume backups run in the background (src-tauri/src/savepoints/schedule.rs).
      bindListener(
        listen<SavePointJobEvent>("savepoint://job", ({ payload: e }) => {
          if (e.phase === "started") {
            addJob({ id: e.jobId, kind: "task", title: e.title, engine: e.engine, status: "running", output: [], startedAt: Date.now() });
          } else if (e.phase === "progress") {
            const step = e.line.split(" · ")[0];
            patchJob(e.jobId, (job) => ({ output: [...(job.output.at(-1)?.startsWith(step) ? job.output.slice(0, -1) : job.output), e.line].slice(-MAX_OUTPUT_LINES) }));
          } else {
            const ok = e.status === "done";
            patchJob(e.jobId, (job) => ({ output: [...job.output, e.message].slice(-MAX_OUTPUT_LINES) }));
            finish(e.jobId, ok ? "succeeded" : "failed", ok ? undefined : { code: "command", message: e.status === "skipped" ? t("activity.backup.skippedMessage", "Skipped. {{message}}", { message: e.message }) : e.message, detail: null });
            void queryClient.invalidateQueries({ queryKey: [e.engine, "backups"] });
            if (!ok) {
              notify(
                {
                  tone: e.status === "skipped" ? "warn" : "danger",
                  title: t("activity.backup.notDone", { skipped: "Skipped the scheduled backup of {{volume}}", other: "The scheduled backup of {{volume}} failed" }, { select: e.status, volume: e.volume }),
                  description: e.message,
                  action: { label: t("activity.backup.viewBackups", "View Backups"), href: `/volumes/${encodeURIComponent(e.volume)}?tab=backups` },
                },
                "failure",
              );
            }
          }
        }),
        "savepoint://job",
      ),
    ];
    return () => offs.forEach((off) => off());
  };

  const actions: ActivityActions = { pull, push, build, runTask, prepare, transferTask, trace, installEngine, cancel, clearFinished, clearNotices, notify };
  return { actions, store, bindEvents };
}

export function ActivityProvider({ children }: { children: ReactNode }) {
  const queryClient = useQueryClient();
  const { preferences } = usePreferences();
  const prefsRef = useRef(preferences);
  prefsRef.current = preferences;
  const [activity] = useState(() => createActivity(queryClient, prefsRef));
  useEffect(activity.bindEvents, [activity]);
  return <ActivityContext.Provider value={activity}>{children}</ActivityContext.Provider>;
}

function useActivityContext() {
  const context = useContext(ActivityContext);
  // i18n-ignore: a developer's error
  if (!context) throw new Error("useActivity must be used inside ActivityProvider");
  return context;
}

/** Starts jobs and sends notifications. Reading it never re-renders anything; read jobs with `useJobs`. */
export function useActivity(): ActivityActions {
  return useActivityContext().actions;
}

/** The same value, or two lists with the same items in the same order. */
export function sameItems<T>(a: T, b: T): boolean {
  if (Object.is(a, b)) return true;
  return Array.isArray(a) && Array.isArray(b) && a.length === b.length && a.every((item, i) => Object.is(item, b[i]));
}

/**
 * Reads the jobs (newest first) through `select`, and re-renders only when its result changes by
 * `isEqual`: lists item by item, anything else by identity. Each progress report or output line
 * gives its job a new object, so select what the component shows, such as a flag, a count, a line
 * of text or the one job it follows, not the whole list. `select` runs on every change to any job.
 */
export function useJobs<T>(select: (jobs: Job[]) => T, isEqual: (a: T, b: T) => boolean = sameItems): T {
  const { store } = useActivityContext();
  const shown = useRef<{ value: T } | null>(null);
  // Each render reads afresh, so a selection that depends on more than the jobs (the language, a
  // prop) stays current. Between renders, a result equal to the one on screen keeps that one, so a
  // change elsewhere in the list doesn't re-render this component.
  let last: { jobs: Job[]; value: T } | null = null;
  const read = () => {
    const jobs = store.get().jobs;
    if (last?.jobs === jobs) return last.value;
    const next = select(jobs);
    const before = last ?? shown.current;
    last = { jobs, value: before && isEqual(before.value, next) ? before.value : next };
    return last.value;
  };
  const value = useSyncExternalStore(store.subscribe, read, read);
  useEffect(() => {
    shown.current = { value };
  }, [value]);
  return value;
}

/** The notifications Activity keeps, newest first. */
export function useNotices(): Notice[] {
  const { store } = useActivityContext();
  const read = () => store.get().notices;
  return useSyncExternalStore(store.subscribe, read, read);
}

/** "45 MB of about 168 MB", or "45 MB written" while the size is unknown. */
export function transferSummary(transfer: Transfer | undefined, format: (bytes: number) => string): string {
  if (!transfer || transfer.bytes === 0) return t("activity.transferSummary.starting", "Starting…");
  if (!transfer.total) return t("activity.transferSummary.written", "{{bytes}} written", { bytes: format(transfer.bytes) });
  return t("activity.transferSummary.ofAbout", "{{bytes}} of about {{total}}", { bytes: format(transfer.bytes), total: format(transfer.total) });
}
