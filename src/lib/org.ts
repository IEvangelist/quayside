/**
 * What an organization's policy controls beyond settings (src-tauri/src/org): the registries
 * Quayside may use, signed images, organization reporting, offline bundles and the templates IT
 * deploys a policy with. Settings > Organization shows it all.
 */
import { useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { Channel } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect } from "react";
import { checkReference, registryRefusal, type Allowlist, type Refusal } from "./allowlist";
import { call, type EngineKind } from "./api";
import { useActiveKindOrNull } from "./engine";
import { FEATURES_EVENT } from "./features";
import { t } from "./i18n";
import { bindListener } from "./listen";
import { POLICY_EVENT } from "./policy";

export * from "./allowlist";

// ───────────── Signatures, reporting and bundles ─────────────

export interface Verified {
  reference: string;
  digest: string;
  signer: string;
  checkedMs: number;
  policy: string;
}

export interface SignedStatus {
  any: boolean;
  signers: string[];
  source: string;
}

export interface CosignStatus {
  path: string | null;
  managed: boolean;
  pinned: string | null;
}

export interface ReportRecord {
  id: string;
  sentMs: number;
  endpoint: string;
  outcome: "sent" | "failed";
  trigger: "schedule" | "you";
  status: number | null;
  error: string | null;
  bytes: number;
  tookMs: number;
  /** Header names; their values are never kept. */
  headers: string[];
  names: boolean;
  /** The body exactly as it was sent. */
  payload: unknown;
}

/** The last report's outcome without its body; the history has the bodies. */
export type LastReport = Pick<ReportRecord, "sentMs" | "outcome" | "trigger" | "status" | "error">;

export interface ReportingStatus {
  on: boolean;
  available: boolean;
  reason: string | null;
  endpoint: string | null;
  minutes: number | null;
  names: boolean;
  headers: string[];
  source: string | null;
  last: LastReport | null;
  nextMs: number | null;
  instance: string;
}

export type BundleGroup = "dockerCli" | "scanners" | "databases" | "kubernetes" | "cosign" | "helpers" | "templates";
export type BundleKind = "tool" | "binary" | "scanner" | "database" | "image";

export interface BundlePlaced {
  id: string;
  name: string;
  version: string;
  kind: BundleKind;
  /** `refused`: the engine loaded something other than the bundle's image, and Quayside removed it. */
  outcome: "installed" | "kept" | "loaded" | "waiting" | "refused";
  note: string | null;
}

export interface InstalledBundle {
  file: string;
  installedMs: number;
  createdMs: number;
  quayside: string;
  items: BundlePlaced[];
}

export interface OrgStatus {
  managed: boolean;
  allowlist: Allowlist;
  signed: SignedStatus | null;
  verified: Verified[];
  cosign: CosignStatus;
  reporting: ReportingStatus;
  /** `tools.mirror`, masked as View Policy masks it. */
  mirror: string | null;
  /** `bundles.publicKey`, the key offline bundles must be signed with, by its fingerprint. */
  bundleKey: string | null;
  bundle: InstalledBundle | null;
  /** The scanners that scan with a bundle's databases instead of updating their own. */
  offlineDatabases: string[];
}

export interface ImageCheck {
  reference: string;
  allowed: boolean;
  refusal: Refusal | null;
  origin: string | null;
  needsSignature: boolean;
}

export interface Planned {
  id: string;
  kind: BundleKind;
  group: BundleGroup;
  name: string;
  version: string;
  source: string;
  pinned: string | null;
  blocked: string | null;
}

export interface PlanGroup {
  id: BundleGroup;
  title: string;
  summary: string;
  items: Planned[];
  available: boolean;
  reason: string | null;
  chosen: boolean;
}

export interface BundlePlan {
  os: string;
  arch: string;
  groups: PlanGroup[];
  mirror: string | null;
}

export interface BundleItem {
  id: string;
  kind: BundleKind;
  group: BundleGroup;
  name: string;
  version: string;
  source: string;
  file: string;
  sha256: string;
  size: number;
  /** An image's manifest digest, which installing checks what the engine loads against. */
  digest?: string;
  /** An image's config digest. */
  config?: string;
  /** The index an image's manifest was picked from. */
  index?: string;
}

export interface BundleManifest {
  format: number;
  createdMs: number;
  quayside: string;
  os: string;
  arch: string;
  items: BundleItem[];
}

/** Whether a bundle is signed: with the key the policy names (`verified`), with some other key (`signed`), or not. */
export type BundleSignature = { state: "verified"; fingerprint: string } | { state: "signed"; fingerprint: string } | { state: "unsigned" };

export interface BundleView {
  path: string;
  bytes: number;
  manifest: BundleManifest;
  destinations: string[];
  signature: BundleSignature;
}

