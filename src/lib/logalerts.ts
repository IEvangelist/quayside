/**
 * Log alert rules (`log-alerts` in Settings > Labs; src-tauri/src/logalerts): a query and a
 * threshold on a container, an app, a Podman pod, a dev container or a Kubernetes app, checked
 * against its logs in the background. The list is read once and kept fresh by the backend's
 * events; nothing polls.
 */
import { listen } from "@tauri-apps/api/event";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { BellOff, BellRing, CircleDashed, Eye, Pause, Unplug } from "lucide-react";
import { useEffect } from "react";
import type { LampSpec } from "../components/status";
import { call, type EngineKind } from "./api";
import { t } from "./i18n";
import { bindListener } from "./listen";
import type { QueryScope } from "./logquery";

/** When a rule fires: at least `count` matching lines within `minutes`, or none for `minutes`. */
export type AlertWhen = { kind: "atLeast"; count: number; minutes: number } | { kind: "none"; minutes: number };

/** A rule's webhook. Its address stays in the credential store; only the host comes back. */
export interface AlertWebhook {
  host: string;
  /** The matching lines go with the call, secrets masked. */
  lines: boolean;
}

export interface AlertRule {
  id: string;
  name: string;
  scope: QueryScope;
  query: string;
  when: AlertWhen;
  webhook?: AlertWebhook;
  enabled: boolean;
  createdMs: number;
}

export interface AlertFiring {
  rule: string;
  ruleName: string;
  at: number;
  /** The engine it fired on; none for a rule on a Kubernetes app, which watches a cluster. */
  engine?: EngineKind;
  /** The Kubernetes context, for a rule on a Kubernetes app. */
  context?: string;
  scope: QueryScope;
  /** The container whose line tipped it, or the one that went quiet; none for a quiet app, pod or dev container. */
  container?: string;
  containerId?: string;
  /** The pod that container is in, on a Kubernetes cluster. */
  pod?: string;
  kind: "atLeast" | "none";
  matches: number;
  minutes: number;
  query: string;
  /** The last few matching lines, secrets masked. */
  lines: string[];
  /** What changed around then, from the change timeline while it records. */
  changes: string[];
}

export interface WebhookDelivery {
  at: number;
  ok: boolean;
  status?: number;
  tookMs: number;
  error?: string;
}

export interface AlertStatus {
  /** What it follows: running containers by name, or `pod/container` on a Kubernetes cluster. */
  following: string[];
  fired: AlertFiring[];
  webhook?: WebhookDelivery;
  /** Why it can't follow what it watches now, such as a cluster it can't reach. */
  problem?: string;
  /** The Kubernetes context a rule on a Kubernetes app follows it in. */
  context?: string;
}

export interface AlertRuleView extends AlertRule {
  status: AlertStatus;
}

export interface AlertsView {
  /** Rules run now: the flag is on. */
  on: boolean;
  refusal?: string;
  rules: AlertRuleView[];
}

export type WebhookChange = { kind: "none" } | { kind: "keep"; lines: boolean } | { kind: "set"; url: string; lines: boolean };

export interface AlertDraft {
  id: string | null;
  name: string;
  scope: QueryScope;
  query: string;
  when: AlertWhen;
  enabled: boolean;
  webhook: WebhookChange;
}

/** How often a rule would have fired on the lines a Logs tab holds. */
export interface AlertPreview {
  firings: number[];
  count: number;
  matches: number;
  from: number | null;
  to: number | null;
}

/** What a Logs tab's rules are about. */
export type AlertTarget =
  /** A container, maybe in a Compose app, whose rules show beside the container's own. */
  | { kind: "container"; name: string; app: string | null }
  | { kind: "app"; name: string }
  /** A Kubernetes app: `id` is `k8s/<namespace>/<name>`, followed in `context`. */
  | { kind: "kube"; id: string; name: string; context: string | null }
  | { kind: "pod"; name: string }
  /** A dev container. `containers` are its containers' names now: a rule from before dev containers had rules of their own names one. */
  | { kind: "devContainer"; name: string; folder: string; config: string; key: string; containers: string[] };

export const ALERTS_CHANGED = "log-alerts://changed";
export const ALERTS_FIRED = "log-alerts://fired";
export const ALERTS_KEY = ["log-alerts"];

export const alertsApi = {
  list: () => call<AlertsView>("log_alerts_list"),
  save: (draft: AlertDraft) => call<AlertsView>("log_alert_save", { draft }),
  remove: (id: string) => call<AlertsView>("log_alert_remove", { id }),
  toggle: (id: string, enabled: boolean) => call<AlertsView>("log_alert_toggle", { id, enabled }),
  test: (draft: AlertDraft) => call<WebhookDelivery>("log_alert_test", { draft }),
  preview: (view: string, query: string, when: AlertWhen) => call<AlertPreview>("log_alert_preview", { view, query, when }),
};

