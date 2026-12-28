/**
 * Log alert rules (`log-alerts` in Settings > Labs; src-tauri/src/logalerts): a query and a
 * threshold on a container or an app, checked against its logs in the background. The list is read
 * once and kept fresh by the backend's events; nothing polls.
 */
import { listen } from "@tauri-apps/api/event";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { call, type EngineKind } from "./api";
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
  engine: EngineKind;
  scope: QueryScope;
  /** The container whose line tipped it, or the one that went quiet; none for a quiet app. */
  container?: string;
  containerId?: string;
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
  /** The running containers it follows, by name. */
  following: string[];
  fired: AlertFiring[];
  webhook?: WebhookDelivery;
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

/** The rules on a container (by name) or on its app. */
export function rulesFor(view: AlertsView | undefined, container: string | null, app: string | null): AlertRuleView[] {
  return (view?.rules ?? []).filter((r) => (r.scope.kind === "container" ? r.scope.name === container : r.scope.name === app));
}

const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

/** "at least 5 matches in 5 minutes", "no match for 10 minutes". */
export function whenWords(when: AlertWhen): string {
  return when.kind === "atLeast" ? `at least ${plural(when.count, "match", "matches")} in ${plural(when.minutes, "minute", "minutes")}` : `no match for ${plural(when.minutes, "minute", "minutes")}`;
}

/** A firing in one sentence, as the backend's webhook text reads; `where` leaves out where it fired. */
export function firingSentence(f: AlertFiring, where = true): string {
  const on = where ? ` on ${f.container ?? f.scope.name}` : "";
  return f.kind === "atLeast"
    ? `${plural(f.matches, "line", "lines")} matched ${f.query} within ${plural(f.minutes, "minute", "minutes")}${on}.`
    : `No line matched ${f.query} for ${plural(f.minutes, "minute", "minutes")}${on}.`;
}

/** The Logs tab a rule watches, with the rule's query in it: the app's for an app's rule. */
export function firingHref(f: AlertFiring): string {
  const q = encodeURIComponent(f.query);
  if (f.scope.kind === "app") return `/apps/${encodeURIComponent(f.scope.name)}?tab=logs&q=${q}`;
  return `/containers/${encodeURIComponent(f.containerId ?? f.container ?? f.scope.name)}?tab=logs&q=${q}`;
}

/** How long a firing keeps a rule marked as fired. */
export const FIRED_RECENTLY_MS = 60 * 60_000;

export type RuleState = "off" | "paused" | "fired" | "waiting" | "watching";

/** What a rule is doing now, for its lamp. */
export function ruleState(rule: AlertRuleView, on: boolean, now: number): RuleState {
  if (!on) return "off";
  if (!rule.enabled) return "paused";
  const last = rule.status.fired[0];
  if (last && now - last.at < FIRED_RECENTLY_MS) return "fired";
  return rule.status.following.length ? "watching" : "waiting";
}