export interface BundleProgress {
  item: string;
  name: string;
  index: number;
  total: number;
  phase: "fetching" | "writing" | "checking" | "installing" | "done" | "skipped";
  note: string | null;
}

export interface BundleCreated {
  path: string;
  bytes: number;
  manifest: BundleManifest;
  skipped: [string, string][];
  /** The fingerprint of the key that signed it. */
  signedWith: string | null;
}

/** Sent when a report goes, or fails to. */
export const REPORT_EVENT = "org-report";

const progress = (onProgress: (p: BundleProgress) => void) => {
  const channel = new Channel<BundleProgress>();
  channel.onmessage = onProgress;
  return channel;
};

export const orgApi = {
  status: () => call<OrgStatus>("org_status"),
  allowlist: () => call<OrgStatus>("org_status").then((s) => s.allowlist),
  checkImage: (engine: EngineKind | null, reference: string) => call<ImageCheck>("org_check_image", { engine, reference }),
  reports: () => call<ReportRecord[]>("org_reports"),
  sendReport: () => call<ReportRecord>("org_report_send"),
  previewReport: () => call<unknown>("org_report_preview"),
  exportTemplates: (folder: string) => call<string[]>("org_templates_export", { folder }),
  bundlePlan: (engine: EngineKind | null) => call<BundlePlan>("bundle_plan", { engine, os: null, arch: null }),
  createBundle: (groups: BundleGroup[], path: string, signKey: string | null, jobId: string, onProgress: (p: BundleProgress) => void) =>
    call<BundleCreated>("bundle_create", { choices: { groups, os: null, arch: null, signKey }, path, jobId, onProgress: progress(onProgress) }),
  inspectBundle: (path: string) => call<BundleView>("bundle_inspect", { path }),
  installBundle: (engine: EngineKind | null, path: string, jobId: string, onProgress: (p: BundleProgress) => void) =>
    call<InstalledBundle>("bundle_install", { engine, path, jobId, onProgress: progress(onProgress) }),
  loadImages: (engine: EngineKind) => call<InstalledBundle>("bundle_load_images", { engine }),
  releaseDatabases: () => call<null>("bundle_release_databases"),
};

export const ORG_KEY = ["org"];

const STATUS = { queryKey: ORG_KEY, queryFn: () => orgApi.status(), staleTime: 60_000, refetchOnWindowFocus: false } as const;
const listening = new WeakSet<QueryClient>();

/** Reads the status again when the policy, Labs or a report changes: one set of listeners for the app. */
function useOrgEvents() {
  const client = useQueryClient();
  useEffect(() => {
    if (listening.has(client)) return;
    listening.add(client);
    const again = () => void client.invalidateQueries({ queryKey: ORG_KEY });
    for (const event of [POLICY_EVENT, REPORT_EVENT, FEATURES_EVENT]) bindListener(listen(event, again), event);
  }, [client]);
}

/** Everything Settings > Organization shows. Read when it opens and when the policy, Labs or a report changes; no polling. */
export function useOrg() {
  useOrgEvents();
  return useQuery(STATUS);
}

/** The registry lists in effect, for Explore and the Pull and Run dialogs to check against as you type. */
export function useAllowlist(): Allowlist | null {
  useOrgEvents();
  const { data } = useQuery(STATUS);
  return data?.allowlist ?? null;
}

/** Why the lists refuse `reference` on the engine in use, or null; `whole` asks about a registry host. */
export function useRefusal(reference: string | null, whole = false): Refusal | null {
  const allow = useAllowlist();
  const engine = useActiveKindOrNull();
  if (!reference) return null;
  return whole ? registryRefusal(allow, engine, reference) : checkReference(allow, engine, reference);
}

/** "every 2 hours", "every hour"; with `start`, the form that opens a sentence or stands alone: "Every 2 hours". */
export function intervalText(minutes: number, start = false): string {
  if (minutes % 60 === 0 && minutes >= 120) {
    const count = { count: minutes / 60 };
    return start ? t("org.intervalText.hoursStart", { one: "Every {{count}} hour", other: "Every {{count}} hours" }, count) : t("org.intervalText.hours", { one: "every {{count}} hour", other: "every {{count}} hours" }, count);
  }
  if (minutes === 60) return start ? t("org.intervalText.hourStart", "Every hour") : t("org.intervalText.hour", "every hour");
  return start
    ? t("org.intervalText.minutesStart", { one: "Every {{count}} minute", other: "Every {{count}} minutes" }, { count: minutes })
    : t("org.intervalText.minutes", { one: "every {{count}} minute", other: "every {{count}} minutes" }, { count: minutes });
}