/** Every rule, read once while `enabled` and kept fresh by the backend's event. */
export function useAlerts(enabled: boolean) {
  const client = useQueryClient();
  useEffect(() => {
    if (!enabled) return;
    return bindListener(
      listen(ALERTS_CHANGED, () => void client.invalidateQueries({ queryKey: ALERTS_KEY })),
      ALERTS_CHANGED,
    );
  }, [client, enabled]);
  return useQuery({ queryKey: ALERTS_KEY, queryFn: alertsApi.list, enabled, staleTime: Infinity, refetchOnWindowFocus: false });
}

/** A Kubernetes app's namespace and name, from its id: `k8s/<namespace>/<name>`. */
export function kubeApp(id: string): { namespace: string; name: string } | null {
  const m = /^k8s\/([^/]+)\/(.+)$/.exec(id);
  return m ? { namespace: m[1], name: m[2] } : null;
}

/** What a new rule from a Logs tab watches: for a container in an app, the container or the whole app. */
export function scopeOf(target: AlertTarget, wholeApp = false): QueryScope {
  switch (target.kind) {
    case "container":
      return wholeApp && target.app ? { kind: "app", name: target.app } : { kind: "container", name: target.name };
    case "app":
      return { kind: "app", name: target.name };
    case "kube":
      return { kind: "app", name: target.id };
    case "pod":
      return { kind: "pod", name: target.name };
    case "devContainer":
      return { kind: "devContainer", name: target.name, folder: target.folder, config: target.config, key: target.key };
  }
}

function covers(s: QueryScope, target: AlertTarget): boolean {
  switch (target.kind) {
    case "container":
      return (s.kind === "container" && s.name === target.name) || (s.kind === "app" && s.name === target.app);
    case "app":
      return s.kind === "app" && s.name === target.name;
    case "kube":
      return s.kind === "app" && s.name === target.id;
    case "pod":
      return s.kind === "pod" && s.name === target.name;
    case "devContainer":
      return s.kind === "devContainer" ? s.key === target.key : s.kind === "container" && target.containers.includes(s.name);
  }
}

/** The rules on what a Logs tab shows: a container's own and its app's, or those on the app, pod, dev container or Kubernetes app. */
export function rulesFor(view: AlertsView | undefined, target: AlertTarget): AlertRuleView[] {
  return (view?.rules ?? []).filter((r) => covers(r.scope, target));
}

const minutesWords = (minutes: number) => t("logs.alerts.minutes", { one: "{{count}} minute", other: "{{count}} minutes" }, { count: minutes });

/** "at least 5 matches in 5 minutes", "no match for 10 minutes"; with `start`, the form that opens a sentence: "At least 5 matches in 5 minutes". */
export function whenWords(when: AlertWhen, start = false): string {
  const minutes = minutesWords(when.minutes);
  if (when.kind === "atLeast") {
    const values = { count: when.count, minutes };
    return start
      ? t("logalerts.when.atLeastStart", { one: "At least {{count}} match in {{minutes}}", other: "At least {{count}} matches in {{minutes}}" }, values)
      : t("logs.alerts.when.atLeast", { one: "at least {{count}} match in {{minutes}}", other: "at least {{count}} matches in {{minutes}}" }, values);
  }
  return start ? t("logalerts.when.noneStart", "No match for {{minutes}}", { minutes }) : t("logs.alerts.when.none", "no match for {{minutes}}", { minutes });
}

/** What a rule watches, as a firing names it: `shop`, `pod web`, `the api dev container`. */
export function scopeWords(scope: QueryScope): string {
  switch (scope.kind) {
    case "pod":
      return t("logs.alerts.scope.pod", "pod {{name}}", { name: scope.name });
    case "devContainer":
      return t("logs.alerts.scope.devContainer", "the {{name}} dev container", { name: scope.name });
    case "app":
      return kubeApp(scope.name)?.name ?? scope.name;
    default:
      return scope.name;
  }
}

/** Everything a rule watches: `every container in shop`, `every container in pod web`. */
export function watchesWords(scope: QueryScope): string {
  const kube = scope.kind === "app" ? kubeApp(scope.name) : null;
  if (kube) return t("logs.alerts.watches.kube", "every container in the pods of {{name}}", { name: kube.name });
  if (scope.kind === "app") return t("logs.alerts.watches.app", "every container in {{name}}", { name: scope.name });
  if (scope.kind === "pod") return t("logs.alerts.watches.pod", "every container in pod {{name}}", { name: scope.name });
  return scopeWords(scope);
}

