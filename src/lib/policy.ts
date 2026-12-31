/**
 * Managed settings: the policy an organization deploys, as the backend read it (src-tauri/src/policy.rs).
 * It's read once at startup and kept here, so every setting can check its lock without asking again.
 * How Settings and View Policy show it is in policyView.ts, which loads with them.
 */
import { listen } from "@tauri-apps/api/event";
import { useSyncExternalStore } from "react";
import { call } from "./api";
import { bindListener } from "./listen";

/** Who a place's policy applies to: every user of this computer, your account, or a test file. */
export type PolicyScope = "machine" | "user" | "test";

export interface PolicySource {
  /** A registry key or a file path. */
  location: string;
  scope: PolicyScope;
  /** How many of the keys in effect came from here. */
  keys: number;
}

export interface PolicyEntry {
  /** Such as `features.energy` or `updates.channel`. */
  key: string;
  /** Secrets are already masked. */
  value: unknown;
  source: string;
  secret: boolean;
}

/** A setting the policy sets: locked, or the value a new install starts with and Reset goes back to. */
export interface PolicySetting {
  key: string;
  value: unknown;
  locked: boolean;
  source: string;
}

export interface PolicyIssue {
  /** Empty when the whole place couldn't be read. */
  key: string;
  source: string;
  problem: string;
}

export interface PolicyView {
  managed: boolean;
  sources: PolicySource[];
  entries: PolicyEntry[];
  settings: PolicySetting[];
  unknown: PolicyIssue[];
  issues: PolicyIssue[];
  readMs: number;
}

/** Sent when View Policy's Read Again finds a different policy. */
export const POLICY_EVENT = "policy-changed";

export const policyApi = {
  /** The policy in effect. `reload` reads every place again first. */
  get: (reload = false) => call<PolicyView>("policy_get", { reload }),
};

let current: PolicyView | null = null;
let pending: Promise<PolicyView | null> | null = null;
let listening = false;
const subscribers = new Set<() => void>();

function publish(view: PolicyView) {
  current = view;
  for (const notify of subscribers) notify();
}

/** Reads the policy, once unless `reload` asks every place again. Resolves to null if it can't be read. */
export function loadPolicy(reload = false): Promise<PolicyView | null> {
  if (pending && !reload) return pending;
  pending = policyApi.get(reload).then(
    (view) => (publish(view), view),
    () => null,
  );
  return pending;
}

function subscribe(notify: () => void) {
  subscribers.add(notify);
  if (!pending) void loadPolicy();
  if (!listening) {
    listening = true;
    bindListener(listen(POLICY_EVENT, () => void policyApi.get().then(publish, () => undefined)), POLICY_EVENT);
  }
  return () => {
    subscribers.delete(notify);
  };
}

/** The policy in effect, or null until it's read. Read once for the whole app. */
export function usePolicy(): PolicyView | null {
  return useSyncExternalStore(subscribe, () => current, () => null);
}

/** For tests: forgets the policy read so far. */
export function forgetPolicy() {
  current = null;
  pending = null;
}
