/**
 * Settings > Organization's parts (src/settings/sections/organization.tsx): the registries the
 * organization's policy allows with a check for any image, the signatures it requires, organization
 * reporting with exactly what each report sent, offline bundles, and the templates IT deploys a
 * policy with. Explore and the Run dialog show a refusal with `RefusalBanner`.
 */
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { open, save } from "@tauri-apps/plugin-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import {
  Ban,
  Check,
  ChevronRight,
  Circle,
  CircleCheck,
  CircleDashed,
  CircleX,
  Eye,
  FileArchive,
  FolderOutput,
  KeyRound,
  LoaderCircle,
  PackageCheck,
  PackageOpen,
  PackagePlus,
  Send,
  ShieldBan,
  ShieldCheck,
  ShieldExclamationPoint,
  ShieldQuestionMark,
  TriangleExclamationPoint,
} from "lucide-react";
import { useId, useMemo, useState } from "react";
import { Button as AriaButton, Checkbox, Dialog, Heading, Input, Label, Modal, ModalOverlay, TextField } from "react-aria-components";
import type { EngineErrorPayload, EngineKind } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useEngine } from "../lib/engine";
import { formatBytes, formatDateTime, formatRelative, pluralize } from "../lib/format";
import { T, useT, type Translate } from "../lib/i18n";
import {
  checkReference,
  INTUNE_NAME,
  intervalText,
  ORG_KEY,
  orgApi,
  origin,
  type Allowlist,
  type BundleGroup,
  type BundlePlaced,
  type BundleProgress,
  type BundleSignature,
  type BundleView,
  type InstalledBundle,
  type OrgStatus,
  type ReportRecord,
  type ReportingStatus,
} from "../lib/org";
import { useUi } from "../lib/ui";
import { JsonView } from "./Inspect";
import { LockTag } from "./LockTag";
import { Lamp, type LampSpec } from "./status";
import { Banner, Button, FormDialog } from "./ui";

// ───────────── Registries ─────────────

/** Each list in effect: where it's set, its registries, and entries that match nothing. */
export function RegistryRules({ allowlist }: { allowlist: Allowlist }) {
  return (
    <ul className="org-rules">
      {allowlist.rules.map((rule) => (
        <li key={rule.key} className="org-rule">
          <div className="org-rule-head">
            <span className="org-rule-key mono" translate="no">
              {rule.key}
            </span>
            {rule.engines.length > 0 && <span className="org-rule-scope">WSL Containers only</span>}
            <LockTag source={rule.source} label={rule.key === INTUNE_NAME ? "Set by Windows" : "Set by your organization"} />
          </div>
          {rule.patterns.length === 0 ? (
            <p className="org-rule-empty">The list is empty, so no registry is allowed.</p>
          ) : (
            <ul className="org-patterns" aria-label={`Registries ${rule.key} allows`}>
              {rule.patterns.map((p) => (
                <li key={p} className="org-pattern mono" translate="no" data-invalid={rule.invalid.includes(p) || undefined}>
                  {p}
                  {rule.invalid.includes(p) && <span className="visually-hidden"> (matches nothing)</span>}
                </li>
              ))}
            </ul>
          )}
          {rule.invalid.length > 0 && (
            <p className="org-rule-invalid">
              <TriangleExclamationPoint size={14} aria-hidden="true" />
              {rule.invalid.length === 1 ? `${rule.invalid[0]} isn't a registry, so it matches nothing.` : `${rule.invalid.join(", ")} aren't registries, so they match nothing.`}
            </p>
          )}
        </li>
      ))}
    </ul>
  );
}