/** Where a rule fired: the container that matched (in its pod, on a cluster), or what the rule watches. */
export function firingPlace(f: AlertFiring): string {
  if (f.container && f.pod) return t("logs.alerts.place.inPod", "{{container}} in pod {{pod}}", { container: f.container, pod: f.pod });
  return f.container ?? scopeWords(f.scope);
}

/** A firing in one sentence, as the backend's webhook text reads; `where` leaves out where it fired. */
export function firingSentence(f: AlertFiring, where = true): string {
  const values = { count: f.matches, query: f.query, minutes: minutesWords(f.minutes), on: firingPlace(f) };
  if (f.kind === "atLeast") {
    return where
      ? t("logs.alerts.fired.atLeastOn", { one: "{{count}} line matched {{query}} within {{minutes}} on {{on}}.", other: "{{count}} lines matched {{query}} within {{minutes}} on {{on}}." }, values)
      : t("logs.alerts.fired.atLeast", { one: "{{count}} line matched {{query}} within {{minutes}}.", other: "{{count}} lines matched {{query}} within {{minutes}}." }, values);
  }
  return where ? t("logs.alerts.fired.noneOn", "No line matched {{query}} for {{minutes}} on {{on}}.", values) : t("logs.alerts.fired.none", "No line matched {{query}} for {{minutes}}.", values);
}

/** The Logs tab a rule watches, with a query in it: an app's, a pod's, a dev container's or a container's. */
export function logsHref(scope: QueryScope, query: string, containerId?: string): string {
  const rest = `?tab=logs&q=${encodeURIComponent(query)}`;
  switch (scope.kind) {
    case "app":
      // A Kubernetes app's id is its route: /apps/k8s/<namespace>/<name>.
      return kubeApp(scope.name) ? `/apps/${scope.name.split("/").map(encodeURIComponent).join("/")}${rest}` : `/apps/${encodeURIComponent(scope.name)}${rest}`;
    case "pod":
      return `/pods/${encodeURIComponent(scope.name)}${rest}`;
    case "devContainer":
      return `/apps/devcontainer/${encodeURIComponent(scope.key)}${rest}`;
    case "container":
      return `/containers/${encodeURIComponent(containerId ?? scope.name)}${rest}`;
  }
}

/** The Logs tab a firing's rule watches, with the rule's query in it. */
export function firingHref(f: AlertFiring): string {
  return logsHref(f.scope, f.query, f.containerId ?? f.container);
}

/** What a rule follows, in words: its containers' names, or how many containers in how many pods on a cluster. */
export function followingWords(rule: AlertRuleView): string {
  const following = rule.status.following;
  if (rule.scope.kind !== "app" || !kubeApp(rule.scope.name)) return list(following);
  const pods = new Set(following.map((f) => f.split("/")[0])).size;
  const inPods = t("logs.alerts.count.pods", { one: "{{count}} pod", other: "{{count}} pods" }, { count: pods });
  return t("logs.alerts.count.containersInPods", { one: "{{count}} container in {{pods}}", other: "{{count}} containers in {{pods}}" }, { count: following.length, pods: inPods });
}

/** Names as a sentence lists them: "a", "a and b", "a, b and c". */
export function list(items: string[]): string {
  if (items.length <= 1) return items.join("");
  return t("logs.alerts.list", "{{first}} and {{last}}", { first: items.slice(0, -1).join(", "), last: items[items.length - 1] });
}

/** How long a firing keeps a rule marked as fired. */
export const FIRED_RECENTLY_MS = 60 * 60_000;

export type RuleState = "off" | "paused" | "problem" | "fired" | "waiting" | "watching";

/** A rule's lamp: what it's doing, in a shape and a word. */
export function ruleLamp(state: RuleState): LampSpec {
  switch (state) {
    case "watching":
      return { tone: "ok", label: t("logs.alerts.state.watching", "Watching"), icon: Eye };
    case "waiting":
      return { tone: "idle", label: t("logs.alerts.state.waiting", "Waits for it to run"), icon: CircleDashed };
    case "fired":
      return { tone: "danger", label: t("logs.alerts.state.fired", "Fired"), icon: BellRing };
    case "problem":
      return { tone: "warn", label: t("logs.alerts.state.problem", "Can't follow"), icon: Unplug };
    case "paused":
      return { tone: "idle", label: t("logs.alerts.state.paused", "Paused"), icon: Pause };
    case "off":
      return { tone: "idle", label: t("logs.alerts.state.off", "Off"), icon: BellOff };
  }
}

/** What a rule is doing now, for its lamp. */
export function ruleState(rule: AlertRuleView, on: boolean, now: number): RuleState {
  if (!on) return "off";
  if (!rule.enabled) return "paused";
  if (rule.status.problem) return "problem";
  const last = rule.status.fired[0];
  if (last && now - last.at < FIRED_RECENTLY_MS) return "fired";
  return rule.status.following.length ? "watching" : "waiting";
}
