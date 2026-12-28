/**
 * Image updates (src-tauri/src/layers/updates): whether a newer image is published for each image's
 * tag, what taking it changes, who signed it, and taking it or rolling it back. Checks are read
 * from Quayside's own records until someone asks again, so opening a page never contacts a registry.
 */
import { Channel } from "@tauri-apps/api/core";
import { useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { useCallback, useSyncExternalStore } from "react";
import { CircleArrowUp, CircleCheck, CircleDashed, CircleSlash, LoaderCircle, ShieldCheck, ShieldEllipsis, ShieldOff, ShieldQuestionMark, ShieldX } from "lucide-react";
import type { LampSpec } from "../components/status";
import { useActivity, type ToastContent } from "./activity";
import { call, type EngineErrorPayload, type EngineKind, type PackageChange, type PullProgress } from "./api";
import { formatDateTime, formatRelative, pluralize } from "./format";
import { useActiveKind } from "./engine";
import { publishedText, readUpdates, updatesKey, type AppliedUpdate, type ImageUpdates, type UpdateCheck } from "./imageUpdateResults";
import { savePoints } from "./savepoints";
import { useUi } from "./ui";

// ───────────── What the backend sends ─────────────

export * from "./imageUpdateResults";

export type CheckEvent = { kind: "started"; total: number } | { kind: "checked"; checks: UpdateCheck[]; done: number; total: number };

export interface CheckSummary {
  checked: number;
  available: number;
  problems: number;
  cached: number;
  elapsedMs: number;
}

export interface UpdateSide {
  digest: string;
  platformDigest: string | null;
  platform: string | null;
  created: string | null;
  size: number | null;
  layers: number;
  signed: boolean;
  localOnly: boolean;
}

export interface ConfigChange {
  section: "settings" | "ports" | "volumes" | "env" | "labels";
  key: string;
  before: string | null;
  after: string | null;
}

export interface PackageChanges {
  added: number;
  removed: number;
  changed: number;
  unchanged: number;
  changes: PackageChange[];
  truncated: boolean;
  currentFromHere: boolean;
}

export type Severity = "critical" | "high" | "medium" | "low" | "unknown";
export type SeverityCounts = Record<Severity, number>;

export interface Finding {
  id: string;
  severity: Severity;
  package: string;
  version: string;
}

export interface VulnerabilityChanges {
  fixed: SeverityCounts;
  new: SeverityCounts;
  fixedTop: Finding[];
  newTop: Finding[];
  scanner: "trivy" | "grype";
}

export interface UsedBy {
  id: string;
  name: string;
  running: boolean;
  app: string | null;
  service: string | null;
}

export interface UpdatePreview {
  reference: string;
  imageId: string;
  current: UpdateSide;
  latest: UpdateSide;
  published: string | null;
  samePlatform: boolean;
  layers: { shared: number; changed: number; added: number; removed: number; downloadBytes: number };
  config: ConfigChange[];
  packages: PackageChanges | null;
  packagesNote: string | null;
  vulnerabilities: VulnerabilityChanges | null;
  vulnerabilitiesNote: string | null;
  containers: UsedBy[];
}

export type PreviewEvent =
  | { part: "status"; message: string }
  | { part: "overview"; preview: UpdatePreview }
  | { part: "packages"; packages: PackageChanges | null; note: string | null }
  | { part: "vulnerabilities"; vulnerabilities: VulnerabilityChanges | null; note: string | null };

export type Expected = { kind: "keyless"; identity: string; issuer: string } | { kind: "key"; key: string; skipLog?: boolean; signatures?: string | null };

export type Verdict = "verified" | "signed" | "unsigned" | "failed" | "notation" | "notChecked";

export interface Signer {
  identity: string | null;
  issuer: string | null;
  signedAt: string | null;
  log: string | null;
  logIndex: number | null;
  logUrl: string | null;
  sourceRepository: string | null;
  sourceCommit: string | null;
  sourceRef: string | null;
  run: string | null;
  key: boolean;
}

export interface Provenance {
  predicateType: string;
  builder: string | null;
  sourceRepository: string | null;
  commit: string | null;
  built: string | null;
  verified: boolean;
}

export interface Attached {
  kind: "sbom" | "provenance" | "vex" | "signature" | "other";
  predicateType: string | null;
  signed: boolean;
}

export interface TrustReport {
  reference: string;
  digest: string;
  verdict: Verdict;
  summary: string;
  reason: string | null;
  publisher: { name: string; expected: Expected; chosen: boolean } | null;
  signers: Signer[];
  provenance: Provenance | null;
  attached: Attached[];
  signatures: number;
  checkedMs: number;
}

export interface CosignStatus {
  path: string | null;
  managed: boolean;
  pinned: string | null;
}

export type UpdateEvent = { kind: "line"; text: string } | { kind: "pull"; progress: PullProgress };

export interface UpdateOutcome {
  reference: string;
  digest: string;
  imageId: string;
  previousId: string;
  keptUntilMs: number | null;
  recreated: string[];
  failed: { name: string; message: string }[];
  /** The save points taken of the containers' volumes before they were replaced. */
  savePoint: string | null;
  /** The volumes a roll back put back as they were before the update. */
  restored: string[];
}

// ───────────── Commands ─────────────

export const imageUpdatesApi = {
  /** The latest results, from Quayside's own records. */
  cached: readUpdates,
  check: (engine: EngineKind, refs: string[] | null, force: boolean, jobId: string, onEvent: (e: CheckEvent) => void) => {
    const channel = new Channel<CheckEvent>();
    channel.onmessage = onEvent;
    return call<CheckSummary>("images_check_updates", { engine, refs, force, jobId, onEvent: channel });
  },
  preview: (engine: EngineKind, reference: string, latest: string | null, jobId: string, onEvent: (e: PreviewEvent) => void) => {
    const channel = new Channel<PreviewEvent>();
    channel.onmessage = onEvent;
    return call<UpdatePreview>("image_update_preview", { engine, reference, latest, jobId, onEvent: channel });
  },
  verify: (reference: string, digest: string, current: string | null, expected: Expected | null, jobId: string) =>
    call<TrustReport>("image_verify", { reference, digest, current, expected, jobId }),
  forgetSigner: (reference: string) => call<void>("image_signer_forget", { reference }),
  update: (engine: EngineKind, reference: string, digest: string | null, recreate: boolean, jobId: string, onProgress: (p: PullProgress) => void, onOutput: (line: string) => void) => {
    const channel = new Channel<UpdateEvent>();
    channel.onmessage = (e) => (e.kind === "pull" ? onProgress(e.progress) : onOutput(e.text));
    return call<UpdateOutcome>("image_update", { engine, reference, digest, recreate, jobId, onEvent: channel });
  },
  rollback: (engine: EngineKind, reference: string, restore: boolean, jobId: string, onProgress: (p: PullProgress) => void, onOutput: (line: string) => void) => {
    const channel = new Channel<UpdateEvent>();
    channel.onmessage = (e) => (e.kind === "pull" ? onProgress(e.progress) : onOutput(e.text));
    return call<UpdateOutcome>("image_rollback", { engine, reference, restore, jobId, onEvent: channel });
  },
  cosign: () => call<CosignStatus>("cosign_status"),
  installCosign: (jobId: string, onOutput: (line: string) => void) => {
    const channel = new Channel<string>();
    channel.onmessage = onOutput;
    return call<CosignStatus>("cosign_install", { jobId, onOutput: channel });
  },
  removeCosign: () => call<CosignStatus>("cosign_uninstall"),
};

// ───────────── Words and lamps ─────────────

/** What the Updates column shows: a lamp with its word, and the reason on hover. */
export function updateLamp(check: UpdateCheck | null, checking = false, now = Date.now()): { spec: LampSpec; detail: string | null; title: string } | null {
  if (checking && !check) return { spec: { tone: "idle", label: "Checking…", icon: LoaderCircle, spin: true }, detail: null, title: "Checking for an update" };
  if (!check) return null;
  switch (check.status) {
    case "upToDate":
      return { spec: { tone: "ok", label: "Up to date", icon: CircleCheck }, detail: null, title: `Up to date, checked ${formatRelative(check.checkedMs / 1000, now)}` };
    case "updateAvailable": {
      const published = publishedText(check.published, now);
      return { spec: { tone: "info", label: "Update available", icon: CircleArrowUp }, detail: published, title: published ? `A newer image was ${published}` : "A newer image is published under this tag" };
    }
    case "local":
      return { spec: { tone: "idle", label: "Built here", icon: CircleDashed }, detail: null, title: check.message ?? "Built on this computer" };
    default:
      return { spec: { tone: check.status === "needsSignIn" ? "warn" : "idle", label: "Can't check", icon: CircleSlash }, detail: null, title: check.message ?? "Quayside couldn't check this image" };
  }
}

/** The Trust panel's lamp for a verdict. */
export function trustLamp(report: TrustReport | null, checking: boolean): LampSpec {
  if (checking) return { tone: "idle", label: "Checking…", icon: LoaderCircle, spin: true };
  switch (report?.verdict) {
    case "verified":
      return { tone: "ok", label: "Verified", icon: ShieldCheck };
    case "signed":
      return { tone: "info", label: "Signed", icon: ShieldEllipsis };
    case "failed":
      return { tone: "danger", label: "Didn't verify", icon: ShieldX };
    case "unsigned":
      return { tone: "warn", label: "Not signed", icon: ShieldOff };
    case "notation":
      return { tone: "idle", label: "Notation", icon: ShieldQuestionMark };
    default:
      return { tone: "idle", label: "Not checked", icon: ShieldQuestionMark };
  }
}

/** Digests shown as the Updates tab stencils them: the algorithm, then the hex in groups of four. */
export function digestGroups(digest: string, length = 16): { algorithm: string; groups: string[] } {
  const [algorithm, hex = ""] = digest.includes(":") ? digest.split(":", 2) : ["sha256", digest];
  const shown = hex.slice(0, length);
  return { algorithm, groups: shown.match(/.{1,4}/g) ?? [shown] };
}

/** "+1.2 MB", "−300 KB" or "same size", from two sizes. */
export function sizeDelta(before: number | null, after: number | null, bytes: (n: number) => string): string | null {
  if (before == null || after == null) return null;
  const delta = after - before;
  if (delta === 0) return "same size";
  return `${delta > 0 ? "+" : "−"}${bytes(Math.abs(delta))}`;
}

// ───────────── Checking ─────────────

/** Folds a batch of results into the cached list, replacing each reference's earlier result. */
export function mergeChecks(updates: ImageUpdates | undefined, checks: UpdateCheck[]): ImageUpdates {
  const base = updates ?? { checks: [], checkedMs: null, undoable: [] };
  const fresh = new Set(checks.map((c) => c.reference));
  return { ...base, checks: [...base.checks.filter((c) => !fresh.has(c.reference)), ...checks].sort((a, b) => a.reference.localeCompare(b.reference)) };
}

export interface CheckProgress {
  engine: EngineKind;
  done: number;
  total: number;
  /** References being checked right now, or null for every image. */
  refs: string[] | null;
}

// One check runs at a time, whoever started it (the Images page, Settings or the schedule), and
// every page sees its progress.
let running: CheckProgress | null = null;
const listeners = new Set<() => void>();
function publish(next: CheckProgress | null) {
  running = next;
  for (const notify of listeners) notify();
}
function subscribe(notify: () => void) {
  listeners.add(notify);
  return () => void listeners.delete(notify);
}

/** The check running now, if any. */
export function useCheckProgress(): CheckProgress | null {
  return useSyncExternalStore(subscribe, () => running, () => null);
}

/** One line for the Activity panel about a result worth reading: an update, or a tag that couldn't be checked. */
export function checkLine(c: UpdateCheck): string | null {
  if (c.status === "updateAvailable") return `${c.reference}: update available${c.published ? `, ${publishedText(c.published)}` : ""}`;
  if (c.status === "notFound" || c.status === "needsSignIn" || c.status === "error") return `${c.reference}: can't check. ${c.message ?? ""}`.trim();
  return null;
}

/**
 * Checks `refs` (or every tagged image), streaming results into the cached list so the Images page
 * fills in as answers come. Null when a check is already running.
 */
export async function runCheck(
  engine: EngineKind,
  queryClient: QueryClient,
  refs: string[] | null = null,
  force = false,
  jobId: string = crypto.randomUUID(),
  onOutput?: (line: string) => void,
): Promise<CheckSummary | null> {
  if (running) return null;
  publish({ engine, done: 0, total: refs?.length ?? 0, refs });
  try {
    const summary = await imageUpdatesApi.check(engine, refs, force, jobId, (event) => {
      if (event.kind === "started") {
        publish({ engine, done: 0, total: event.total, refs });
        onOutput?.(`Checking ${pluralize(event.total, "tag")}…`);
      } else {
        publish({ engine, done: event.done, total: event.total, refs });
        queryClient.setQueryData<ImageUpdates>(updatesKey(engine), (old) => mergeChecks(old, event.checks));
        for (const line of event.checks.map(checkLine)) if (line) onOutput?.(line);
      }
    });
    onOutput?.(summaryText(summary));
    return summary;
  } finally {
    publish(null);
    // Fetched even with no page showing them, so insights hear about the new results.
    void queryClient.fetchQuery({ queryKey: updatesKey(engine), queryFn: () => imageUpdatesApi.cached(engine), staleTime: 0 }).catch(() => undefined);
  }
}

/** "3 of 40 images can be updated, checked in 4.2 s." */
export function summaryText(s: CheckSummary): string {
  const took = `in ${(s.elapsedMs / 1000).toFixed(1)} s`;
  const problems = s.problems ? ` ${pluralize(s.problems, "tag")} couldn't be checked.` : "";
  return s.available
    ? `${s.available} of ${pluralize(s.checked, "tag")} can be updated, checked ${took}.${problems}`
    : `${s.checked === 1 ? "The tag is" : `All ${pluralize(s.checked, "tag")} are`} up to date, checked ${took}.${problems}`;
}

/** The toast after a check you started: what to update, or that nothing needs it. */
export function summaryToast(s: CheckSummary): ToastContent {
  if (s.available) {
    return {
      tone: "info",
      title: s.available === 1 ? "An image can be updated" : `${s.available} images can be updated`,
      description: s.problems ? `${pluralize(s.problems, "tag")} couldn't be checked.` : undefined,
      action: { label: "View Updates", href: "/images?show=updates" },
    };
  }
  return { tone: s.problems ? "warn" : "ok", title: s.problems ? `${pluralize(s.problems, "tag")} couldn't be checked` : "Every image is up to date", description: s.problems ? "The Updates column says why." : undefined };
}

/**
 * Starts checks for the active engine as an Activity job; `progress` is the running check,
 * whoever started it. `announce` toasts the summary; a check for one tag doesn't need one.
 */
export function useUpdateCheck() {
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const progress = useCheckProgress();
  const { transferTask } = useActivity();
  const check = useCallback(
    (refs: string[] | null = null, force = false, announce = refs === null) => {
      if (running) return Promise.resolve(null);
      const title = refs?.length === 1 ? `Check ${refs[0]} for an update` : "Check images for updates";
      return transferTask(engine, title, (jobId, _progress, onOutput) => runCheck(engine, queryClient, refs, force, jobId, onOutput), (s) => (announce && s ? summaryToast(s) : null), "task");
    },
    [engine, queryClient, transferTask],
  );
  return { check, progress: progress?.engine === engine ? progress : null, checking: progress?.engine === engine };
}

// ───────────── Previewing ─────────────

interface PreviewProgress {
  status: string | null;
  preview: UpdatePreview | null;
  packagesDone: boolean;
  vulnerabilitiesDone: boolean;
}

/** Folds one streamed part of a preview into what's shown so far. */
export function foldPreview(old: PreviewProgress | undefined, e: PreviewEvent): PreviewProgress {
  const base = old ?? { status: null, preview: null, packagesDone: false, vulnerabilitiesDone: false };
  switch (e.part) {
    case "status":
      return { ...base, status: e.message };
    case "overview":
      return { ...base, preview: e.preview };
    case "packages":
      return { ...base, packagesDone: true, preview: base.preview && { ...base.preview, packages: e.packages, packagesNote: e.note } };
    case "vulnerabilities":
      return { ...base, vulnerabilitiesDone: true, preview: base.preview && { ...base.preview, vulnerabilities: e.vulnerabilities, vulnerabilitiesNote: e.note } };
  }
}

/**
 * What taking `latest` changes, read once per digest and kept for the session. It keeps going if
 * you leave the tab, so coming back shows the answer rather than starting over.
 */
export function useUpdatePreview(reference: string, latest: string | null) {
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const key = [engine, "updatePreview", reference, latest] as const;
  const partialKey = [engine, "updatePreview", reference, latest, "partial"] as const;
  const query = useQuery({
    queryKey: key,
    enabled: !!latest,
    staleTime: Infinity,
    gcTime: 30 * 60_000,
    retry: false,
    queryFn: async () => {
      queryClient.removeQueries({ queryKey: partialKey, exact: true });
      const result = await imageUpdatesApi.preview(engine, reference, latest, crypto.randomUUID(), (e) => queryClient.setQueryData<PreviewProgress>(partialKey, (old) => foldPreview(old, e)));
      // The preview noted what it learned for insights.
      void queryClient.invalidateQueries({ queryKey: updatesKey(engine) });
      return result;
    },
  });
  const partial = useQuery<PreviewProgress | null>({ queryKey: partialKey, queryFn: () => queryClient.getQueryData<PreviewProgress>(partialKey) ?? null, enabled: false, staleTime: Infinity });
  const done = query.isSuccess;
  return {
    data: query.data ?? partial.data?.preview ?? null,
    status: partial.data?.status ?? null,
    done,
    packagesDone: done || !!partial.data?.packagesDone,
    vulnerabilitiesDone: done || !!partial.data?.vulnerabilitiesDone,
    error: (query.error as EngineErrorPayload | null) ?? null,
    refetch: query.refetch,
  };
}

// ───────────── Trust ─────────────

/** Who signed `reference` at `digest`, checked once per digest and kept for the session. */
export function useTrust(reference: string, digest: string | null, current: string | null) {
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  return useQuery<TrustReport, EngineErrorPayload>({
    queryKey: ["imageTrust", reference, digest],
    enabled: !!digest,
    staleTime: Infinity,
    gcTime: 60 * 60_000,
    retry: false,
    queryFn: async () => {
      const report = await imageUpdatesApi.verify(reference, digest!, current, null, crypto.randomUUID());
      void queryClient.invalidateQueries({ queryKey: updatesKey(engine) });
      return report;
    },
  });
}

/** cosign as Quayside finds it, and Get cosign: the pinned release, checked against its checksum. */
export function useCosign() {
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { transferTask, jobs } = useActivity();
  const { confirm } = useUi();
  const status = useQuery({ queryKey: ["cosign"], queryFn: imageUpdatesApi.cosign, staleTime: Infinity });
  const installing = jobs.some((j) => j.title === "Get cosign" && j.status === "running");
  const install = async (): Promise<boolean> => {
    const ok = await confirm({
      title: "Get cosign?",
      body: `Quayside downloads cosign ${status.data?.pinned ?? ""}, the Sigstore project's signing tool, from its official GitHub release into Quayside's own folder, and checks it against the published checksum. Nothing is installed system-wide, and you can remove it in Settings > Images.`,
      confirmLabel: "Download cosign",
      tone: "primary",
    });
    if (!ok) return false;
    const result = await transferTask(engine, "Get cosign", (jobId, _progress, onOutput) => imageUpdatesApi.installCosign(jobId, onOutput), () => ({ tone: "ok", title: "cosign is ready" }), "task");
    void queryClient.invalidateQueries({ queryKey: ["cosign"] });
    return result !== null;
  };
  const remove = async () => {
    await imageUpdatesApi.removeCosign();
    void queryClient.invalidateQueries({ queryKey: ["cosign"] });
  };
  return { data: status.data, isPending: status.isPending, install, remove, installing };
}

// ───────────── Updating and rolling back ─────────────

/** "web, worker and 2 more". */
export function nameList(names: string[], max = 3): string {
  if (names.length <= max) return names.length > 1 ? `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}` : (names[0] ?? "");
  return `${names.slice(0, max).join(", ")} and ${names.length - max} more`;
}

/** What to say once an update or roll back finished. */
export function outcomeToast(o: UpdateOutcome, rolledBack: boolean): ToastContent {
  const href = `/images/${encodeURIComponent(o.reference)}?tab=updates`;
  if (o.failed.length) {
    return {
      tone: "warn",
      title: `${rolledBack ? "Rolled back" : "Updated"} ${o.reference}, but ${pluralize(o.failed.length, "container")} wasn't recreated`,
      description: o.failed.map((f) => `${f.name}: ${f.message}`).join("\n"),
      action: { label: "View", href },
    };
  }
  const recreated = o.recreated.length ? `Recreated ${nameList(o.recreated)}. ` : "";
  const kept = !rolledBack && o.keptUntilMs ? `The previous image is kept until ${formatDateTime(o.keptUntilMs / 1000)} in case you roll back.` : "";
  const restored = o.restored.length ? `${nameList(o.restored)} ${o.restored.length === 1 ? "has" : "have"} the data from before the update again.` : "";
  return {
    tone: "ok",
    title: `${rolledBack ? "Rolled back" : "Updated"} ${o.reference}`,
    description: `${recreated}${kept}${restored}`.trim() || undefined,
    action: { label: "View", href },
  };
}

const updateTitle = (reference: string) => `Update ${reference}`;
const rollBackTitle = (reference: string) => `Roll back ${reference}`;

/** Update and Roll Back as Activity jobs, asking first whenever containers are recreated. */
export function useUpdateActions() {
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { transferTask, jobs } = useActivity();
  const { confirm } = useUi();
  const busy = jobs.filter((j) => j.engine === engine && j.status === "running" && (j.title.startsWith("Update ") || j.title.startsWith("Roll back ")));
  /** The reference an update or roll back is running for, if any. */
  const pending = busy.map((j) => j.title.replace(/^(Update|Roll back) /, ""))[0] ?? null;
  const refresh = () => {
    void queryClient.invalidateQueries({ queryKey: updatesKey(engine) });
    void queryClient.invalidateQueries({ queryKey: [engine, "updatePreview"] });
  };

  const update = async (reference: string, digest: string | null, recreate: boolean, containers: string[]) => {
    if (recreate && containers.length) {
      // Read only when asking, so the pages that offer updates don't read it for nothing.
      const settings = await queryClient.fetchQuery({ queryKey: ["savepoint-settings"], queryFn: savePoints.settings, staleTime: 60_000 }).catch(() => null);
      const saves = settings?.automatic !== false ? " Before each one goes, Quayside takes a save point of the volumes it mounts, so a roll back can put the data back too." : "";
      const ok = await confirm({
        title: `Update ${reference} and recreate ${pluralize(containers.length, "container")}?`,
        body: `Quayside pulls the new image, then replaces ${nameList(containers)} with new containers on it, keeping their settings, networks and volumes. Anything they wrote outside a volume is lost.${saves} The previous image is kept for 7 days so you can roll back.`,
        confirmLabel: "Update and Recreate",
        tone: "primary",
      });
      if (!ok) return null;
    }
    const outcome = await transferTask(engine, updateTitle(reference), (jobId, onProgress, onOutput) => imageUpdatesApi.update(engine, reference, digest, recreate, jobId, onProgress, onOutput), (o) => outcomeToast(o, false));
    refresh();
    if (outcome?.savePoint) void queryClient.invalidateQueries({ queryKey: [engine, "savepoints"] });
    return outcome;
  };

  /** Rolls back once Roll Back's dialog has asked; `restore` puts the data back from the update's save points too. */
  const rollBack = async (applied: AppliedUpdate, restore: boolean) => {
    const outcome = await transferTask(
      engine,
      rollBackTitle(applied.reference),
      (jobId, onProgress, onOutput) => imageUpdatesApi.rollback(engine, applied.reference, restore, jobId, onProgress, onOutput),
      (o) => outcomeToast(o, true),
    );
    refresh();
    if (restore) void queryClient.invalidateQueries({ queryKey: [engine, "savepoints"] });
    return outcome;
  };

  return { update, rollBack, pending };
}