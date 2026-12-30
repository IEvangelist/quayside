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
import type { ConfirmItem } from "../components/ui";
import { useActivity, type ToastContent } from "./activity";
import { call, type EngineErrorPayload, type EngineKind, type PackageChange, type PullProgress } from "./api";
import { formatDateTime, formatRelative } from "./format";
import { useActiveKind } from "./engine";
import { t, useT } from "./i18n";
import { publishedText, readUpdates, seconds, updatesKey, type AppliedUpdate, type ImageUpdates, type UpdateCheck } from "./imageUpdateResults";
import { formatList } from "./lists";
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

/** A setting a container recreated on its own doesn't get (`Omitted` in src-tauri/src/engine/ops/created.rs). */
export interface LeftOut {
  /** `restartLimit`, `mount`, `vmFolders`, `publishAll`, `address`, `pidHost`, `groups`, `links`, `userns` or `tuning`. */
  key: string;
  /** What it was: a count, a path, an address, a mode, or names and flags joined with ", ". */
  value: string;
  /** A mount's type, or the network an address is on. */
  detail: string | null;
}

export interface UsedBy {
  id: string;
  name: string;
  running: boolean;
  app: string | null;
  service: string | null;
  /** How Update and Recreate replaces it: through its app's Apply Changes, on its own, or not at all. */
  recreation: "app" | "alone" | "refused";
  /** What the new container doesn't get, when it's recreated on its own. */
  leftOut: LeftOut[];
  /** Why it isn't recreated. */
  problem: string | null;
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
  if (checking && !check) {
    return {
      spec: { tone: "idle", label: t("imageUpdates.updateLamp.checking", "Checking…"), icon: LoaderCircle, spin: true },
      detail: null,
      title: t("imageUpdates.updateLamp.checkingTitle", "Checking for an update"),
    };
  }
  if (!check) return null;
  switch (check.status) {
    case "upToDate":
      return {
        spec: { tone: "ok", label: t("imageUpdates.updateLamp.upToDate", "Up to date"), icon: CircleCheck },
        detail: null,
        title: t("imageUpdates.updateLamp.upToDateTitle", "Up to date, checked {{when}}", { when: formatRelative(check.checkedMs / 1000, now) }),
      };
    case "updateAvailable": {
      const published = publishedText(check.published, now);
      const at = seconds(check.published);
      return {
        spec: { tone: "info", label: t("imageUpdates.updateLamp.available", "Update available"), icon: CircleArrowUp },
        detail: published,
        title:
          at != null
            ? t("imageUpdates.updateLamp.availablePublished", "A newer image was published {{when}}", { when: formatRelative(at, now) })
            : t("imageUpdates.updateLamp.availableTitle", "A newer image is published under this tag"),
      };
    }
    case "local":
      return { spec: { tone: "idle", label: t("imageUpdates.updateLamp.local", "Built here"), icon: CircleDashed }, detail: null, title: check.message ?? t("imageUpdates.updateLamp.localTitle", "Built on this computer") };
    default:
      return {
        spec: { tone: check.status === "needsSignIn" ? "warn" : "idle", label: t("imageUpdates.updateLamp.cantCheck", "Can't check"), icon: CircleSlash },
        detail: null,
        title: check.message ?? t("imageUpdates.updateLamp.cantCheckTitle", "Quayside couldn't check this image"),
      };
  }
}

/** The Trust panel's lamp for a verdict. */
export function trustLamp(report: TrustReport | null, checking: boolean): LampSpec {
  if (checking) return { tone: "idle", label: t("imageUpdates.trustLamp.checking", "Checking…"), icon: LoaderCircle, spin: true };
  switch (report?.verdict) {
    case "verified":
      return { tone: "ok", label: t("imageUpdates.trustLamp.verified", "Verified"), icon: ShieldCheck };
    case "signed":
      return { tone: "info", label: t("imageUpdates.trustLamp.signed", "Signed"), icon: ShieldEllipsis };
    case "failed":
      return { tone: "danger", label: t("imageUpdates.trustLamp.failed", "Didn't verify"), icon: ShieldX };
    case "unsigned":
      return { tone: "warn", label: t("imageUpdates.trustLamp.unsigned", "Not signed"), icon: ShieldOff };
    case "notation":
      // i18n-ignore: product name, the Notary Project's signing tool
      return { tone: "idle", label: "Notation", icon: ShieldQuestionMark };
    default:
      return { tone: "idle", label: t("imageUpdates.trustLamp.notChecked", "Not checked"), icon: ShieldQuestionMark };
  }
}

