import { openUrl } from "@tauri-apps/plugin-opener";
import { useQueryClient } from "@tanstack/react-query";
import {
  ArrowRight,
  Ban,
  Bug,
  BugOff,
  Check,
  CircleArrowUp,
  CircleCheck,
  CloudDownload,
  FileCog,
  KeyRound,
  Layers,
  PackageCheck,
  RefreshCw,
  RotateCcw,
  ShieldCheck,
  Signature,
  TriangleExclamationPoint,
  Undo2,
} from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { Checkbox, Dialog, FieldError, Heading, Input, Label, Link, Modal, ModalOverlay, Text, TextField } from "react-aria-components";
import type { Container, Image } from "../lib/api";
import { compareHref } from "../lib/compare";
import { useActiveKind } from "../lib/engine";
import { formatBytes, formatDate, formatDateTime, formatRelative } from "../lib/format";
import { T, t, useT } from "../lib/i18n";
import {
  checkFor,
  digestGroups,
  imageUpdatesApi,
  leftOutSetting,
  nameList,
  publishedText,
  seconds,
  sizeDelta,
  trustLamp,
  trustSummary,
  undoableFor,
  updateLamp,
  useCosign,
  useImageUpdates,
  useTrust,
  useUpdateActions,
  useUpdateCheck,
  useUpdatePreview,
  type AppliedUpdate,
  type Expected,
  type SeverityCounts,
  type TrustReport,
  type UpdatePreview,
  type UpdateSide,
  type UsedBy,
} from "../lib/imageUpdates";
import { CopyButton, Fact, Facts } from "./DetailLayout";
import { Section } from "./Section";
import { Lamp, type LampSpec } from "./status";
import { Banner, Button, DialogBody, EmptyState, Segmented, SkeletonRows } from "./ui";
import { FormDialog } from "./pageControls";

const SEVERITY_ORDER = ["critical", "high", "medium", "low"] as const;

/** A digest the way IDs are stenciled: the algorithm, then the hex in groups of four. */
export function DigestCode({ digest, length = 16 }: { digest: string; length?: number }) {
  const { algorithm, groups } = digestGroups(digest, length);
  return (
    <span className="code upd-digest" translate="no" title={digest}>
      <span className="upd-digest-alg">{algorithm}</span>
      <span className="visually-hidden">{groups.join("")}</span>
      {groups.map((g, i) => (
        <span key={i} className="code-group" aria-hidden="true">
          {g}
        </span>
      ))}
    </span>
  );
}

/** Severity pills for what an update fixes or brings, leaving out the severities it doesn't touch. */
function SeverityPills({ counts, none }: { counts: SeverityCounts; none: string }) {
  const t = useT();
  const shown = SEVERITY_ORDER.filter((s) => counts[s] > 0);
  if (shown.length === 0 && counts.unknown === 0) return <span className="subtle">{none}</span>;
  const said = (severity: keyof SeverityCounts) =>
    t(
      "imageUpdatesPanel.severity.count",
      { critical: "{{number}} critical", high: "{{number}} high", medium: "{{number}} medium", low: "{{number}} low", other: "{{number}} unrated" },
      { select: severity, number: counts[severity] },
    );
  const pill = (severity: keyof SeverityCounts) => (
    <T
      id="imageUpdatesPanel.severity.pill"
      message={{ critical: "{{number}} Critical", high: "{{number}} High", medium: "{{number}} Medium", low: "{{number}} Low", other: "{{number}} Unrated" }}
      values={{ select: severity, number: <b>{counts[severity]}</b> }}
    />
  );
  const words = [...shown.map((s) => said(s)), ...(counts.unknown ? [said("unknown")] : [])];
  return (
    <span className="sev-counts" role="img" aria-label={words.join(", ")}>
      {shown.map((s) => (
        <span key={s} className="sev-pill" data-sev={s} aria-hidden="true">
          {pill(s)}
        </span>
      ))}
      {counts.unknown > 0 && (
        <span className="sev-pill" data-sev="unknown" aria-hidden="true">
          {pill("unknown")}
        </span>
      )}
    </span>
  );
}

/** One side of the update: its digest, when it was built and what it holds. */
function SidePlate({ label, copyLabel, digest, side }: { label: string; copyLabel: string; digest: string | null; side: UpdateSide | undefined }) {
  const t = useT();
  const built = seconds(side?.created);
  return (
    <div className="cmp-side upd-side" data-copy-scope="">
      <span className="cmp-side-label stencil">{label}</span>
      <span className="cmp-side-name">{digest ? <DigestCode digest={digest} /> : <span className="subtle">{t("imageUpdatesPanel.side.unknown", "Unknown")}</span>}</span>
      <span className="cmp-side-meta muted">
        {side ? (
          <>
            <span className="upd-side-line" title={built != null ? formatDateTime(built) : undefined}>
              {[built != null ? t("imageUpdatesPanel.side.built", "Built {{date}}", { date: formatDate(built) }) : t("imageUpdatesPanel.side.noBuildDate", "Build date not recorded"), side.platform].filter(Boolean).join(" · ")}
            </span>
            <span className="upd-side-line">
              {[
                side.size != null ? formatBytes(side.size) : null,
                t("imageUpdatesPanel.side.layers", { one: "{{count}} layer", other: "{{count}} layers" }, { count: side.layers }),
                side.localOnly ? t("imageUpdatesPanel.side.localOnly", "only on this engine now") : null,
              ]
                .filter(Boolean)
                .join(" · ")}
            </span>
          </>
        ) : (
          <span className="skeleton" style={{ width: "14rem" }} />
        )}
      </span>
      {digest && (
        <span className="cmp-side-change">
          <CopyButton value={digest} label={copyLabel} />
        </span>
      )}
    </div>
  );
}