/** Whether Quayside may fetch an image here, answered as you type by the same rules the app enforces. */
export function ImageCheck({ allowlist, engine, signed }: { allowlist: Allowlist; engine: EngineKind | null; signed: boolean }) {
  const [reference, setReference] = useState("");
  const typed = reference.trim();
  const refusal = typed ? checkReference(allowlist, engine, typed) : null;
  const from = typed ? origin(typed) : null;
  return (
    <div className="org-check">
      <TextField className="field org-check-field" value={reference} onChange={setReference} name="org-check-image">
        <Label className="field-label">Check an image</Label>
        <Input className="input mono" placeholder="redis:7 or ghcr.io/contoso/api:1.4" spellCheck={false} autoComplete="off" />
      </TextField>
      <p className="org-check-result" aria-live="polite">
        {!typed ? (
          <span className="subtle">Type an image to see whether Quayside may pull it on this engine.</span>
        ) : refusal ? (
          <>
            <Lamp spec={{ tone: "danger", label: "Not allowed", icon: Ban }} />
            <span>{refusal.message}</span>
          </>
        ) : (
          <>
            <Lamp spec={{ tone: "ok", label: "Allowed", icon: CircleCheck }} />
            <span>
              {from ? (
                <>
                  From <span className="mono">{`${from.registry}/${from.repository}`}</span>.
                </>
              ) : (
                "An image ID names an image already on the engine."
              )}
              {signed && " Containers from it start once cosign verifies its signature."}
            </span>
          </>
        )}
      </p>
    </div>
  );
}

// ───────────── Signed images ─────────────

/** Which cosign checks signatures, in one line. */
function cosignLine(cosign: OrgStatus["cosign"]): string {
  const version = cosign.pinned ? `cosign ${cosign.pinned}` : "cosign";
  if (!cosign.path) return `Quayside downloads ${version} before the first check.`;
  return cosign.managed ? `Checked with ${version}, Quayside's own copy.` : `Checked with cosign at ${cosign.path}.`;
}