/**
 * What a trust report's summary adds to its lamp: nothing for an unsigned image, whose lamp says
 * so already. Decided by the verdict, since the summary is the backend's English and the lamp's
 * label is in the window's language.
 */
export function trustSummary(report: Pick<TrustReport, "verdict" | "summary">): string | null {
  return report.verdict === "unsigned" ? null : report.summary;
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
  if (delta === 0) return t("imageUpdates.sizeDelta.same", "same size");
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
  if (c.status === "updateAvailable") {
    const at = seconds(c.published);
    return at != null
      ? t("imageUpdates.checkLine.availablePublished", "{{reference}}: update available, published {{when}}", { reference: c.reference, when: formatRelative(at) })
      : t("imageUpdates.checkLine.available", "{{reference}}: update available", { reference: c.reference });
  }
  if (c.status === "notFound" || c.status === "needsSignIn" || c.status === "error") {
    return t("imageUpdates.checkLine.cantCheck", "{{reference}}: can't check. {{message}}", { reference: c.reference, message: c.message ?? "" }).trim();
  }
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
        onOutput?.(t("imageUpdates.runCheck.checking", { one: "Checking {{count}} tag…", other: "Checking {{count}} tags…" }, { count: event.total }));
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
  const took = (s.elapsedMs / 1000).toFixed(1);
  const problems = s.problems ? ` ${t("imageUpdates.summaryText.problems", { one: "{{count}} tag couldn't be checked.", other: "{{count}} tags couldn't be checked." }, { count: s.problems })}` : "";
  const checked = s.available
    ? t(
        "imageUpdates.summaryText.available",
        { one: "{{available}} of {{count}} tag can be updated, checked in {{seconds}} s.", other: "{{available}} of {{count}} tags can be updated, checked in {{seconds}} s." },
        { count: s.checked, available: s.available, seconds: took },
      )
    : t("imageUpdates.summaryText.upToDate", { "=1": "The tag is up to date, checked in {{seconds}} s.", other: "All {{count}} tags are up to date, checked in {{seconds}} s." }, { count: s.checked, seconds: took });
  return `${checked}${problems}`;
}