/** What taking the update changes, as fact tiles that each open Compare. */
function ChangeTiles({ preview, reference, repository, busy }: { preview: UpdatePreview | null; reference: string; repository: string; busy: { packages: boolean; vulnerabilities: boolean } }) {
  const t = useT();
  if (!preview) return <SkeletonRows rows={2} label={t("imageUpdatesPanel.tiles.loading", "Reading both images")} />;
  const compare = (tab: "summary" | "layers") =>
    `${compareHref({ kind: "local", ref: reference }, { kind: "remote", ref: `${repository}@${preview.latest.digest}`, platform: preview.latest.platform })}${tab === "summary" ? "" : `&tab=${tab}`}`;
  const delta = sizeDelta(preview.current.size, preview.latest.size, formatBytes);
  const fresh = preview.layers.changed + preview.layers.added;
  const total = preview.latest.layers;
  const pkg = preview.packages;
  const vulns = preview.vulnerabilities;
  const settings = preview.config.length;
  const waiting = (label: string) => (
    <span className="upd-waiting">
      <span className="skeleton" style={{ width: "6rem" }} />
      <span className="visually-hidden">{label}</span>
    </span>
  );
  return (
    <Facts label={t("imageUpdatesPanel.tiles.label", "What the update changes")}>
      <Fact icon={CloudDownload} label={t("imageUpdatesPanel.download.label", "Download")}>
        <Link className="upd-tile-link" href={compare("layers")}>
          <span className="num">{preview.samePlatform ? t("imageUpdatesPanel.download.nothing", "Nothing") : formatBytes(preview.layers.downloadBytes)}</span>
          <span className="upd-tile-sub muted">
            {preview.samePlatform
              ? t("imageUpdatesPanel.download.samePlatform", "This platform's image didn't change")
              : `${t("imageUpdatesPanel.download.newLayers", { one: "{{fresh}} of {{count}} layer new", other: "{{fresh}} of {{count}} layers new" }, { fresh, count: total })}${delta ? ` · ${delta}` : ""}`}
          </span>
          <span className="visually-hidden">{t("imageUpdatesPanel.download.compare", ", compare layers")}</span>
        </Link>
      </Fact>
      <Fact icon={PackageCheck} label={t("imageUpdatesPanel.packages.label", "Packages")}>
        {pkg ? (
          <Link className="upd-tile-link" href={compare("summary")}>
            <span className="num">{pkg.changed + pkg.added + pkg.removed === 0 ? t("imageUpdatesPanel.noChanges", "No changes") : t("imageUpdatesPanel.packages.changed", "{{count}} changed", { count: pkg.changed })}</span>
            <span className="upd-tile-sub muted">{t("imageUpdatesPanel.packages.addedRemoved", "{{added}} added · {{removed}} removed", { added: pkg.added, removed: pkg.removed })}</span>
            <span className="visually-hidden">{t("imageUpdatesPanel.packages.compare", ", compare packages")}</span>
          </Link>
        ) : busy.packages ? (
          waiting(t("imageUpdatesPanel.packages.reading", "Reading packages"))
        ) : (
          <span className="upd-tile-note subtle" title={preview.packagesNote ?? undefined}>
            {t("imageUpdatesPanel.packages.notKnown", "Not known")}
            <span className="upd-tile-sub">{preview.packagesNote}</span>
          </span>
        )}
      </Fact>
      <Fact icon={BugOff} label={t("imageUpdatesPanel.vulnerabilities.fixed", "Fixed")}>
        {vulns ? (
          <Link className="upd-tile-link" href={compare("summary")}>
            <SeverityPills counts={vulns.fixed} none={t("imageUpdatesPanel.severity.none", "None")} />
            <span className="visually-hidden">{t("imageUpdatesPanel.vulnerabilities.compare", ", compare the images")}</span>
          </Link>
        ) : busy.vulnerabilities ? (
          waiting(t("imageUpdatesPanel.vulnerabilities.scanning", "Scanning"))
        ) : (
          <VulnerabilityNote note={preview.vulnerabilitiesNote} />
        )}
      </Fact>
      <Fact icon={Bug} label={t("imageUpdatesPanel.vulnerabilities.new", "New")}>
        {vulns ? (
          <Link className="upd-tile-link" href={compare("summary")}>
            <SeverityPills counts={vulns.new} none={t("imageUpdatesPanel.severity.none", "None")} />
            <span className="visually-hidden">{t("imageUpdatesPanel.vulnerabilities.compare", ", compare the images")}</span>
          </Link>
        ) : busy.vulnerabilities ? (
          waiting(t("imageUpdatesPanel.vulnerabilities.scanning", "Scanning"))
        ) : (
          <VulnerabilityNote note={preview.vulnerabilitiesNote} />
        )}
      </Fact>
      <Fact icon={FileCog} label={t("imageUpdatesPanel.settings.label", "Settings")}>
        <Link className="upd-tile-link" href={compare("summary")}>
          <span className="num">{settings === 0 ? t("imageUpdatesPanel.noChanges", "No changes") : t("imageUpdatesPanel.settings.changes", { one: "{{count}} change", other: "{{count}} changes" }, { count: settings })}</span>
          {settings > 0 && (
            <span className="upd-tile-sub muted mono truncate" translate="no">
              {preview.config
                .slice(0, 3)
                .map((c) => c.key)
                .join(", ")}
            </span>
          )}
          <span className="visually-hidden">{t("imageUpdatesPanel.settings.compare", ", compare settings")}</span>
        </Link>
      </Fact>
    </Facts>
  );
}