/** What the policy requires, which cosign checks it, and the images it checked lately. */
export function SignedImages({ status }: { status: OrgStatus }) {
  const signed = status.signed;
  if (!signed) return null;
  return (
    <div className="org-signed">
      {!signed.any && (
        <ul className="org-patterns" aria-label="Signers your organization trusts">
          {signed.signers.map((s) => (
            <li key={s} className="org-pattern mono" translate="no">
              {s}
            </li>
          ))}
        </ul>
      )}
      <p className="org-line">
        <ShieldCheck size={14} aria-hidden="true" />
        {cosignLine(status.cosign)}
      </p>
      {status.verified.length === 0 ? (
        <p className="subtle">No image has been checked yet.</p>
      ) : (
        <ul className="org-verified" aria-label="Images checked lately">
          {status.verified.slice(0, 5).map((v) => (
            <li key={`${v.digest}-${v.policy}`} className="org-verified-row">
              <Lamp spec={{ tone: "ok", label: "Verified", icon: ShieldCheck }} size={12} hideLabel />
              <span className="org-verified-text">
                <span className="mono truncate" translate="no" title={v.digest}>
                  {v.reference}
                </span>
                <span className="subtle">
                  Signed by <span className="mono">{v.signer}</span> · checked {formatRelative(v.checkedMs / 1000)}
                </span>
              </span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

// ───────────── Organization reporting ─────────────

function reportLamp(r: ReportingStatus): { spec: LampSpec; text: string } {
  const next = r.nextMs ? `next ${formatRelative(r.nextMs / 1000)}` : null;
  if (!r.last) return { spec: { tone: "idle", label: "Not sent yet", icon: CircleDashed }, text: next ? `The first report goes ${formatRelative(r.nextMs! / 1000)}.` : "" };
  const when = formatRelative(r.last.sentMs / 1000);
  if (r.last.outcome === "failed")
    return {
      spec: { tone: "danger", label: "Couldn't send", icon: CircleX },
      text: `The last report, ${when}, didn't reach the collector: ${r.last.error ?? `it answered ${r.last.status}`}.${next ? ` Quayside tries again ${formatRelative(r.nextMs! / 1000)}.` : ""}`,
    };
  return { spec: { tone: "ok", label: "Sending", icon: Circle, filled: true }, text: `Last sent ${when}${next ? `, ${next}` : ""}.` };
}

/** One report: when, how it went and, opened, the body exactly as it was sent. */
function ReportRow({ record }: { record: ReportRecord }) {
  const [open, setOpen] = useState(false);
  const id = useId();
  const failed = record.outcome === "failed";
  return (
    <li className="org-report" data-failed={failed || undefined}>
      <AriaButton className="org-report-head" aria-expanded={open} aria-controls={open ? id : undefined} onPress={() => setOpen((o) => !o)}>
        <ChevronRight size={14} className="org-report-chevron" aria-hidden="true" />
        <span className="org-report-when num">{formatDateTime(record.sentMs / 1000)}</span>
        <Lamp spec={failed ? { tone: "danger", label: "Failed", icon: CircleX } : { tone: "ok", label: "Sent", icon: CircleCheck }} size={12} />
        <span className="org-report-facts subtle">
          {record.trigger === "you" ? "Sent by you" : "On schedule"} · {formatBytes(record.bytes)}
          {record.status !== null && ` · HTTP ${record.status}`}
        </span>
      </AriaButton>
      {open && (
        <div id={id} className="org-report-body">
          <dl className="org-facts">
            <div>
              <dt>Collector</dt>
              <dd className="mono">{record.endpoint}</dd>
            </div>
            <div>
              <dt>Headers</dt>
              <dd>{record.headers.length ? `${record.headers.join(", ")} (values aren't kept)` : "None"}</dd>
            </div>
            <div>
              <dt>Names</dt>
              <dd>{record.names ? "Included" : "Left out"}</dd>
            </div>
            {record.error && (
              <div>
                <dt>Error</dt>
                <dd>{record.error}</dd>
              </div>
            )}
          </dl>
          <JsonView value={record.payload} label={`Report sent ${formatDateTime(record.sentMs / 1000)}`} copied="Copied the report as JSON" />
        </div>
      )}
    </li>
  );
}

function PreviewDialog({ isOpen, onOpenChange }: { isOpen: boolean; onOpenChange: (open: boolean) => void }) {
  const preview = useQuery({ queryKey: [...ORG_KEY, "preview"], queryFn: orgApi.previewReport, enabled: isOpen, staleTime: 0, gcTime: 0 });
  return (
    <ModalOverlay className="modal-overlay" isOpen={isOpen} onOpenChange={onOpenChange} isDismissable>
      <Modal className="modal modal-wide org-preview-modal">
        <Dialog className="dialog org-preview">
          {({ close }) => (
            <>
              <Heading slot="title" className="dialog-title">
                The Next Report
              </Heading>
              <p className="muted">Exactly what Quayside would send now, as OpenTelemetry metrics. Nothing is sent from here.</p>
              {preview.isPending ? (
                <p className="subtle" role="status">
                  <LoaderCircle size={14} className="lamp-spin" aria-hidden="true" /> Gathering…
                </p>
              ) : preview.error ? (
                <Banner tone="danger" icon={TriangleExclamationPoint} title="Quayside couldn't gather the report">
                  {(preview.error as unknown as EngineErrorPayload).message}
                </Banner>
              ) : (
                <div className="org-preview-json">
                  <JsonView value={preview.data} label="The next report" copied="Copied the report as JSON" />
                </div>
              )}
              <div className="dialog-actions">
                <Button onPress={close}>Close</Button>
              </div>
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

/** Where reports go, when the last one went and the next goes, Send Now, and every kept report. */
export function ReportingPanel({ reporting }: { reporting: ReportingStatus }) {
  const client = useQueryClient();
  const { notify } = useActivity();
  const [sending, setSending] = useState(false);
  const [previewing, setPreviewing] = useState(false);
  const reports = useQuery({ queryKey: [...ORG_KEY, "reports"], queryFn: orgApi.reports, staleTime: 60_000 });
  const lamp = reportLamp(reporting);
  const send = async () => {
    setSending(true);
    try {
      const record = await orgApi.sendReport();
      if (record.outcome === "sent") notify({ tone: "ok", title: `Sent a report to ${record.endpoint}` }, "success");
      else notify({ tone: "danger", title: "The report didn't reach the collector", description: record.error ?? `It answered ${record.status}.` }, "failure");
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't send a report", description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      setSending(false);
      void client.invalidateQueries({ queryKey: ORG_KEY });
    }
  };
  const list = reports.data ?? [];
  return (
    <div className="org-reporting">
      <p className="org-status-line">
        <Lamp spec={lamp.spec} />
        <span>{lamp.text}</span>
      </p>
      <dl className="org-facts">
        <div>
          <dt>Collector</dt>
          <dd className="mono">{reporting.endpoint}</dd>
        </div>
        <div>
          <dt>Schedule</dt>
          <dd>{reporting.minutes ? intervalText(reporting.minutes).replace(/^./, (c) => c.toUpperCase()) : "Not set"}</dd>
        </div>
        <div>
          <dt>Names</dt>
          <dd>{reporting.names ? "Included: this computer's name, your user name and image names" : `Left out. The ID ${reporting.instance} stands in for this computer.`}</dd>
        </div>
        <div>
          <dt>Headers</dt>
          <dd>{reporting.headers.length ? reporting.headers.join(", ") : "None"}</dd>
        </div>
      </dl>
      <div className="org-actions">
        <Button size="sm" icon={Send} isPending={sending} onPress={() => void send()}>
          Send Now
        </Button>
        <Button size="sm" variant="quiet" icon={Eye} onPress={() => setPreviewing(true)}>
          Preview Next Report
        </Button>
      </div>
      <div className="org-history">
        <h3 className="org-subhead">What was sent</h3>
        {reports.isPending ? (
          <p className="subtle">Reading the reports…</p>
        ) : list.length === 0 ? (
          <p className="subtle">Nothing yet. Each report shows here with its body exactly as it went.</p>
        ) : (
          <ul className="org-reports">
            {list.map((r) => (
              <ReportRow key={r.id} record={r} />
            ))}
          </ul>
        )}
      </div>
      <PreviewDialog isOpen={previewing} onOpenChange={setPreviewing} />
    </div>
  );
}

// ───────────── Offline bundles ─────────────

/** What became of one of the bundle's parts; an outcome this window doesn't know reads as kept. */
function placedLamp(t: Translate, outcome: BundlePlaced["outcome"]): LampSpec {
  switch (outcome) {
    case "installed":
      return { tone: "ok", label: t("settings.organization.bundles.placed.installed", "Installed"), icon: CircleCheck };
    case "loaded":
      return { tone: "ok", label: t("settings.organization.bundles.placed.loaded", "Loaded"), icon: CircleCheck };
    case "waiting":
      return { tone: "warn", label: t("settings.organization.bundles.placed.waiting", "Waiting for an engine"), icon: CircleDashed };
    case "refused":
      return { tone: "danger", label: t("settings.organization.bundles.placed.refused", "Refused"), icon: CircleX };
    default:
      return { tone: "info", label: t("settings.organization.bundles.placed.kept", "Ready to use"), icon: PackageCheck };
  }
}

function signedLamp(t: Translate, state: BundleSignature["state"]): LampSpec {
  switch (state) {
    case "verified":
      return { tone: "ok", label: t("settings.organization.bundles.signature.verified.label", "Signed with your organization's key"), icon: ShieldCheck };
    case "signed":
      return { tone: "info", label: t("settings.organization.bundles.signature.signed.label", "Signed"), icon: ShieldQuestionMark };
    case "unsigned":
      return { tone: "warn", label: t("settings.organization.bundles.signature.unsigned.label", "Not signed"), icon: ShieldExclamationPoint };
  }
}

/** A key's fingerprint as the window shows it: its first 16 hex digits. */
const shortKey = (fingerprint: string) => `SHA-256 ${fingerprint.slice(0, 16)}…`;

/** What a bundle's signature says, and what it can't. */
function signatureNote(t: Translate, signature: BundleSignature): string {
  switch (signature.state) {
    case "verified":
      return t(
        "settings.organization.bundles.signature.verified.note",
        "With key {{key}}, the one your organization's policy names. Quayside checked it before reading anything else in the bundle.",
        { key: shortKey(signature.fingerprint) },
      );
    case "signed":
      return t(
        "settings.organization.bundles.signature.signed.note",
        "With key {{key}}. No policy here names a key to expect, so compare it with the fingerprint whoever made the bundle gives you.",
        { key: shortKey(signature.fingerprint) },
      );
    case "unsigned":
      return t(
        "settings.organization.bundles.signature.unsigned.note",
        "The checksums show each file matches the manifest, but nothing shows who wrote the manifest. Install it only if it came from someone you trust.",
      );
  }
}

// i18n-ignore: a command, typed as it is.
const KEY_COMMAND = "quayside bundle key";

const phaseWords: Record<BundleProgress["phase"], string> = {
  fetching: "Downloading",
  writing: "Writing",
  checking: "Checking",
  installing: "Installing",
  done: "Done:",
  skipped: "Left out",
};

/** A bundle job's progress as the line Activity shows. */
function progressLine(p: BundleProgress): string {
  return `${p.index}/${p.total} ${phaseWords[p.phase]} ${p.name}${p.note ? ` (${p.note})` : ""}`;
}

function bundleName(): string {
  const day = new Date().toISOString().slice(0, 10);
  return `quayside-offline-${day}.zip`;
}

/** The bundle installed last, and what each part became. */
function InstalledSummary({ bundle, engine }: { bundle: InstalledBundle; engine: EngineKind | null }) {
  const t = useT();
  const client = useQueryClient();
  const { notify } = useActivity();
  const [loading, setLoading] = useState(false);
  const waiting = bundle.items.filter((i) => i.outcome === "waiting").length;
  const load = async () => {
    if (!engine) return;
    setLoading(true);
    try {
      const next = await orgApi.loadImages(engine);
      const still = next.items.filter((i) => i.outcome === "waiting").length;
      notify(still ? { tone: "warn", title: `${pluralize(still, "image")} didn't load`, description: "Each one says why in Settings > Organization." } : { tone: "ok", title: "Loaded the bundle's images" }, still ? "failure" : "success");
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't load the bundle's images", description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      setLoading(false);
      void client.invalidateQueries({ queryKey: ORG_KEY });
    }
  };
  return (
    <div className="org-installed">
      <p className="org-line">
        <PackageCheck size={14} aria-hidden="true" />
        <span>
          <span className="mono" translate="no">
            {bundle.file}
          </span>{" "}
          installed {formatRelative(bundle.installedMs / 1000)}, made by Quayside {bundle.quayside}
        </span>
      </p>
      <ul className="org-placed" aria-label="What the bundle installed">
        {bundle.items.map((item) => (
          <li key={item.id} className="org-placed-row">
            <span className="org-placed-name">
              <span className="truncate">{item.name}</span>
              <span className="subtle mono">{item.version}</span>
            </span>
            <Lamp spec={placedLamp(t, item.outcome)} size={12} />
            {item.note && <span className="subtle org-placed-note">{item.note}</span>}
          </li>
        ))}
      </ul>
      {waiting > 0 && (
        <div className="org-actions">
          <Button size="sm" icon={PackageOpen} isPending={loading} isDisabled={!engine} onPress={() => void load()}>
            Load Images
          </Button>
          <span className="subtle">{engine ? `Loads ${pluralize(waiting, "image")} into the engine in use.` : "Start an engine to load the images."}</span>
        </div>
      )}
    </div>
  );
}

/** Choose what goes in, then where the zip goes; the work runs as an Activity job. */
function CreateBundleDialog({
  isOpen,
  onOpenChange,
  engine,
  bundleKey,
}: {
  isOpen: boolean;
  onOpenChange: (open: boolean) => void;
  engine: EngineKind | null;
  bundleKey: string | null;
}) {
  const plan = useQuery({ queryKey: [...ORG_KEY, "bundle-plan", engine], queryFn: () => orgApi.bundlePlan(engine), enabled: isOpen, staleTime: 5 * 60_000 });
  const t = useT();
  const [picked, setPicked] = useState<Set<BundleGroup> | null>(null);
  const [signKey, setSignKey] = useState<string | null>(null);
  const { runTask } = useActivity();
  const { setActivityOpen } = useUi();
  const groups = plan.data?.groups ?? [];
  const chosen = picked ?? new Set(groups.filter((g) => g.chosen && g.available).map((g) => g.id));
  const count = groups.filter((g) => chosen.has(g.id)).reduce((n, g) => n + g.items.filter((i) => !i.blocked).length, 0);
  const toggle = (id: BundleGroup, on: boolean) => {
    const next = new Set(chosen);
    if (on) next.add(id);
    else next.delete(id);
    setPicked(next);
  };
  const chooseKey = async () => {
    const path = await open({
      title: t("settings.organization.bundles.create.signature.dialogTitle", "Choose the private key to sign with"),
      filters: [{ name: t("settings.organization.bundles.create.signature.filter", "Private key"), extensions: ["key", "pem"] }],
    });
    if (typeof path === "string") setSignKey(path);
  };
  const submit = async () => {
    const path = await save({ title: "Save the offline bundle", defaultPath: bundleName(), filters: [{ name: "Offline bundle", extensions: ["zip"] }] });
    if (!path) return false;
    const list = [...chosen];
    const key = signKey;
    runTask(engine ?? "wslc", "Create an offline bundle", (jobId, onOutput) => orgApi.createBundle(list, path, key, jobId, (p) => onOutput(progressLine(p))), {
      title: key ? t("settings.organization.bundles.create.doneSigned", "Created and signed the offline bundle") : t("settings.organization.bundles.create.done", "Created the offline bundle"),
      action: { label: "Show in Folder", run: () => void revealItemInDir(path) },
      invalidate: [],
    });
    setActivityOpen(true);
    setPicked(null);
    return true;
  };
  const close = (o: boolean) => {
    onOpenChange(o);
    if (!o) setPicked(null);
  };
  return (
    <FormDialog isOpen={isOpen} onOpenChange={close} title="Create an Offline Bundle" submitLabel="Create Bundle…" onSubmit={submit}>
      {plan.isPending ? (
        <p className="subtle" role="status">
          Reading what Quayside can bundle…
        </p>
      ) : plan.error ? (
        <Banner tone="danger" icon={TriangleExclamationPoint} title="Quayside couldn't plan a bundle">
          {(plan.error as unknown as EngineErrorPayload).message}
        </Banner>
      ) : (
        <div className="org-plan">
          <p className="muted">
            For a computer without internet, running {plan.data!.os === "windows" ? "Windows" : plan.data!.os === "macos" ? "macOS" : "Linux"} on {plan.data!.arch === "aarch64" ? "Arm" : "x64"}. Quayside
            downloads each part, checks it against its checksum and writes one zip with a manifest.
          </p>
          <ul className="org-plan-groups">
            {groups.map((g) => {
              const blocked = g.items.filter((i) => i.blocked);
              return (
                <li key={g.id} className="org-plan-group" data-off={!g.available || undefined}>
                  <Checkbox className="checkbox" isSelected={chosen.has(g.id)} isDisabled={!g.available} onChange={(on) => toggle(g.id, on)}>
                    {({ isSelected }) => (
                      <>
                        <span className="checkbox-box" aria-hidden="true">
                          {isSelected && <Check size={12} strokeWidth={3} />}
                        </span>
                        <span className="org-plan-text">
                          <span className="org-plan-title">{g.title}</span>
                          <span className="subtle">{g.summary}</span>
                          {g.items.length > 0 && (
                            <span className="org-plan-items mono" translate="no">
                              {g.items
                                .filter((i) => !i.blocked)
                                .map((i) => `${i.name} ${i.version}`)
                                .join(" · ")}
                            </span>
                          )}
                          {!g.available && g.reason && (
                            <span className="org-plan-reason">
                              <Ban size={12} aria-hidden="true" /> {g.reason}
                            </span>
                          )}
                          {blocked.length > 0 && (
                            <span className="org-plan-reason">
                              <ShieldBan size={12} aria-hidden="true" /> Left out, from registries your organization doesn't allow: {blocked.map((i) => i.name).join(", ")}
                            </span>
                          )}
                        </span>
                      </>
                    )}
                  </Checkbox>
                </li>
              );
            })}
          </ul>
          <div className="org-sign">
            <span className="org-plan-title">{t("settings.organization.bundles.create.signature.label", "Signature")}</span>
            {signKey ? (
              <span className="org-sign-key">
                <KeyRound size={14} aria-hidden="true" />
                <span className="mono truncate" translate="no" title={signKey}>
                  {signKey}
                </span>
                <Button size="sm" variant="quiet" onPress={() => setSignKey(null)}>
                  {t("settings.organization.bundles.create.signature.clear", "Don't Sign")}
                </Button>
              </span>
            ) : (
              <span className="org-sign-key">
                <Button size="sm" icon={KeyRound} onPress={() => void chooseKey()}>
                  {t("settings.organization.bundles.create.signature.choose", "Sign with a Key…")}
                </Button>
              </span>
            )}
            <span className="subtle">
              {bundleKey
                ? t("settings.organization.bundles.create.signature.required", "Your organization installs only bundles signed with the key its policy names ({{key}}). Choose its private key.", { key: bundleKey })
                : t("settings.organization.bundles.create.signature.hint", "Signing says who made the bundle. A computer whose policy names your public key installs only bundles you signed; {{command}} makes a key pair.", {
                    command: KEY_COMMAND,
                  })}
            </span>
          </div>
          <p className="subtle org-plan-foot">
            {count ? `${pluralize(count, "part")} chosen.` : "Choose at least one part."}
            {plan.data!.mirror && ` Downloads come from ${plan.data!.mirror}.`}
          </p>
        </div>
      )}
    </FormDialog>
  );
}

const KIND_WORDS: Record<string, string> = { tool: "Tool", binary: "Program", scanner: "Scanner", database: "Database", image: "Image" };

/** Choose a bundle, see what's in it and where each part goes, then install it as an Activity job. */
function InstallBundleDialog({ isOpen, onOpenChange, engine }: { isOpen: boolean; onOpenChange: (open: boolean) => void; engine: EngineKind | null }) {
  const t = useT();
  const client = useQueryClient();
  const { runTask } = useActivity();
  const { setActivityOpen } = useUi();
  const [view, setView] = useState<BundleView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [reading, setReading] = useState(false);
  const total = useMemo(() => view?.manifest.items.reduce((n, i) => n + i.size, 0) ?? 0, [view]);
  const choose = async () => {
    const path = await open({ title: "Install from an offline bundle", filters: [{ name: "Offline bundle", extensions: ["zip"] }] });
    if (typeof path !== "string") return;
    setReading(true);
    setError(null);
    setView(null);
    try {
      setView(await orgApi.inspectBundle(path));
    } catch (e) {
      setError((e as EngineErrorPayload).message);
    } finally {
      setReading(false);
    }
  };
  const reset = () => {
    setView(null);
    setError(null);
  };
  const install = () => {
    if (!view) return false;
    const path = view.path;
    runTask(engine ?? "wslc", "Install the offline bundle", (jobId, onOutput) => orgApi.installBundle(engine, path, jobId, (p) => onOutput(progressLine(p))), {
      title: "Installed the offline bundle",
      invalidate: [],
      after: () => void client.invalidateQueries({ queryKey: ORG_KEY }),
    });
    setActivityOpen(true);
    reset();
    return true;
  };
  const close = (o: boolean) => {
    onOpenChange(o);
    if (!o) reset();
  };
  return (
    <FormDialog isOpen={isOpen} onOpenChange={close} title="Install from an Offline Bundle" submitLabel="Install" onSubmit={install} hideSubmit={!view}>
      <div className="org-bundle">
        <div className="org-bundle-pick">
          <Button size="sm" icon={FileArchive} isPending={reading} onPress={() => void choose()}>
            {view || error ? "Choose Another Bundle…" : "Choose Bundle…"}
          </Button>
          <span className="subtle">Quayside checks every file against its checksum before it writes anything, and writes only inside its own folder.</span>
        </div>
        {error && (
          <Banner tone="danger" icon={TriangleExclamationPoint} title="This bundle can't be installed">
            {error}
          </Banner>
        )}
        {view && (
          <>
            <p className="org-line">
              <PackageCheck size={14} aria-hidden="true" />
              <span>
                <span className="mono" translate="no">
                  {view.path}
                </span>
                , {formatBytes(view.bytes)}. Made {formatDateTime(view.manifest.createdMs / 1000)} by Quayside {view.manifest.quayside}.
              </span>
            </p>
            <div className="org-signature" data-state={view.signature.state}>
              <Lamp spec={signedLamp(t, view.signature.state)} size={14} />
              <span className="subtle">{signatureNote(t, view.signature)}</span>
            </div>
            <div className="org-bundle-table" tabIndex={0} role="region" aria-label="What the bundle holds">
              <table className="policy-table org-items">
                <thead>
                  <tr>
                    <th scope="col">Part</th>
                    <th scope="col">Size</th>
                    <th scope="col">Goes to</th>
                  </tr>
                </thead>
                <tbody>
                  {view.manifest.items.map((item, i) => (
                    <tr key={item.id}>
                      <th scope="row">
                        <span className="org-item-name">{item.name}</span>{" "}
                        <span className="subtle">
                          {KIND_WORDS[item.kind] ?? item.kind} {item.version}
                        </span>
                      </th>
                      <td className="num">{formatBytes(item.size)}</td>
                      <td className="subtle">{view.destinations[i]}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
            <p className="subtle">
              {pluralize(view.manifest.items.length, "part")}, {formatBytes(total)} in all.
              {view.manifest.items.some((i) => i.kind === "image") && (engine ? " Images load into the engine in use." : " Images wait for an engine; Load Images loads them later.")}
            </p>
          </>
        )}
      </div>
    </FormDialog>
  );
}

/** What's installed, and Create and Install. */
export function OfflineBundles({ status }: { status: OrgStatus }) {
  const { active } = useEngine();
  const client = useQueryClient();
  const { notify } = useActivity();
  const [creating, setCreating] = useState(false);
  const [installing, setInstalling] = useState(false);
  const engine = active?.kind ?? null;
  const release = async () => {
    try {
      await orgApi.releaseDatabases();
      notify({ tone: "ok", title: "Scanners update their databases again" }, "success");
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't change the scanners", description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      void client.invalidateQueries({ queryKey: ORG_KEY });
    }
  };
  return (
    <div className="org-bundles">
      {status.bundle ? <InstalledSummary bundle={status.bundle} engine={engine} /> : <p className="subtle">No bundle installed on this computer.</p>}
      {status.offlineDatabases.length > 0 && (
        <div className="org-actions">
          <span className="subtle">
            {status.offlineDatabases.join(" and ")} {status.offlineDatabases.length === 1 ? "scans" : "scan"} with the bundle's database and {status.offlineDatabases.length === 1 ? "doesn't" : "don't"} update it.
          </span>
          <Button size="sm" variant="quiet" onPress={() => void release()}>
            Let Scanners Update
          </Button>
        </div>
      )}
      <div className="org-actions">
        <Button size="sm" icon={PackagePlus} onPress={() => setCreating(true)}>
          Create Offline Bundle…
        </Button>
        <Button size="sm" icon={PackageOpen} onPress={() => setInstalling(true)}>
          Install from Offline Bundle…
        </Button>
      </div>
      {status.bundleKey && (
        <p className="org-line">
          <KeyRound size={14} aria-hidden="true" />
          <span>
            <T
              id="settings.organization.bundles.keyRequired"
              message="Installs only bundles signed with the key your organization names: {{key}}"
              values={{
                key: (
                  <span className="mono" translate="no">
                    {status.bundleKey}
                  </span>
                ),
              }}
            />
          </span>
        </p>
      )}
      <CreateBundleDialog isOpen={creating} onOpenChange={setCreating} engine={engine} bundleKey={status.bundleKey} />
      <InstallBundleDialog isOpen={installing} onOpenChange={setInstalling} engine={engine} />
    </div>
  );
}

// ───────────── Templates for IT ─────────────

/** Writes the ADMX and ADML, the macOS profile, the Linux policy file and the MSI's properties to a folder. */
export function ExportTemplates() {
  const { notify } = useActivity();
  const [busy, setBusy] = useState(false);
  const run = async () => {
    const folder = await open({ title: "Export policy templates", directory: true });
    if (typeof folder !== "string") return;
    setBusy(true);
    try {
      const written = await orgApi.exportTemplates(folder);
      notify({ tone: "ok", title: `Wrote ${pluralize(written.length, "template")}`, action: written[0] ? { label: "Show in Folder", run: () => void revealItemInDir(written[0]) } : undefined }, "success");
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't write the templates", description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      setBusy(false);
    }
  };
  return (
    <Button size="sm" icon={FolderOutput} isPending={busy} onPress={() => void run()}>
      Export Templates…
    </Button>
  );
}