/** The toast after a check you started: what to update, or that nothing needs it. */
export function summaryToast(s: CheckSummary): ToastContent {
  if (s.available) {
    return {
      tone: "info",
      title: t("imageUpdates.summaryToast.available", { "=1": "An image can be updated", other: "{{count}} images can be updated" }, { count: s.available }),
      description: s.problems ? t("imageUpdates.summaryText.problems", { one: "{{count}} tag couldn't be checked.", other: "{{count}} tags couldn't be checked." }, { count: s.problems }) : undefined,
      action: { label: t("imageUpdates.summaryToast.view", "View Updates"), href: "/images?show=updates" },
    };
  }
  return {
    tone: s.problems ? "warn" : "ok",
    title: s.problems
      ? t("imageUpdates.summaryToast.problems", { one: "{{count}} tag couldn't be checked", other: "{{count}} tags couldn't be checked" }, { count: s.problems })
      : t("imageUpdates.summaryToast.upToDate", "Every image is up to date"),
    description: s.problems ? t("imageUpdates.summaryToast.problemsHint", "The Updates column says why.") : undefined,
  };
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
      const title = refs?.length === 1 ? t("imageUpdates.checkJob.reference", "Check {{reference}} for an update", { reference: refs[0] }) : t("imageUpdates.checkJob.all", "Check images for updates");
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

/** Get cosign's job title in each language the window has shown. */
const cosignTitles = new Set<string>();

/** cosign as Quayside finds it, and Get cosign: the pinned release, checked against its checksum. */
export function useCosign() {
  const t = useT();
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { transferTask, jobs } = useActivity();
  const { confirm } = useUi();
  const status = useQuery({ queryKey: ["cosign"], queryFn: imageUpdatesApi.cosign, staleTime: Infinity });
  // The job is found by its title, in any language the window has shown.
  const title = t("imageUpdates.getCosign.job", "Get cosign");
  cosignTitles.add(title);
  const installing = jobs.some((j) => cosignTitles.has(j.title) && j.status === "running");
  const install = async (): Promise<boolean> => {
    const ok = await confirm({
      title: t("imageUpdates.getCosign.confirmTitle", "Get cosign?"),
      body: t(
        "imageUpdates.getCosign.confirmBody",
        "Quayside downloads cosign {{version}}, the Sigstore project's signing tool, from its official GitHub release into Quayside's own folder, and checks it against the published checksum. Nothing is installed system-wide, and you can remove it in Settings > Images.",
        { version: status.data?.pinned ?? "" },
      ),
      confirmLabel: t("imageUpdates.getCosign.confirmAction", "Download cosign"),
      tone: "primary",
    });
    if (!ok) return false;
    const result = await transferTask(engine, title, (jobId, _progress, onOutput) => imageUpdatesApi.installCosign(jobId, onOutput), () => ({ tone: "ok", title: t("imageUpdates.getCosign.ready", "cosign is ready") }), "task");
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
  if (names.length <= max) {
    return names.length > 1 ? t("imageUpdates.nameList.and", "{{names}} and {{last}}", { names: names.slice(0, -1).join(", "), last: names[names.length - 1] }) : (names[0] ?? "");
  }
  return t("imageUpdates.nameList.more", "{{names}} and {{count}} more", { names: names.slice(0, max).join(", "), count: names.length - max });
}

/** One setting a recreated container doesn't get: what it is, and the flag that sets it where one does. */
export function leftOutSetting(o: LeftOut): { text: string; flag: string | null } {
  switch (o.key) {
    case "restartLimit":
      return { text: t("imageUpdates.leftOut.restartLimit", { one: "the limit of {{count}} restart", other: "the limit of {{count}} restarts" }, { count: Number(o.value) }), flag: null };
    case "mount":
      return { text: t("imageUpdates.leftOut.mount", "the {{kind}} mount at {{target}}", { kind: o.detail ?? "", target: o.value }), flag: null };
    case "vmFolders":
      return { text: t("imageUpdates.leftOut.vmFolders", "folders from WSL Containers' VM"), flag: null };
    case "publishAll":
      return { text: t("imageUpdates.leftOut.publishAll", "every port the image exposes, on a random host port"), flag: "--publish-all" };
    case "address":
      return { text: t("imageUpdates.leftOut.address", "the fixed address {{address}} on {{network}}", { address: o.value, network: o.detail ?? "" }), flag: null };
    case "pidHost":
      return { text: t("imageUpdates.leftOut.pidHost", "the host's processes"), flag: "--pid host" };
    case "groups":
      return { text: t("imageUpdates.leftOut.groups", "the extra groups {{groups}}", { groups: o.value }), flag: "--group-add" };
    case "links":
      return { text: t("imageUpdates.leftOut.links", "links to {{containers}}", { containers: o.value }), flag: "--link" };
    case "userns":
      return { text: t("imageUpdates.leftOut.userns", "the user namespace mode {{mode}}", { mode: o.value }), flag: "--userns" };
    case "tuning":
      return { text: t("imageUpdates.leftOut.tuning", "resource settings"), flag: o.value };
    default:
      // A key this window doesn't know yet, as the backend named it.
      return { text: o.key, flag: o.value || null };
  }
}

/** One setting a recreated container doesn't get, as a phrase for a list: "the host's processes (--pid host)". */
function leftOutPhrase(o: LeftOut): string {
  const { text, flag } = leftOutSetting(o);
  return flag ? t("imageUpdates.leftOut.withFlag", "{{setting}} ({{flag}})", { setting: text, flag }) : text;
}

/** "Leaves out the limit of 5 restarts and the host's processes (--pid host)". */
export function leftOutText(list: LeftOut[]): string {
  return t("imageUpdates.leftOut.sentence", "Leaves out {{settings}}", { settings: formatList(list.map(leftOutPhrase)) });
}

/** What to say once an update or roll back finished. */
export function outcomeToast(o: UpdateOutcome, rolledBack: boolean): ToastContent {
  const href = `/images/${encodeURIComponent(o.reference)}?tab=updates`;
  if (o.failed.length) {
    const values = { reference: o.reference, count: o.failed.length };
    return {
      tone: "warn",
      title: rolledBack
        ? t("imageUpdates.outcomeToast.rolledBackPartly", { one: "Rolled back {{reference}}, but {{count}} container wasn't recreated", other: "Rolled back {{reference}}, but {{count}} containers weren't recreated" }, values)
        : t("imageUpdates.outcomeToast.updatedPartly", { one: "Updated {{reference}}, but {{count}} container wasn't recreated", other: "Updated {{reference}}, but {{count}} containers weren't recreated" }, values),
      description: o.failed.map((f) => `${f.name}: ${f.message}`).join("\n"),
      action: { label: t("imageUpdates.outcomeToast.view", "View"), href },
    };
  }
  const recreated = o.recreated.length ? `${t("imageUpdates.outcomeToast.recreated", "Recreated {{names}}.", { names: nameList(o.recreated) })} ` : "";
  const kept =
    !rolledBack && o.keptUntilMs ? t("imageUpdates.outcomeToast.kept", "The previous image is kept until {{date}} in case you roll back.", { date: formatDateTime(o.keptUntilMs / 1000) }) : "";
  const restored = o.restored.length
    ? t("imageUpdates.outcomeToast.restored", { one: "{{names}} has the data from before the update again.", other: "{{names}} have the data from before the update again." }, { count: o.restored.length, names: nameList(o.restored) })
    : "";
  return {
    tone: "ok",
    title: rolledBack ? t("imageUpdates.outcomeToast.rolledBack", "Rolled back {{reference}}", { reference: o.reference }) : t("imageUpdates.outcomeToast.updated", "Updated {{reference}}", { reference: o.reference }),
    description: `${recreated}${kept}${restored}`.trim() || undefined,
    action: { label: t("imageUpdates.outcomeToast.view", "View"), href },
  };
}

const updateText = (reference: string) => t("imageUpdates.jobTitle.update", "Update {{reference}}", { reference });
const rollBackText = (reference: string) => t("imageUpdates.jobTitle.rollBack", "Roll back {{reference}}", { reference });
/** Each update's and roll back's job title with the reference it names, so a job is found whatever language the window showed when it started. */
const jobReferences = new Map<string, string>();
const jobTitle = (text: (reference: string) => string, reference: string) => {
  const title = text(reference);
  jobReferences.set(title, reference);
  return title;
};

/** The reference an update's or roll back's job title names; null for any other job. */
function titleReference(title: string): string | null {
  const known = jobReferences.get(title);
  if (known !== undefined) return known;
  for (const titled of [updateText, rollBackText]) {
    const [before, after = ""] = titled("\u0000").split("\u0000");
    if (title.length >= before.length + after.length && title.startsWith(before) && title.endsWith(after)) return title.slice(before.length, title.length - after.length);
  }
  return null;
}

/** Update and Roll Back as Activity jobs, asking first whenever containers are recreated. */
export function useUpdateActions() {
  const t = useT();
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { transferTask, jobs } = useActivity();
  const { confirm } = useUi();
  const busy = jobs.filter((j) => j.engine === engine && j.status === "running" && titleReference(j.title) !== null);
  /** The reference an update or roll back is running for, if any. */
  const pending = busy.map((j) => titleReference(j.title))[0] ?? null;
  const refresh = () => {
    void queryClient.invalidateQueries({ queryKey: updatesKey(engine) });
    void queryClient.invalidateQueries({ queryKey: [engine, "updatePreview"] });
  };

  /**
   * Updates `reference`, recreating `containers` on it when `recreate` is set. `how` is the preview's
   * word on each, when it's read: the question then names how each one is recreated and what it
   * leaves out.
   */
  const update = async (reference: string, digest: string | null, recreate: boolean, containers: string[], how: UsedBy[] | null = null) => {
    if (recreate && containers.length) {
      // Read only when asking, so the pages that offer updates don't read it for nothing.
      const settings = await queryClient.fetchQuery({ queryKey: ["savepoint-settings"], queryFn: savePoints.settings, staleTime: 60_000 }).catch(() => null);
      const items: ConfirmItem[] = (how ?? []).map((c) => ({
        name: c.name,
        detail: c.recreation === "app" && c.app ? t("imageUpdates.updateConfirm.app", "Through {{app}}'s Apply Changes", { app: c.app }) : undefined,
        warn: c.recreation === "alone" && c.leftOut.length ? leftOutText(c.leftOut) : undefined,
        skip: c.recreation === "refused" ? t("imageUpdates.updateConfirm.refused", "Stays on the current image: {{reason}}", { reason: c.problem ?? "" }) : undefined,
      }));
      const named = items.some((i) => i.warn || i.skip);
      const body = [
        t("imageUpdates.updateConfirm.replaces", "Quayside pulls the new image, then replaces {{names}} with new containers on it.", { names: nameList(containers) }),
        t(
          "imageUpdates.updateConfirm.keeps",
          {
            named: "Each keeps the settings, networks and volumes it was created with, anonymous volumes included, except what's named below.",
            other: "Each keeps the settings, networks and volumes it was created with, anonymous volumes included.",
          },
          { select: named ? "named" : "all" },
        ),
        t("imageUpdates.updateConfirm.lost", "Anything they wrote outside a volume is lost."),
        settings?.automatic !== false
          ? t("imageUpdates.updateConfirm.savePoints", "Before each one goes, Quayside takes a save point of the named volumes it mounts, so a roll back can put the data back too.")
          : null,
        t("imageUpdates.updateConfirm.keptImage", "The previous image is kept for 7 days so you can roll back."),
      ];
      const ok = await confirm({
        title: t("imageUpdates.updateConfirm.title", { one: "Update {{reference}} and recreate {{count}} container?", other: "Update {{reference}} and recreate {{count}} containers?" }, { reference, count: containers.length }),
        body: body.filter(Boolean).join(" "),
        items: items.length ? items : undefined,
        itemsLabel: t("imageUpdates.updateConfirm.items", "Containers it recreates"),
        confirmLabel: t("imageUpdates.updateConfirm.action", "Update and Recreate"),
        tone: "primary",
      });
      if (!ok) return null;
    }
    const outcome = await transferTask(engine, jobTitle(updateText, reference), (jobId, onProgress, onOutput) => imageUpdatesApi.update(engine, reference, digest, recreate, jobId, onProgress, onOutput), (o) => outcomeToast(o, false));
    refresh();
    if (outcome?.savePoint) void queryClient.invalidateQueries({ queryKey: [engine, "savepoints"] });
    return outcome;
  };

  /** Rolls back once Roll Back's dialog has asked; `restore` puts the data back from the update's save points too. */
  const rollBack = async (applied: AppliedUpdate, restore: boolean) => {
    const outcome = await transferTask(
      engine,
      jobTitle(rollBackText, applied.reference),
      (jobId, onProgress, onOutput) => imageUpdatesApi.rollback(engine, applied.reference, restore, jobId, onProgress, onOutput),
      (o) => outcomeToast(o, true),
    );
    refresh();
    if (restore) void queryClient.invalidateQueries({ queryKey: [engine, "savepoints"] });
    return outcome;
  };

  return { update, rollBack, pending };
}