// ───────────── Recreating ─────────────

/** How a container is recreated, as a lamp: through its app, keeping everything, leaving settings out, or not at all. */
function recreationLamp(c: UsedBy): LampSpec {
  if (c.recreation === "app") return { tone: "info", label: t("imageUpdatesPanel.recreate.lampApp", "Through its app"), icon: Layers };
  if (c.recreation === "refused") return { tone: "idle", label: t("imageUpdatesPanel.recreate.lampRefused", "Not recreated"), icon: Ban };
  if (c.leftOut.length === 0) return { tone: "ok", label: t("imageUpdatesPanel.recreate.lampAll", "Keeps everything"), icon: CircleCheck };
  return {
    tone: "warn",
    label: t("imageUpdatesPanel.recreate.lampSome", { one: "{{count}} setting left out", other: "{{count}} settings left out" }, { count: c.leftOut.length }),
    icon: TriangleExclamationPoint,
  };
}

/** The containers Update and Recreate replaces: how each one is recreated, and what one recreated on its own leaves out. */
function RecreateList({ containers }: { containers: UsedBy[] }) {
  const t = useT();
  const how = (c: UsedBy) => {
    switch (c.recreation) {
      case "app":
        return t("imageUpdatesPanel.recreate.app", "{{app}}'s Apply Changes recreates it from the compose file, and it keeps its anonymous volumes.", { app: c.app ?? "" });
      case "refused":
        return t("imageUpdatesPanel.recreate.refused", "It stays on the current image: {{reason}}", { reason: c.problem ?? "" });
      case "alone":
        return c.leftOut.length
          ? t("imageUpdatesPanel.recreate.some", "It keeps its settings, networks, aliases and volumes, anonymous volumes included, except:")
          : t("imageUpdatesPanel.recreate.all", "It keeps every setting, network, alias and volume it was created with, anonymous volumes included.");
    }
  };
  return (
    <Section id="update-recreate" title={t("imageUpdatesPanel.recreate.title", "Containers it recreates")} count={containers.length}>
      <ul className="upd-recreate">
        {containers.map((c) => (
          <li key={c.id} className="upd-recreate-item">
            <span className="upd-recreate-head">
              <Link className="link mono upd-recreate-name" href={`/containers/${encodeURIComponent(c.id)}`} translate="no">
                <span className="truncate" title={c.name}>
                  {c.name}
                </span>
              </Link>
              <Lamp spec={recreationLamp(c)} />
            </span>
            <p className="upd-recreate-how">{how(c)}</p>
            {c.recreation === "alone" && c.leftOut.length > 0 && (
              <ul className="upd-recreate-left" aria-label={t("imageUpdatesPanel.recreate.leftOut", "Left out of {{name}}", { name: c.name })}>
                {c.leftOut.map((o, i) => {
                  const setting = leftOutSetting(o);
                  return (
                    <li key={i}>
                      <Ban size={14} aria-hidden="true" />
                      <span>{setting.text}</span>
                      {setting.flag && (
                        <>
                          {" "}
                          <code className="code upd-recreate-flag" translate="no">
                            {setting.flag}
                          </code>
                        </>
                      )}
                    </li>
                  );
                })}
              </ul>
            )}
          </li>
        ))}
      </ul>
    </Section>
  );
}

function VulnerabilityNote({ note }: { note: string | null }) {
  const t = useT();
  // i18n-ignore: matches the start of the backend's English note, never shown
  const needsScanner = note?.startsWith("Install");
  return (
    <span className="upd-tile-note subtle">
      {needsScanner ? (
        <Link className="link" href="/security">
          {t("imageUpdatesPanel.vulnerabilities.getScanner", "Get a scanner")}
        </Link>
      ) : (
        t("imageUpdatesPanel.vulnerabilities.notCompared", "Not compared")
      )}
      <span className="upd-tile-sub">{note}</span>
    </span>
  );
}

// ───────────── Trust ─────────────

// i18n-ignore-start: the issuers' names
const ISSUERS = [
  { id: "https://token.actions.githubusercontent.com", label: "GitHub Actions" },
  { id: "https://accounts.google.com", label: "Google" },
  { id: "https://gitlab.com", label: "GitLab" },
  { id: "https://login.microsoftonline.com", label: "Microsoft" },
];
// i18n-ignore-end

