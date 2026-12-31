/**
 * Labs: features that change the system, need administrator rights, open a listener or run in the
 * background, each behind a flag that's off until someone turns it on (src-tauri/src/features.rs).
 * The list is read once and kept fresh by the backend's `features-changed` event; nothing polls.
 */
import { listen } from "@tauri-apps/api/event";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { call } from "./api";
import { bindListener } from "./listen";

/** Every flag, by the id the backend, policies and QUAYSIDE_FEATURES use. */
export type FeatureId =
  | "resource-saver"
  | "local-domains"
  | "mcp-gateway"
  | "microvm-sandboxes"
  | "windows-containers"
  | "usb-devices"
  | "parallel-stacks"
  | "change-timeline"
  | "log-alerts"
  | "testcontainers-control"
  | "local-models"
  | "energy"
  | "linux-machines"
  | "quayside-extensions"
  | "org-reporting";

/** The kind of change a flag makes, which picks its icon. */
export type EffectKind = "listens" | "downloads" | "installs" | "admin" | "background" | "changes" | "writes" | "sends";

export interface FeatureEffect {
  kind: EffectKind;
  /** A few words: "Listens on 127.0.0.1 and ::1, ports 80 and 443". */
  text: string;
}

/** Who holds a flag where it is: the organization's policy, or QUAYSIDE_FEATURES. */
export type FeatureLock = { by: "policy"; rule: "on" | "off" | "hidden"; source: string } | { by: "environment"; value: string };

export interface Feature {
  id: FeatureId;
  title: string;
  summary: string;
  effects: FeatureEffect[];
  /** Its docs page, maybe with an anchor. */
  docs: string;
  /** Turning it on or off takes effect when Quayside restarts. */
  restart: boolean;
  /** Its feature has landed; until then it stays out of Labs. */
  shipped: boolean;
  /** On, after the policy, QUAYSIDE_FEATURES and where Quayside runs. */
  on: boolean;
  /** What applies now; differs from `on` only until a restart. */
  active: boolean;
  /** Hidden from Labs by the organization's policy. */
  hidden: boolean;
  lock: FeatureLock | null;
  available: boolean;
  /** Why it can't run here: "Windows only". */
  reason: string | null;
  /** Turned on before, so turning it on again doesn't ask first. */
  confirmed: boolean;
}

export interface FeaturesView {
  features: Feature[];
  /** QUAYSIDE_FEATURES, while it's set. */
  environment: { value: string; unknown: string[] } | null;
}

export const FEATURES_EVENT = "features-changed";
export const FEATURES_KEY = ["features"];

export const featuresApi = {
  list: () => call<FeaturesView>("features_list"),
  set: (id: FeatureId, on: boolean) => call<FeaturesView>("features_set", { id, on }),
};

/** Every flag, read once and then kept fresh by the backend's event. */
export function useFeatures() {
  const client = useQueryClient();
  useEffect(() => bindListener(listen<FeaturesView>(FEATURES_EVENT, (e) => client.setQueryData(FEATURES_KEY, e.payload)), FEATURES_EVENT), [client]);
  return useQuery({ queryKey: FEATURES_KEY, queryFn: featuresApi.list, staleTime: Infinity, refetchOnWindowFocus: false });
}

/** Whether a Labs feature is on now. False until the list arrives, and for one that hasn't shipped. */
export function useFeature(id: FeatureId): boolean {
  return isOn(useFeatures().data, id);
}

export function isOn(view: FeaturesView | undefined, id: FeatureId): boolean {
  return view?.features.find((f) => f.id === id)?.active ?? false;
}