/** Says whose signature to expect for a repository: an identity and issuer, or a public key. */
function ExpectSignerDialog({ isOpen, onClose, repository, onSubmit }: { isOpen: boolean; onClose: () => void; repository: string; onSubmit: (expected: Expected) => Promise<boolean> }) {
  const t = useT();
  const [kind, setKind] = useState<"keyless" | "key">("keyless");
  const [identity, setIdentity] = useState("");
  const [issuer, setIssuer] = useState(ISSUERS[0].id);
  const [key, setKey] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  return (
    <FormDialog
      isOpen={isOpen}
      onOpenChange={(o) => !o && onClose()}
      title={t("imageUpdatesPanel.expect.title", "Expect a Signer")}
      submitLabel={t("imageUpdatesPanel.expect.submit", "Check Signature")}
      isPending={pending}
      onSubmit={async () => {
        const missing =
          kind === "keyless"
            ? !identity.trim()
              ? t("imageUpdatesPanel.expect.identityMissing", "Enter the identity that signs this image.")
              : !issuer.trim()
                ? t("imageUpdatesPanel.expect.issuerMissing", "Enter its issuer.")
                : null
            : !key.trim()
              ? t("imageUpdatesPanel.expect.keyMissing", "Enter a key file or an https address.")
              : null;
        setError(missing);
        if (missing) return false;
        setPending(true);
        try {
          return await onSubmit(kind === "keyless" ? { kind, identity: identity.trim(), issuer: issuer.trim() } : { kind, key: key.trim() });
        } finally {
          setPending(false);
        }
      }}
    >
      <p className="muted" style={{ margin: 0 }}>
        <T
          id="imageUpdatesPanel.expect.intro"
          message="Quayside checks every image from {{repository}} against this signer from now on. Ask the publisher which identity or key they sign with."
          values={{ repository: <span className="mono">{repository}</span> }}
        />
      </p>
      <Segmented
        label={t("imageUpdatesPanel.expect.kind", "Kind of signature")}
        value={kind}
        onChange={(k) => (setKind(k), setError(null))}
        options={[
          { id: "keyless", label: t("imageUpdatesPanel.expect.keyless", "Keyless") },
          { id: "key", label: t("imageUpdatesPanel.expect.publicKey", "Public Key") },
        ]}
      />
      {kind === "keyless" ? (
        <>
          <TextField className="field" value={identity} onChange={(v) => (setIdentity(v), setError(null))} isInvalid={!!error && !identity.trim()} autoFocus name="signer-identity">
            <Label className="field-label">{t("imageUpdatesPanel.expect.identity", "Identity")}</Label>
            {/* i18n-ignore: an example address */}
            <Input className="input mono" spellCheck={false} autoComplete="off" placeholder="https://github.com/org/repo/.github/workflows/release.yml@refs/heads/main" />
            <Text slot="description" className="field-description">
              {t("imageUpdatesPanel.expect.identityHint", "A workflow address for builds on GitHub Actions, or an email address.")}
            </Text>
            <FieldError className="field-error">{error}</FieldError>
          </TextField>
          <TextField className="field" value={issuer} onChange={(v) => (setIssuer(v), setError(null))} name="signer-issuer">
            <Label className="field-label">{t("imageUpdatesPanel.signer.issuer", "Issuer")}</Label>
            <Input className="input mono" spellCheck={false} autoComplete="off" list="signer-issuers" />
            <datalist id="signer-issuers">
              {ISSUERS.map((i) => (
                <option key={i.id} value={i.id}>
                  {i.label}
                </option>
              ))}
            </datalist>
            <Text slot="description" className="field-description">
              {t("imageUpdatesPanel.expect.issuerHint", "Who vouched for the identity: GitHub Actions, Google, GitLab or Microsoft.")}
            </Text>
          </TextField>
        </>
      ) : (
        <TextField className="field" value={key} onChange={(v) => (setKey(v), setError(null))} isInvalid={!!error} autoFocus name="signer-key">
          <Label className="field-label">{t("imageUpdatesPanel.expect.key", "Public key")}</Label>
          {/* i18n-ignore: an example address */}
          <Input className="input mono" spellCheck={false} autoComplete="off" placeholder="https://example.com/cosign.pub" />
          <Text slot="description" className="field-description">
            {t("imageUpdatesPanel.expect.keyHint", "A .pub file on this computer, or an https address the publisher gives.")}
          </Text>
          <FieldError className="field-error">{error}</FieldError>
        </TextField>
      )}
    </FormDialog>
  );
}

function hostOf(url: string) {
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
}

/** "github.com/org/repo run 123456" for a GitHub Actions run address, or the address. */
function runText(url: string) {
  try {
    const u = new URL(url);
    const m = u.pathname.match(/^\/([^/]+\/[^/]+)\/actions\/runs\/(\d+)/);
    return m ? t("imageUpdatesPanel.trust.runText", "{{repository}} run {{run}}", { repository: m[1], run: m[2] }) : `${u.host}${u.pathname}`;
  } catch {
    return url;
  }
}

/** A field in the Trust panel's grid; long values truncate with the full text on hover. Addresses drop their `https://`. */
function TrustField({ label, value, href, mono = true }: { label: string; value: string | null | undefined; href?: string | null; mono?: boolean }) {
  const t = useT();
  if (!value) return null;
  const shown = value.replace(/^https?:\/\//, "");
  return (
    <div className="summary-field">
      <dt>{label}</dt>
      <dd className={mono ? "mono truncate" : "truncate"} title={value} translate="no">
        {href ? (
          <Link className="link" onPress={() => void openUrl(href)} aria-label={t("imageUpdatesPanel.trust.openField", "{{label}}: {{value}}, opens in your browser", { label, value: shown })}>
            {shown}
          </Link>
        ) : (
          shown
        )}
      </dd>
    </div>
  );
}

/** What's attached to an image, by its kind. */
const attachedKinds = (): Record<string, string> => ({
  sbom: "SBOM",
  provenance: t("imageUpdatesPanel.attachment.provenance", "Provenance"),
  vex: "VEX",
  signature: t("imageUpdatesPanel.attachment.signature", "Signature"),
  other: t("imageUpdatesPanel.attachment.attestation", "Attestation"),
});

/** Who signed the image at `digest`, its provenance and what's attached to it. */
export function TrustPanel({ reference, repository, digest, current, title }: { reference: string; repository: string; digest: string; current: string | null; title: string }) {
  const t = useT();
  const trust = useTrust(reference, digest, current);
  const cosign = useCosign();
  const queryClient = useQueryClient();
  const [expecting, setExpecting] = useState(false);
  const report: TrustReport | null = trust.data ?? null;
  const checking = trust.isFetching;
  const signer = report?.signers[0];
  const provenance = report?.provenance;
  const recheck = () => void trust.refetch();
  const needsCosign = report?.verdict === "notChecked" && !cosign.data?.path;
  const chosen = report?.publisher?.chosen;
  const kinds = attachedKinds();
  const expected = report?.publisher && (
    <span className="mono" translate="no">
      {report.publisher.expected.kind === "keyless" ? report.publisher.expected.identity : report.publisher.expected.key}
    </span>
  );

  const actions = (
    <>
      {needsCosign && (
        <Button size="sm" variant="primary" icon={CloudDownload} isPending={cosign.installing} onPress={() => void cosign.install().then((ok) => ok && recheck())}>
          {t("imageUpdatesPanel.trust.getCosign", "Get cosign")}
        </Button>
      )}
      <Button size="sm" icon={Signature} onPress={() => setExpecting(true)}>
        {chosen ? t("imageUpdatesPanel.trust.changeSigner", "Change Signer…") : t("imageUpdatesPanel.trust.expectSigner", "Expect a Signer…")}
      </Button>
      <Button size="sm" icon={RefreshCw} isPending={checking} onPress={recheck}>
        {t("imageUpdatesPanel.checkAgain", "Check Again")}
      </Button>
    </>
  );

  return (
    <Section id="update-trust" title={title} actions={actions}>
      <div className="trust" aria-busy={checking || undefined}>
        <div className="trust-head">
          <Lamp spec={trustLamp(report, checking && !report)} />
          {report && <span className="trust-summary truncate" title={report.summary}>{trustSummary(report)}</span>}
          {report && <span className="subtle trust-when">{t("imageUpdatesPanel.checked", "checked {{when}}", { when: formatRelative(report.checkedMs / 1000) })}</span>}
        </div>
        {trust.error && (
          <Banner tone="danger" icon={TriangleExclamationPoint} title={t("imageUpdatesPanel.trust.failed", "Couldn't check the signature")}>
            {trust.error.message}
          </Banner>
        )}
        {report?.reason && <p className="trust-reason muted">{report.reason}</p>}
        {report?.publisher && (
          <p className="trust-expected muted">
            {chosen ? (
              <>
                <T id="imageUpdatesPanel.trust.youExpect" message="You expect {{signer}}" values={{ signer: expected }} />{" "}
                <Link
                  className="link"
                  onPress={() =>
                    void imageUpdatesApi.forgetSigner(reference).then(() => queryClient.invalidateQueries({ queryKey: ["imageTrust", reference] }))
                  }
                >
                  {t("imageUpdatesPanel.trust.forget", "Forget")}
                </Link>
              </>
            ) : report.verdict === "verified" ? (
              t("imageUpdatesPanel.trust.publisherSigner", "This is the signer {{publisher}} uses.", { publisher: report.publisher.name })
            ) : (
              <T id="imageUpdatesPanel.trust.expectedFrom" message="Expected from {{publisher}}: {{signer}}" values={{ publisher: report.publisher.name, signer: expected }} />
            )}
          </p>
        )}
        {(signer || provenance) && (
          <dl className="summary-grid trust-grid" aria-label={t("imageUpdatesPanel.trust.details", "Signature details")}>
            <TrustField label={t("imageUpdatesPanel.trust.signedBy", "Signed by")} value={signer?.identity ?? (signer?.key ? t("imageUpdatesPanel.trust.aKey", "A key") : null)} />
            <TrustField label={t("imageUpdatesPanel.signer.issuer", "Issuer")} value={signer?.issuer ? hostOf(signer.issuer) : null} />
            <TrustField label={t("imageUpdatesPanel.trust.signed", "Signed")} value={signer?.signedAt ? formatDateTime(seconds(signer.signedAt)) : null} mono={false} />
            <TrustField
              label={t("imageUpdatesPanel.trust.log", "Transparency log")}
              value={
                signer?.logIndex != null
                  ? signer.log
                    ? t("imageUpdatesPanel.trust.logEntryIn", "Entry {{entry}} in {{log}}", { entry: String(signer.logIndex), log: hostOf(signer.log) })
                    : t("imageUpdatesPanel.trust.logEntry", "Entry {{entry}}", { entry: String(signer.logIndex) })
                  : signer?.log
                    ? hostOf(signer.log)
                    : null
              }
              href={signer?.logUrl}
              mono={false}
            />
            <TrustField label={t("imageUpdatesPanel.trust.builtFrom", "Built from")} value={provenance?.sourceRepository ?? signer?.sourceRepository} href={(provenance?.sourceRepository ?? signer?.sourceRepository)?.startsWith("https://") ? (provenance?.sourceRepository ?? signer?.sourceRepository) : null} />
            <TrustField label={t("imageUpdatesPanel.trust.commit", "Commit")} value={(provenance?.commit ?? signer?.sourceCommit)?.slice(0, 12)} />
            <TrustField label={t("imageUpdatesPanel.trust.builder", "Builder")} value={provenance?.builder} />
            <TrustField label={t("imageUpdatesPanel.trust.buildDate", "Build date")} value={provenance?.built ? formatDateTime(seconds(provenance.built)) : null} mono={false} />
            <TrustField label={t("imageUpdatesPanel.trust.workflowRun", "Workflow run")} value={signer?.run ? runText(signer.run) : null} href={signer?.run} mono={false} />
          </dl>
        )}
        {provenance && (
          <p className="trust-provenance subtle">
            {provenance.verified ? t("imageUpdatesPanel.trust.provenanceChecked", "Provenance is signed by the same signer and checked.") : t("imageUpdatesPanel.trust.provenanceUnsigned", "Provenance from the build, not signed.")}
          </p>
        )}
        {report && report.attached.length > 0 && (
          <ul className="trust-attached" aria-label={t("imageUpdatesPanel.trust.attached", "Attached to the image")}>
            {report.attached.map((a, i) => (
              <li key={i} className="tag" title={a.predicateType ?? undefined}>
                {kinds[a.kind] ?? a.kind}
                {a.signed && (
                  <span className="trust-attached-signed">
                    <ShieldCheck size={12} aria-hidden="true" /> {t("imageUpdatesPanel.trust.attachedSigned", "signed")}
                  </span>
                )}
              </li>
            ))}
          </ul>
        )}
        {!report && checking && <p className="subtle trust-reason">{t("imageUpdatesPanel.trust.checking", "Checking who signed it…")}</p>}
      </div>
      <ExpectSignerDialog
        isOpen={expecting}
        onClose={() => setExpecting(false)}
        repository={repository}
        onSubmit={async (expected) => {
          try {
            const result = await imageUpdatesApi.verify(reference, digest, current, expected, crypto.randomUUID());
            queryClient.setQueryData(["imageTrust", reference, digest], result);
            return true;
          } catch {
            return false;
          }
        }}
      />
    </Section>
  );
}

// ───────────── Rolling back ─────────────

/** Roll Back's question. When the update took save points, it offers to put the data back too. */
function RollBackDialog({ applied, onClose, onRollBack }: { applied: AppliedUpdate | null; onClose: () => void; onRollBack: (applied: AppliedUpdate, restore: boolean) => void }) {
  const t = useT();
  const [restore, setRestore] = useState(false);
  // What it asks about stays while the dialog closes.
  const [shown, setShown] = useState(applied);
  useEffect(() => {
    if (applied) {
      setShown(applied);
      setRestore(false);
    }
  }, [applied]);
  const a = applied ?? shown;
  const [now] = useState(() => Date.now());
  return (
    <ModalOverlay className="modal-overlay" isOpen={applied !== null} onOpenChange={(o) => !o && onClose()} isDismissable>
      <Modal className="modal">
        <Dialog className="dialog" role="alertdialog">
          {({ close }) =>
            a && (
              <>
                <Heading slot="title" className="dialog-title">
                  {t("imageUpdatesPanel.rollBack.title", "Roll back {{reference}}?", { reference: a.reference })}
                </Heading>
                <DialogBody className="upd-rollback">
                  <p>
                    {a.containers.length
                      ? t("imageUpdatesPanel.rollBack.bodyRecreate", "Quayside tags the previous image as {{reference}} again and recreates {{containers}} on it. The newer image stays until you remove it.", {
                          reference: a.reference,
                          containers: nameList(a.containers),
                        })
                      : t("imageUpdatesPanel.rollBack.body", "Quayside tags the previous image as {{reference}} again. The newer image stays until you remove it.", { reference: a.reference })}
                  </p>
                  {a.saved && (
                    <Checkbox className="checkbox upd-tick" isSelected={restore} onChange={setRestore}>
                      {({ isSelected }) => (
                        <>
                          <span className="checkbox-box" aria-hidden="true">
                            {isSelected && <Check size={12} strokeWidth={3} />}
                          </span>
                          <span className="upd-tick-text">
                            <span>{t("imageUpdatesPanel.rollBack.restore", "Put back the data in {{volumes}} from before the update", { volumes: nameList(a.saved!.volumes) })}</span>
                            <span className="subtle">
                              {t("imageUpdatesPanel.rollBack.restoreHint", "From the save point taken {{when}}. What's there now is replaced, and Quayside keeps a save point of it first.", {
                                when: formatRelative(a.atMs / 1000, now),
                              })}
                            </span>
                          </span>
                        </>
                      )}
                    </Checkbox>
                  )}
                </DialogBody>
                <div className="dialog-actions">
                  <Button autoFocus onPress={close}>
                    {t("imageUpdatesPanel.rollBack.cancel", "Cancel")}
                  </Button>
                  <Button
                    variant="primary"
                    icon={RotateCcw}
                    onPress={() => {
                      onRollBack(a, restore && !!a.saved);
                      close();
                    }}
                  >
                    {t("imageUpdatesPanel.rollBack.action", "Roll Back")}
                  </Button>
                </div>
              </>
            )
          }
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

// ───────────── The tab ─────────────

/** The Updates tab: whether a newer image is published under this tag, what it changes, who signed it, and taking it or rolling it back. */
export function ImageUpdates({ image, reference, usedBy }: { image: Image; reference: string; usedBy: Container[] }) {
  const t = useT();
  const engine = useActiveKind();
  const updates = useImageUpdates();
  const { check: runCheck, progress } = useUpdateCheck();
  const check = checkFor(updates.data, image);
  const undoable = undoableFor(updates.data, reference);
  const available = check?.status === "updateAvailable" && !!check.latest;
  const preview = useUpdatePreview(reference, available ? check!.latest : null);
  const actions = useUpdateActions();
  const [rollingBack, setRollingBack] = useState<AppliedUpdate | null>(null);
  const checkingThis = !!progress && (progress.refs === null || progress.refs.includes(reference));
  const [now] = useState(() => Date.now());
  const repository = image.repository ?? reference.replace(/:[^:/]+$/, "");
  const recreating = preview.data?.containers.length ?? usedBy.length;
  const lamp = updateLamp(check, checkingThis, now);
  const recheck = () => void runCheck([reference], true);

  const meta = useMemo(() => {
    if (!check) return null;
    const parts = [check.status === "updateAvailable" ? publishedText(check.published, now) : null, t("imageUpdatesPanel.checked", "checked {{when}}", { when: formatRelative(check.checkedMs / 1000, now) })];
    return parts.filter(Boolean).join(" · ");
  }, [check, now, t]);

  if (updates.isPending) return <SkeletonRows rows={4} label={t("imageUpdatesPanel.loading", "Loading update checks")} />;

  const rollBackDialog = <RollBackDialog applied={rollingBack} onClose={() => setRollingBack(null)} onRollBack={(a, restore) => void actions.rollBack(a, restore)} />;
  const rollBackBanner = undoable && (
    <Banner
      tone="info"
      icon={Undo2}
      title={t("imageUpdatesPanel.rollBack.updated", "Updated {{when}}", { when: formatRelative(undoable.atMs / 1000, now) })}
      actions={
        <Button size="sm" icon={RotateCcw} isPending={actions.pending === reference} onPress={() => setRollingBack(undoable)}>
          {t("imageUpdatesPanel.rollBack.action", "Roll Back")}
        </Button>
      }
    >
      {[
        undoable.containers.length
          ? t("imageUpdatesPanel.rollBack.keptRecreate", "The previous image is kept until {{until}}, so you can go back to it and recreate {{containers}} on it.", {
              until: formatDateTime(undoable.untilMs / 1000),
              containers: undoable.containers.join(", "),
            })
          : t("imageUpdatesPanel.rollBack.kept", "The previous image is kept until {{until}}, so you can go back to it.", { until: formatDateTime(undoable.untilMs / 1000) }),
        undoable.saved ? t("imageUpdatesPanel.rollBack.keptData", "The save point of {{volumes}} taken before the update can put the data back too.", { volumes: nameList(undoable.saved.volumes) }) : null,
      ]
        .filter(Boolean)
        .join(" ")}
    </Banner>
  );

  if (!check) {
    // i18n-ignore: a product name
    const registry = repository.includes("/") && repository.split("/")[0].includes(".") ? repository.split("/")[0] : "Docker Hub";
    return (
      <div className="summary upd">
        {rollBackBanner}
        {rollBackDialog}
        <EmptyState
          title={checkingThis ? t("imageUpdatesPanel.notChecked.checking", "Checking for an update…") : t("imageUpdatesPanel.notChecked.title", "Not checked yet")}
          actions={
            <Button variant="primary" icon={CircleArrowUp} isPending={checkingThis} onPress={recheck}>
              {t("imageUpdatesPanel.notChecked.check", "Check for Updates")}
            </Button>
          }
        >
          <T
            id="imageUpdatesPanel.notChecked.hint"
            message="Quayside asks {{registry}} for the digest of {{reference}} and compares it with this image. Nothing is downloaded."
            values={{ registry, reference: <span className="mono">{reference}</span> }}
          />
        </EmptyState>
      </div>
    );
  }

  return (
    <div className="summary upd">
      <div className="upd-head">
        {lamp && <Lamp spec={lamp.spec} />}
        {meta && <span className="subtle upd-head-meta">{meta}</span>}
        <span className="toolbar-spacer" />
        <div className="detail-actions">
          <Button size="sm" variant={available ? "default" : "quiet"} icon={RefreshCw} isPending={checkingThis} onPress={recheck}>
            {t("imageUpdatesPanel.checkAgain", "Check Again")}
          </Button>
          {available && (
            <>
              <Button size="sm" icon={CloudDownload} isDisabled={!!actions.pending} onPress={() => void actions.update(reference, check.latest, false, [])}>
                {recreating ? t("imageUpdatesPanel.update.imageOnly", "Update Image Only") : t("imageUpdatesPanel.update.image", "Update")}
              </Button>
              {recreating > 0 && (
                <Button
                  size="sm"
                  variant="primary"
                  icon={CircleArrowUp}
                  isPending={actions.pending === reference}
                  isDisabled={!!actions.pending && actions.pending !== reference}
                  onPress={() => void actions.update(reference, check.latest, true, preview.data?.containers.map((c) => c.name) ?? usedBy.map((c) => c.name), preview.data?.containers ?? null)}
                >
                  {t("imageUpdatesPanel.update.recreate", { one: "Update and Recreate {{count}} Container", other: "Update and Recreate {{count}} Containers" }, { count: recreating })}
                </Button>
              )}
            </>
          )}
        </div>
      </div>
      {rollBackBanner}
      {rollBackDialog}
      {check.status === "local" && (
        <p className="eff-note muted">{check.message ?? t("imageUpdatesPanel.local", "This image was built or loaded on this computer, so there's no registry copy to compare it with.")}</p>
      )}
      {(check.status === "notFound" || check.status === "needsSignIn" || check.status === "error") && (
        <Banner
          tone={check.status === "needsSignIn" ? "warn" : "danger"}
          icon={check.status === "needsSignIn" ? KeyRound : TriangleExclamationPoint}
          title={lamp?.title ?? t("imageUpdatesPanel.checkFailed", "Couldn't check this image")}
          actions={
            check.status === "needsSignIn" ? (
              <Link className="link" href="/settings?section=registries">
                {t("imageUpdatesPanel.signIn.action", "Sign In to {{registry}}", { registry: check.registry })}
              </Link>
            ) : undefined
          }
        >
          {check.status === "needsSignIn" ? t("imageUpdatesPanel.signIn.hint", "{{registry}} only answers signed-in requests for this repository.", { registry: check.registry }) : null}
        </Banner>
      )}
      {(check.status === "upToDate" || available) && (
        <div className="cmp-sides upd-sides">
          <SidePlate label={t("imageUpdatesPanel.side.current", "Current")} copyLabel={t("imageUpdatesPanel.side.copyCurrent", "Copy current digest")} digest={check.current} side={preview.data?.current} />
          <ArrowRight size={18} className="cmp-sides-arrow subtle" aria-hidden="true" />
          {available ? (
            <SidePlate label={t("imageUpdatesPanel.side.latest", "Latest")} copyLabel={t("imageUpdatesPanel.side.copyLatest", "Copy latest digest")} digest={check.latest} side={preview.data?.latest} />
          ) : (
            <div className="cmp-side upd-side upd-side-same">
              <span className="cmp-side-label stencil">{t("imageUpdatesPanel.side.latest", "Latest")}</span>
              <span className="cmp-side-name">
                <Lamp spec={{ tone: "ok", label: t("imageUpdatesPanel.side.same", "Same image"), icon: ShieldCheck }} />
              </span>
              <span className="cmp-side-meta muted">{t("imageUpdatesPanel.side.sameHint", "{{registry}} still has this digest under {{tag}}", { registry: check.registry, tag: reference.slice(repository.length + 1) })}</span>
            </div>
          )}
        </div>
      )}
      {available && (
        <>
          {preview.error && (
            <Banner
              tone="danger"
              icon={TriangleExclamationPoint}
              title={t("imageUpdatesPanel.preview.failed", "Couldn't read the update")}
              actions={
                <Button size="sm" onPress={() => void preview.refetch()}>
                  {t("imageUpdatesPanel.preview.retry", "Try Again")}
                </Button>
              }
            >
              {preview.error.message}
            </Banner>
          )}
          {preview.status && !preview.done && <p className="subtle upd-status" role="status">{preview.status}</p>}
          {!preview.error && (
            <ChangeTiles preview={preview.data} reference={reference} repository={repository} busy={{ packages: !preview.packagesDone, vulnerabilities: !preview.vulnerabilitiesDone }} />
          )}
          {!preview.error && !!preview.data?.containers.length && <RecreateList containers={preview.data.containers} />}
        </>
      )}
      {(check.status === "upToDate" || available) && (available ? check.latest : check.current) && (
        <TrustPanel
          key={`${engine}|${available ? check.latest : check.current}`}
          reference={reference}
          repository={repository}
          digest={(available ? check.latest : check.current)!}
          current={available ? check.current : null}
          title={available ? t("imageUpdatesPanel.trust.titleLatest", "Trust (latest)") : t("imageUpdatesPanel.trust.title", "Trust")}
        />
      )}
    </div>
  );
}
