import { useQuery } from "@tanstack/react-query";
import {
  BadgeCheck,
  Braces,
  Download,
  File,
  Fingerprint,
  FolderTree,
  GitCommitHorizontal,
  Link2,
  type LucideIcon,
  Package,
  ScrollText,
  ShieldCheck,
  Signature,
  Tag,
  TriangleExclamationPoint,
  Calendar,
  Code,
} from "lucide-react";
import { useCallback, useMemo, type ReactNode } from "react";
import { Breadcrumb, Breadcrumbs, Cell, Link, Row, Tab, Table, TableBody, TableHeader, TabList, TabPanel, Tabs, type Key } from "react-aria-components";
import { useNavigate, useSearchParams } from "react-router";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Collapsible, FocusToggle, useDetailFocus } from "../components/DetailFocus";
import { CopyButton, DetailHeader, Fact, Facts, MetaItem } from "../components/DetailLayout";
import { JsonView, type JsonLinker } from "../components/Inspect";
import { Banner, Button, EmptyState, SkeletonRows } from "../components/ui";
import { RunDoctorButton } from "../components/DoctorButton";
import { imageTarget } from "../lib/doctorLinks";
import { api, type OciEntry, type Referrer, type ReferrerCategory, type ReferrerFound, type RegistryManifest } from "../lib/api";
import { useActivity } from "../lib/activity";
import { type ColumnSpec, useColumnLayout } from "../lib/columns";
import { useActiveKind } from "../lib/engine";
import { formatBytes, formatDate, formatDateTime, shortId } from "../lib/format";
import { SortableColumn, TableFrame } from "../lib/list";
import { useUi } from "../lib/ui";
import { Lamp } from "../components/status";
import { T, useT, type Translate } from "../lib/i18n";
import { buildOf, fit, fitLamp, fitWord, useWindowsHost, useWindowsOn, type HostFit } from "../lib/windowsContainers";

/** Blobs the view opens whole; matches `MAX_BLOB` in layers/oci.rs. */
const MAX_BLOB = 4 << 20;

/** `ghcr.io/owner/app:1.0` → repository and tag; `alpine@sha256:…` → repository and digest. */
export function parseReference(reference: string) {
  const at = reference.indexOf("@");
  if (at >= 0) return { repository: reference.slice(0, at), tag: null, digest: reference.slice(at + 1) };
  const slash = reference.lastIndexOf("/");
  const colon = reference.lastIndexOf(":");
  return colon > slash ? { repository: reference.slice(0, colon), tag: reference.slice(colon + 1), digest: null } : { repository: reference, tag: "latest", digest: null };
}

// Registries by their names.
// i18n-ignore-start
const REGISTRY_LABELS: [string, string][] = [
  ["quay.io/", "Quay"],
  ["mcr.microsoft.com/", "Microsoft"],
  ["ghcr.io/", "GitHub"],
];
function registryLabel(repository: string) {
  const known = REGISTRY_LABELS.find(([prefix]) => repository.startsWith(prefix))?.[1];
  const host = repository.split("/")[0];
  return known ?? (repository.includes("/") && /[.:]/.test(host) && host !== "docker.io" ? host : "Docker Hub");
}
// i18n-ignore-end
const shortName = (repository: string) => repository.replace(/^(quay\.io|mcr\.microsoft\.com|ghcr\.io|docker\.io)\//, "").replace(/^library\//, "");

type MediaKind = "ociIndex" | "dockerList" | "ociManifest" | "dockerManifest" | "ociConfig" | "dockerConfig" | "empty" | "statement";

const MEDIA_KINDS: Partial<Record<string, MediaKind>> = {
  "application/vnd.oci.image.index.v1+json": "ociIndex",
  "application/vnd.docker.distribution.manifest.list.v2+json": "dockerList",
  "application/vnd.oci.image.manifest.v1+json": "ociManifest",
  "application/vnd.docker.distribution.manifest.v2+json": "dockerManifest",
  "application/vnd.oci.image.config.v1+json": "ociConfig",
  "application/vnd.docker.container.image.v1+json": "dockerConfig",
  "application/vnd.oci.empty.v1+json": "empty",
  "application/vnd.in-toto+json": "statement",
};

/** A short, readable name for a media type; the full type goes in a tooltip. */
export function mediaLabel(t: Translate, mediaType: string) {
  switch (MEDIA_KINDS[mediaType]) {
    case "ociIndex":
      return t("explore.manifest.media.ociIndex", "OCI index");
    case "dockerList":
      return t("explore.manifest.media.dockerList", "Docker manifest list");
    case "ociManifest":
      return t("explore.manifest.media.ociManifest", "OCI manifest");
    case "dockerManifest":
      return t("explore.manifest.media.dockerManifest", "Docker manifest");
    case "ociConfig":
      return t("explore.manifest.media.ociConfig", "OCI config");
    case "dockerConfig":
      return t("explore.manifest.media.dockerConfig", "Docker config");
    case "empty":
      return t("explore.manifest.media.empty", "Empty");
    case "statement":
      return t("explore.manifest.media.statement", "in-toto statement");
  }
  const layer = /^application\/vnd\.(?:oci\.image\.layer\.v1\.tar|docker\.image\.rootfs\.(?:foreign\.)?diff\.tar)(?:[.+](\w+))?/.exec(mediaType);
  if (layer) return t("explore.manifest.media.layer", "Layer ({{format}})", { format: layer[1] ?? "tar" });
  return mediaType || t("explore.manifest.media.unknown", "Unknown");
}

/** A manifest for a runnable image, rather than an artifact such as a signature or attestation. */
const isImage = (m: RegistryManifest) => m.kind === "index" || (m.config?.kind === "config" && !m.artifactType && m.layers.every((l) => l.kind === "layer"));

/** What a document is, for the messages that name it: a manifest list, an image index or manifest, or an artifact. */
type DocumentKind = "list" | "index" | "image" | "artifact" | "manifest";
function documentKind(m: RegistryManifest | undefined): DocumentKind {
  if (!m) return "manifest";
  if (m.kind === "index") return m.mediaType.includes("docker") ? "list" : "index";
  return isImage(m) ? "image" : "artifact";
}

function kindLabel(t: Translate, m: RegistryManifest) {
  switch (documentKind(m)) {
    case "list":
      return t("explore.manifest.kind.list", "Manifest list");
    case "index":
      return t("explore.manifest.kind.index", "Image index");
    case "image":
      return t("explore.manifest.kind.image", "Image manifest");
    default:
      return t("explore.manifest.kind.artifact", "Artifact");
  }
}

const CATEGORY_ICONS: Record<ReferrerCategory, LucideIcon> = { signature: Signature, sbom: ScrollText, attestation: BadgeCheck, other: File };

function categoryLabel(t: Translate, category: ReferrerCategory) {
  switch (category) {
    case "signature":
      return t("explore.manifest.category.signature", "Signature");
    case "sbom":
      return "SBOM"; // i18n-ignore: an abbreviation, the same in every language
    case "attestation":
      return t("explore.manifest.category.attestation", "Attestation");
    default:
      return t("explore.manifest.category.artifact", "Artifact");
  }
}

function foundLabel(t: Translate, found: ReferrerFound) {
  switch (found) {
    case "api":
      return t("explore.manifest.found.api", "Referrers API");
    case "tagSchema":
      return t("explore.manifest.found.tagSchema", "Referrers tag");
    case "cosignTag":
      return t("explore.manifest.found.cosignTag", "Cosign tag");
    case "index":
      return t("explore.manifest.found.index", "Image index");
  }
}

// ───────────── Links between documents ─────────────

const manifestHref = (repository: string, digest: string, index?: string | null) =>
  `/explore/manifest?ref=${encodeURIComponent(`${repository}@${digest}`)}${index ? `&index=${encodeURIComponent(index)}` : ""}`;
const blobHref = (reference: string, digest: string, mediaType: string) =>
  `/explore/manifest?ref=${encodeURIComponent(reference)}&blob=${encodeURIComponent(digest)}&type=${encodeURIComponent(mediaType)}`;
const filesHref = (repository: string, digest: string, layer: number) => `/explore/files?ref=${encodeURIComponent(`${repository}@${digest}`)}&layer=${layer}`;

/** Where each digest in a document leads: manifests to their view, configs and small blobs to theirs, layers to their files. */
function documentLinks(t: Translate, m: RegistryManifest, repository: string): Map<string, { href: string; label: string }> {
  const links = new Map<string, { href: string; label: string }>();
  const pinned = `${repository}@${m.digest}`;
  for (const e of m.manifests)
    links.set(e.digest, {
      href: manifestHref(repository, e.digest, m.kind === "index" ? m.digest : null),
      label: e.platform ? t("explore.manifest.link.platform", "Open the {{platform}} manifest", { platform: e.platform }) : t("explore.manifest.link.manifest", "Open this manifest"),
    });
  if (m.subject) links.set(m.subject.digest, { href: manifestHref(repository, m.subject.digest), label: t("explore.manifest.link.subject", "Open the subject") });
  if (m.config) links.set(m.config.digest, { href: blobHref(pinned, m.config.digest, m.config.mediaType), label: t("explore.manifest.link.config", "Open the config") });
  const image = isImage(m);
  m.layers.forEach((l, i) => {
    if (l.kind === "layer" && image) links.set(l.digest, { href: filesHref(repository, m.digest, i + 1), label: t("explore.manifest.link.layerFiles", "Browse the files in layer {{n}}", { n: i + 1 }) });
    else if (l.kind !== "layer" && l.size <= MAX_BLOB) links.set(l.digest, { href: blobHref(pinned, l.digest, l.mediaType), label: t("explore.manifest.link.blob", "Open this blob") });
  });
  return links;
}

const LINKED_KEYS = new Set(["digest", "vnd.docker.reference.digest"]);

function DigestLink({ digest, href, label }: { digest: string; href: string | null; label?: string }) {
  const t = useT();
  return (
    <span className="oci-digest">
      {href ? (
        <Link className="cell-link mono" href={href} aria-label={label ? `${label}, ${shortId(digest)}` : undefined}>
          {shortId(digest)}
        </Link>
      ) : (
        <span className="mono" title={digest}>
          {shortId(digest)}
        </span>
      )}
      <CopyButton value={digest} label={t("explore.manifest.digestLink.copyDigest", "Copy digest")} />
    </span>
  );
}

function Verified({ verified }: { verified: boolean }) {
  const t = useT();
  return verified ? (
    <MetaItem title={t("explore.manifest.verified.quaysideCheckedSha256", "Quayside checked that the SHA-256 of what the registry sent matches its digest.")}>
      <span className="oci-verified">
        <ShieldCheck size={14} aria-hidden="true" /> {t("explore.manifest.verified.verified", "Verified")}
      </span>
    </MetaItem>
  ) : (
    <MetaItem title={t("explore.manifest.verified.registryDidntNameDigest", "The registry didn't name a digest to check against, so Quayside computed it from what it sent.")}>{t("explore.manifest.verified.digestComputed", "Digest computed")}</MetaItem>
  );
}

// ───────────── Tables ─────────────

type Column<T> = ColumnSpec & { id: string; label: string; className?: string; render: (row: T) => ReactNode; text?: (row: T) => string };

function DataTable<T extends { id: string; href: string | null }>({ name, label, columns, rows }: { name: string; label: string; columns: readonly Column<T>[]; rows: T[] }) {
  const navigate = useNavigate();
  const layout = useColumnLayout(name, columns, rows);
  return (
    <TableFrame ref={layout.ref} {...layout.containerProps}>
      <Table
        aria-label={label}
        className="table"
        onRowAction={(key) => {
          const href = rows.find((r) => r.id === key)?.href;
          if (href) navigate(href);
        }}
      >
        <TableHeader columns={layout.columns} dependencies={[layout.columnProps]}>
          {(col) => (
            <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className} allowsSorting={false} isRowHeader={col.id === columns[0].id}>
              {col.label}
            </SortableColumn>
          )}
        </TableHeader>
        <TableBody items={rows} dependencies={[layout.columns]}>
          {(row) => (
            <Row id={row.id} columns={layout.columns} className="react-aria-Row">
              {(col) => <Cell textValue={col.text?.(row)}>{col.render(row)}</Cell>}
            </Row>
          )}
        </TableBody>
      </Table>
    </TableFrame>
  );
}

interface PlatformRow {
  id: string;
  href: string | null;
  platform: string | null;
  entry: OciEntry;
  attestations: number;
}

const platformColumnsFor = (t: Translate): readonly Column<PlatformRow>[] => [
  {
    id: "platform",
    label: t("explore.manifest.platforms.column.platform", "Platform"),
    min: 120,
    max: 240,
    grow: 1,
    text: (r) => (r.platform ? `${r.platform}${r.entry.osVersion ? ` ${r.entry.osVersion}` : ""}` : t("explore.manifest.platforms.none", "No platform")),
    render: (r) => (
      <span className="cell-primary">
        <span className="cell-title mono">{r.platform ?? <span className="subtle">{t("explore.manifest.platforms.none", "No platform")}</span>}</span>
        {r.entry.osVersion && <OsVersion version={r.entry.osVersion} />}
      </span>
    ),
  },
  {
    id: "digest",
    label: t("explore.manifest.platforms.column.digest", "Digest"),
    min: 150,
    keep: true,
    text: (r) => r.entry.digest,
    render: (r) => <DigestLink digest={r.entry.digest} href={r.href} label={r.platform ? t("explore.manifest.link.platform", "Open the {{platform}} manifest", { platform: r.platform }) : undefined} />,
  },
  {
    id: "type",
    label: t("explore.manifest.platforms.column.type", "Type"),
    min: 110,
    max: 220,
    hide: 2,
    text: (r) => r.entry.mediaType,
    render: (r) => (
      <span className="muted truncate" title={r.entry.mediaType}>
        {r.entry.artifactType ? mediaLabel(t, r.entry.artifactType) : mediaLabel(t, r.entry.mediaType)}
      </span>
    ),
  },
  {
    id: "attested",
    label: t("explore.manifest.platforms.column.attestations", "Attestations"),
    min: 96,
    hide: 1,
    keep: true,
    render: (r) =>
      r.attestations ? (
        <span className="muted">{t("explore.manifest.platforms.attestations", { one: "{{count}} attestation", other: "{{count}} attestations" }, { count: r.attestations })}</span>
      ) : (
        <span className="subtle">—</span>
      ),
  },
  { id: "size", label: t("explore.manifest.platforms.column.size", "Manifest"), className: "col-size", min: 72, hide: 3, keep: true, render: (r) => <span className="muted num">{formatBytes(r.entry.size)}</span> },
];

/** A Windows platform's build, under its name. */
function OsVersion({ version }: { version: string }) {
  const t = useT();
  return (
    <span className="cell-sub mono" title={t("explore.manifest.windowsBuild", "The Windows build this image is for")}>
      {version}
    </span>
  );
}

/** How a Windows platform's image runs on this PC; null for the others, which run on the Linux engines. */
function platformFit(h: HostFit, r: PlatformRow) {
  const [os, arch] = (r.platform ?? "").split("/");
  return os === "windows" ? fit(h.host, os, arch ?? null, buildOf(r.entry.osVersion)) : null;
}

/** With Windows containers on, whether each platform's image runs on this PC joins after Platform. */
function withFit(h: HostFit, t: Translate): readonly Column<PlatformRow>[] {
  const column: Column<PlatformRow> = {
    id: "fit",
    label: t("explore.manifest.runsHere", "Runs Here"),
    min: 112,
    max: 200,
    keep: true,
    text: (r) => {
      const f = platformFit(h, r);
      return f ? `${fitWord(f.fit, h.hyperv)}. ${f.reason}` : t("explore.manifest.notWindows", "Not a Windows image");
    },
    render: (r) => {
      const f = platformFit(h, r);
      return f ? (
        <span className="update-cell" title={f.reason}>
          <Lamp spec={fitLamp(f.fit, h.hyperv)} />
        </span>
      ) : (
        <span className="subtle">—</span>
      );
    },
  };
  const columns = platformColumnsFor(t);
  return [columns[0], column, ...columns.slice(1)];
}

interface PartRow {
  id: string;
  href: string | null;
  role: string;
  entry: OciEntry;
}

const partColumnsFor = (t: Translate): readonly Column<PartRow>[] => [
  { id: "role", label: t("explore.manifest.parts.column.part", "Part"), min: 96, max: 160, keep: true, text: (r) => r.role, render: (r) => <span className="cell-title">{r.role}</span> },
  { id: "digest", label: t("explore.manifest.parts.column.digest", "Digest"), min: 150, keep: true, text: (r) => r.entry.digest, render: (r) => <DigestLink digest={r.entry.digest} href={r.href} label={r.role} /> },
  {
    id: "type",
    label: t("explore.manifest.parts.column.type", "Type"),
    min: 110,
    max: 320,
    grow: 1,
    hide: 1,
    text: (r) => r.entry.mediaType,
    render: (r) => {
      const predicate = r.entry.annotations["in-toto.io/predicate-type"];
      return (
        <span className="muted truncate" title={predicate ? `${r.entry.mediaType} · ${predicate}` : r.entry.mediaType}>
          {mediaLabel(t, r.entry.mediaType)}
          {predicate && ` · ${predicate.replace(/^https?:\/\//, "")}`}
        </span>
      );
    },
  },
  { id: "size", label: t("explore.manifest.parts.column.size", "Size"), className: "col-size", min: 72, keep: true, render: (r) => <span className="muted num">{formatBytes(r.entry.size)}</span> },
];

interface ReferrerRow {
  id: string;
  href: string | null;
  referrer: Referrer;
}

const referrerColumnsFor = (t: Translate): readonly Column<ReferrerRow>[] => [
  {
    id: "kind",
    label: t("explore.manifest.referrers.column.kind", "Kind"),
    min: 120,
    keep: true,
    text: (r) => categoryLabel(t, r.referrer.category),
    render: (r) => {
      const Icon = CATEGORY_ICONS[r.referrer.category];
      return (
        <span className="cell-title oci-category">
          <Icon size={14} aria-hidden="true" />
          {categoryLabel(t, r.referrer.category)}
        </span>
      );
    },
  },
  {
    id: "type",
    label: t("explore.manifest.referrers.column.type", "Artifact type"),
    min: 140,
    max: 380,
    grow: 1,
    text: (r) => r.referrer.artifactType ?? r.referrer.mediaType,
    render: (r) => (
      <span className="mono muted truncate" title={r.referrer.artifactType ?? r.referrer.mediaType}>
        {r.referrer.artifactType ?? r.referrer.tag ?? mediaLabel(t, r.referrer.mediaType)}
      </span>
    ),
  },
  {
    id: "created",
    label: t("explore.manifest.referrers.column.created", "Created"),
    className: "col-created",
    min: 96,
    hide: 2,
    keep: true,
    render: (r) => (
      <span className="muted num" title={r.referrer.created ?? undefined}>
        {r.referrer.created ? formatDate(Date.parse(r.referrer.created) / 1000) : "—"}
      </span>
    ),
  },
  {
    id: "digest",
    label: t("explore.manifest.referrers.column.digest", "Digest"),
    min: 150,
    keep: true,
    text: (r) => r.referrer.digest,
    render: (r) => (
      <DigestLink
        digest={r.referrer.digest}
        href={r.href}
        label={t("explore.manifest.referrers.open", { signature: "Open this signature", sbom: "Open this sbom", attestation: "Open this attestation", other: "Open this artifact" }, { select: r.referrer.category })}
      />
    ),
  },
  { id: "found", label: t("explore.manifest.referrers.column.found", "Found in"), min: 110, hide: 1, keep: true, render: (r) => <span className="muted">{foundLabel(t, r.referrer.found)}</span> },
];

// ───────────── Referrers ─────────────

function ReferrersPanel({ repository, digest, index, kind }: { repository: string; digest: string; index: string | null; kind: DocumentKind }) {
  const t = useT();
  const referrers = useReferrers(repository, digest, index);
  const columns = useMemo(() => referrerColumnsFor(t), [t]);
  if (referrers.isPending) return <SkeletonRows rows={3} label={t("explore.manifest.referrersPanel.lookingSignaturesSbomsAttestations", "Looking for signatures, SBOMs and attestations")} />;
  if (referrers.error)
    return (
      <Banner tone="danger" icon={TriangleExclamationPoint} title={t("explore.manifest.referrersPanel.couldntListWhatRefers", "Couldn't list what refers to this")}>
        {referrers.error.message}
      </Banner>
    );
  const { source, items } = referrers.data;
  const how =
    source === "api"
      ? t("explore.manifest.referrersPanel.registryListedThroughReferrers", "The registry listed these through its referrers API.")
      : source === "tagSchema"
        ? t("explore.manifest.referrersPanel.registryHasNoReferrersApi", "This registry has no referrers API, so these come from its {{tag}}… tag, as the OCI spec describes.", { tag: digest.replace(":", "-").slice(0, 19) })
        : null;
  if (items.length === 0)
    return (
      <EmptyState art={<Signature size={36} className="subtle" />} title={t("explore.manifest.referrersPanel.nothingRefersYet", "Nothing refers to this yet")}>
        {t(
          "explore.manifest.referrersPanel.none",
          {
            list: "No signatures, SBOMs or attestations point at this manifest list.",
            index: "No signatures, SBOMs or attestations point at this image index.",
            image: "No signatures, SBOMs or attestations point at this image manifest.",
            artifact: "No signatures, SBOMs or attestations point at this artifact.",
            other: "No signatures, SBOMs or attestations point at this manifest.",
          },
          { select: kind },
        )}{" "}
        {source === null && t("explore.manifest.referrersPanel.registryHasNoReferrers", "The registry has no referrers API, and no fallback tag or cosign tags either.")}
      </EmptyState>
    );
  const rows = items.map((r) => ({ id: r.digest, href: manifestHref(repository, r.digest), referrer: r }));
  const signed = items.some((r) => r.category === "signature");
  return (
    <div className="oci-stack">
      {how && <p className="muted oci-note">{how}</p>}
      {signed && (
        <p className="muted oci-note">
          <T
            id="explore.manifest.referrersPanel.unverified"
            message="Quayside lists and shows signatures but doesn't check them against a key or identity. To verify one, run {{cosign}} or {{notation}} with the signer's key or certificate identity."
            values={{
              // i18n-ignore-start: commands
              cosign: <code className="mono">cosign verify</code>,
              notation: <code className="mono">notation verify</code>,
              // i18n-ignore-end
            }}
          />
        </p>
      )}
      <DataTable
        name="explore-referrers"
        label={t(
          "explore.manifest.referrersPanel.tableFor",
          {
            list: "Signatures, SBOMs and attestations for manifest list",
            index: "Signatures, SBOMs and attestations for image index",
            image: "Signatures, SBOMs and attestations for image manifest",
            artifact: "Signatures, SBOMs and attestations for artifact",
            other: "Signatures, SBOMs and attestations for manifest",
          },
          { select: kind },
        )}
        columns={columns}
        rows={rows}
      />
    </div>
  );
}

function useReferrers(repository: string, digest: string, index: string | null) {
  return useQuery({
    enabled: !!digest,
    queryKey: ["registry", "referrers", repository, digest, index],
    queryFn: () => api.registryReferrers(`${repository}@${digest}`, index),
    staleTime: 5 * 60_000,
    retry: false,
  });
}

// ───────────── The page ─────────────

/** A registry document by tag or digest: an index, a manifest, or (with `blob`) a config or other small blob. */
export function ExploreManifestPage() {
  const t = useT();
  const [params] = useSearchParams();
  const reference = params.get("ref") ?? "";
  const blob = params.get("blob");
  if (!reference) {
    return (
      <div className="page">
        <EmptyState title={t("explore.manifest.chooseImageInspect", "Choose an image to inspect")}>{t("explore.manifest.openRepositoryExploreChoose", "Open a repository in Explore, then choose View Manifest on one of its tags.")}</EmptyState>
      </div>
    );
  }
  // Keyed, so moving between documents starts each one fresh (their tabs and tables differ).
  return blob ? <BlobPage key={`${reference} ${blob}`} reference={reference} digest={blob} mediaType={params.get("type") ?? ""} /> : <ManifestPage key={reference} reference={reference} />;
}

function Crumbs({ repository, current, parent }: { repository: string; current: string; parent?: { label: string; href: string } }) {
  const t = useT();
  return (
    <div className="detail-crumbs">
      <Breadcrumbs className="breadcrumbs">
        <Breadcrumb>
          <Link href="/explore">{t("explore.manifest.crumbs.explore", "Explore")}</Link>
        </Breadcrumb>
        <Breadcrumb>
          <Link href={`/explore/repo?name=${encodeURIComponent(repository)}&tab=tags`}>{shortName(repository)}</Link>
        </Breadcrumb>
        {parent && (
          <Breadcrumb>
            <Link href={parent.href}>{parent.label}</Link>
          </Breadcrumb>
        )}
        <Breadcrumb>
          <Link aria-current="page">{current}</Link>
        </Breadcrumb>
      </Breadcrumbs>
    </div>
  );
}

function RefChip({ tag, digest }: { tag: string | null; digest: string | null }) {
  return tag ? (
    <span className="image-tag mono">
      <Tag size={12} aria-hidden="true" />
      {tag}
    </span>
  ) : (
    <span className="image-tag mono" title={digest ?? undefined}>
      <Fingerprint size={12} aria-hidden="true" />
      {shortId(digest ?? "")}
    </span>
  );
}

function ManifestPage({ reference }: { reference: string }) {
  const [params, setParams] = useSearchParams();
  const navigate = useNavigate();
  const focus = useDetailFocus("", "view");
  const engine = useActiveKind();
  const { pull } = useActivity();
  const { setActivityOpen } = useUi();
  const { repository, tag, digest: asked } = parseReference(reference);
  const index = params.get("index");
  const manifest = useQuery({
    queryKey: ["registry", "manifest", reference],
    queryFn: () => api.registryManifest(reference),
    staleTime: asked ? Infinity : 5 * 60_000,
    retry: false,
  });
  const m = manifest.data;
  const t = useT();
  const links = useMemo(() => (m ? documentLinks(t, m, repository) : new Map<string, { href: string; label: string }>()), [t, m, repository]);
  const linker = useCallback<JsonLinker>(
    (value, key) => {
      const target = key && LINKED_KEYS.has(key) ? links.get(value) : undefined;
      return target ? (
        <Link className="json-link" href={target.href} aria-label={`${value}, ${target.label}`}>
          {value}
        </Link>
      ) : null;
    },
    [links],
  );
  // Referrers load with the page so the tab can say how many there are.
  const referrers = useReferrers(repository, m?.digest ?? "", index);
  const referrerCount = m && referrers.data ? referrers.data.items.length : null;
  const windowsHost = useWindowsHost(useWindowsOn()).data;
  const platformColumns = useMemo(() => (windowsHost ? withFit(windowsHost, t) : platformColumnsFor(t)), [windowsHost, t]);
  const partColumns = useMemo(() => partColumnsFor(t), [t]);

  const crumb = tag ?? shortId(asked ?? "");
  if (manifest.error)
    return (
      <div className="page page-detail">
        <Crumbs repository={repository} current={crumb} />
        <Banner
          tone="danger"
          icon={TriangleExclamationPoint}
          title={
            tag
              ? t("explore.manifest.manifestPage.couldntReadTag", "Couldn't read {{repository}}:{{tag}} from the registry", { repository: shortName(repository), tag })
              : t("explore.manifest.manifestPage.couldntRead", "Couldn't read {{repository}} from the registry", { repository: shortName(repository) })
          }
          actions={<RunDoctorButton target={imageTarget(repository)} message={manifest.error.message} />}
        >
          {manifest.error.message}
        </Banner>
      </div>
    );

  const isIndex = m?.kind === "index";
  const image = !!m && isImage(m);
  const pinned = m ? `${repository}@${m.digest}` : reference;
  const defaultView = isIndex ? "platforms" : "contents";
  const view = params.get("view") ?? defaultView;
  const kind = documentKind(m);
  const created = m?.annotations["org.opencontainers.image.created"];
  const source = m?.annotations["org.opencontainers.image.source"];
  const revision = m?.annotations["org.opencontainers.image.revision"];
  const base = m?.annotations["org.opencontainers.image.base.name"];
  const attestationsFor = (digest: string) => m?.manifests.filter((e) => e.describes === digest).length ?? 0;
  const platformRows: PlatformRow[] = (m?.manifests ?? []).filter((e) => !e.describes).map((e) => ({ id: e.digest, href: links.get(e.digest)?.href ?? null, platform: e.platform, entry: e, attestations: attestationsFor(e.digest) }));
  const partRows: PartRow[] = m
    ? [
        ...(m.config ? [{ id: `config:${m.config.digest}`, href: links.get(m.config.digest)?.href ?? null, role: t("explore.manifest.manifestPage.config", "Config"), entry: m.config }] : []),
        ...m.layers.map((l, i) => ({
          id: `layer:${i}`,
          href: links.get(l.digest)?.href ?? null,
          role: l.kind === "layer" ? t("explore.manifest.manifestPage.layerN", "Layer {{n}}", { n: i + 1 }) : t("explore.manifest.manifestPage.blobN", "Blob {{n}}", { n: i + 1 }),
          entry: l,
        })),
      ]
    : [];

  return (
    <div className="page page-detail" data-focus={focus.expanded || undefined}>
      <Crumbs repository={repository} current={crumb} parent={index ? { label: shortId(index), href: manifestHref(repository, index) } : undefined} />
      <Collapsible collapsed={focus.expanded}>
        <DetailHeader
          subject={tag ? `${shortName(repository)}:${tag}` : `${shortName(repository)}@${crumb}`}
          title={
            <span className="image-title">
              <span>{shortName(repository)}</span>
              <RefChip tag={tag} digest={asked} />
            </span>
          }
          status={
            <>
              <span>{registryLabel(repository)}</span>
              {m && <MetaItem>{kindLabel(t, m)}</MetaItem>}
              {m && isIndex && <MetaItem>{t("explore.manifest.manifestPage.platformCount", { one: "{{count}} platform", other: "{{count}} platforms" }, { count: platformRows.length })}</MetaItem>}
              {m && !isIndex && (
                <MetaItem>
                  {image
                    ? t("explore.manifest.manifestPage.layerCount", { one: "{{count}} layer", other: "{{count}} layers" }, { count: m.layers.length })
                    : t("explore.manifest.manifestPage.blobCount", { one: "{{count}} blob", other: "{{count}} blobs" }, { count: m.layers.length })}
                </MetaItem>
              )}
              {m && !isIndex && m.layersSize > 0 && <MetaItem>{image ? t("explore.manifest.manifestPage.compressed", "{{size}} compressed", { size: formatBytes(m.layersSize) }) : formatBytes(m.layersSize)}</MetaItem>}
              {m && <Verified verified={m.verified} />}
            </>
          }
          actions={
            m && image ? (
              <>
                <Button icon={FolderTree} onPress={() => navigate(`/explore/files?ref=${encodeURIComponent(isIndex ? reference : pinned)}`)}>
                  {t("explore.manifest.manifestPage.browseFiles", "Browse Files")}
                </Button>
                <Button variant="primary" icon={Download} onPress={() => (pull(engine, tag ? reference : pinned), setActivityOpen(true))}>
                  {t("explore.manifest.manifestPage.pull", "Pull")}
                </Button>
              </>
            ) : null
          }
        />
        {m ? (
          <Facts
            label={t(
              "explore.manifest.manifestPage.about",
              { list: "About this manifest list", index: "About this image index", image: "About this image manifest", artifact: "About this artifact", other: "About this manifest" },
              { select: kind },
            )}
          >
            <Fact icon={Fingerprint} label={t("explore.manifest.manifestPage.digest", "Digest")} wide action={<CopyButton value={m.digest} label={t("explore.manifest.manifestPage.copyDigest", "Copy digest")} />}>
              <span className="mono truncate fact-line" title={m.digest} translate="no">
                {m.digest}
              </span>
            </Fact>
            <Fact icon={Braces} label={t("explore.manifest.manifestPage.mediaType", "Media type")} wide={m.mediaType.length > 36}>
              <span className="mono truncate fact-line" title={m.mediaType} translate="no">
                {m.mediaType}
              </span>
            </Fact>
            {m.artifactType && (
              <Fact icon={Package} label={t("explore.manifest.manifestPage.artifactType", "Artifact type")} wide={m.artifactType.length > 36}>
                <span className="mono truncate fact-line" title={m.artifactType} translate="no">
                  {m.artifactType}
                </span>
              </Fact>
            )}
            {m.subject && (
              <Fact icon={Link2} label={t("explore.manifest.manifestPage.refers", "Refers to")} action={<CopyButton value={m.subject.digest} label={t("explore.manifest.manifestPage.copyDigest", "Copy digest")} />}>
                <Link className="cell-link mono" href={manifestHref(repository, m.subject.digest)}>
                  {shortId(m.subject.digest)}
                </Link>
              </Fact>
            )}
            {created && (
              <Fact icon={Calendar} label={t("explore.manifest.manifestPage.created", "Created")}>
                <span title={created}>{formatDateTime(Date.parse(created) / 1000)}</span>
              </Fact>
            )}
            {base && (
              <Fact icon={Package} label={t("explore.manifest.manifestPage.basedOn", "Based on")} wide={base.length > 28}>
                <span className="mono truncate fact-line" title={base} translate="no">
                  {base}
                </span>
              </Fact>
            )}
            {source && (
              <Fact icon={Code} label={t("explore.manifest.manifestPage.source", "Source")} wide={source.length > 36}>
                {/^https?:\/\//.test(source) ? (
                  <Link className="link truncate fact-line" onPress={() => void openUrl(source.split("#")[0])} aria-label={t("explore.manifest.manifestPage.openSource", "Open source at {{source}}", { source })}>
                    {source.replace(/^https?:\/\/(www\.)?/, "")}
                  </Link>
                ) : (
                  <span className="mono truncate fact-line">{source}</span>
                )}
              </Fact>
            )}
            {revision && (
              <Fact icon={GitCommitHorizontal} label={t("explore.manifest.manifestPage.revision", "Revision")} action={<CopyButton value={revision} label={t("explore.manifest.manifestPage.copyRevision", "Copy revision")} />}>
                <span className="mono" title={revision}>
                  {revision.slice(0, 12)}
                </span>
              </Fact>
            )}
          </Facts>
        ) : (
          <SkeletonRows rows={2} label={t("explore.manifest.manifestPage.readingRegistry", "Reading from the registry")} />
        )}
      </Collapsible>

      {m && (
        <Tabs className="tabs" selectedKey={view} onSelectionChange={(k: Key) => setParams((p) => (p.set("view", String(k)), p), { replace: true })}>
          <div className="tabs-bar">
            <TabList className="tab-list" aria-label={t("explore.manifest.manifestPage.manifestViews", "Manifest views")}>
              {isIndex ? (
                <Tab key="platforms" id="platforms" className="tab">
                  {t("explore.manifest.manifestPage.tab.platforms", "Platforms")}
                </Tab>
              ) : (
                <Tab key="contents" id="contents" className="tab">
                  {image ? t("explore.manifest.manifestPage.layers", "Layers") : t("explore.manifest.manifestPage.contents", "Contents")}
                </Tab>
              )}
              <Tab id="referrers" className="tab">
                {referrerCount ? t("explore.manifest.manifestPage.tab.referrersCount", "Referrers ({{count}})", { count: referrerCount }) : t("explore.manifest.manifestPage.tab.referrers", "Referrers")}
              </Tab>
              <Tab id="json" className="tab">
                {/* i18n-ignore: a format's name */}
                JSON
              </Tab>
            </TabList>
            <FocusToggle expanded={focus.expanded} onToggle={focus.toggle} />
          </div>
          {isIndex ? (
            <TabPanel key="platforms" id="platforms" className="tab-panel">
              {platformRows.length ? (
                <DataTable name="explore-platforms" label={t("explore.manifest.manifestPage.platformsIn", "Platforms in {{repository}}", { repository: shortName(repository) })} columns={platformColumns} rows={platformRows} />
              ) : (
                <EmptyState title={t("explore.manifest.manifestPage.noPlatformsListed", "No platforms listed")}>{t("explore.manifest.manifestPage.indexDoesntListAny", "This index doesn't list any manifests.")}</EmptyState>
              )}
            </TabPanel>
          ) : (
            <TabPanel key="contents" id="contents" className="tab-panel">
              {partRows.length ? (
                <DataTable
                  name="explore-parts"
                  label={t(
                    "explore.manifest.manifestPage.madeOf",
                    {
                      list: "What this manifest list is made of",
                      index: "What this image index is made of",
                      image: "What this image manifest is made of",
                      artifact: "What this artifact is made of",
                      other: "What this manifest is made of",
                    },
                    { select: kind },
                  )}
                  columns={partColumns}
                  rows={partRows}
                />
              ) : (
                <EmptyState title={t("explore.manifest.manifestPage.nothingListed", "Nothing listed")}>{t("explore.manifest.manifestPage.manifestHasNoConfig", "This manifest has no config or layers.")}</EmptyState>
              )}
            </TabPanel>
          )}
          <TabPanel id="referrers" className="tab-panel">
            <ReferrersPanel repository={repository} digest={m.digest} index={index} kind={kind} />
          </TabPanel>
          <TabPanel id="json" className="tab-panel">
            <JsonView
              text={m.text}
              label={t(
                "explore.manifest.manifestPage.json",
                { list: "The manifest list as JSON", index: "The image index as JSON", image: "The image manifest as JSON", artifact: "The artifact as JSON", other: "The manifest as JSON" },
                { select: kind },
              )}
              link={linker}
              copied={t(
                "explore.manifest.manifestPage.copiedJson",
                { list: "Copied the manifest list as JSON", index: "Copied the image index as JSON", image: "Copied the image manifest as JSON", artifact: "Copied the artifact as JSON", other: "Copied the manifest as JSON" },
                { select: kind },
              )}
            />
          </TabPanel>
        </Tabs>
      )}
    </div>
  );
}

// ───────────── Blobs ─────────────

interface Envelope {
  payloadType?: string;
  payload?: string;
}

/** The statement inside a DSSE envelope (in-toto attestations) or a sigstore bundle, decoded. */
export function decodeStatement(text: string): string | null {
  try {
    const doc = JSON.parse(text) as Envelope & { dsseEnvelope?: Envelope };
    const envelope = doc.dsseEnvelope ?? doc;
    if (typeof envelope.payload !== "string" || !envelope.payloadType?.includes("json")) return null;
    const bytes = Uint8Array.from(atob(envelope.payload), (c) => c.charCodeAt(0));
    const decoded = new TextDecoder().decode(bytes);
    JSON.parse(decoded);
    return decoded;
  } catch {
    return null;
  }
}

function BlobPage({ reference, digest, mediaType }: { reference: string; digest: string; mediaType: string }) {
  const t = useT();
  const [params, setParams] = useSearchParams();
  const { repository, tag, digest: parent } = parseReference(reference);
  const blob = useQuery({
    queryKey: ["registry", "blob", repository, digest],
    queryFn: () => api.registryBlob(`${repository}@${digest}`),
    staleTime: Infinity,
    retry: false,
  });
  const b = blob.data;
  const config = mediaType.includes("config") || mediaType.includes("container.image");
  // What the blob is, for the messages that name it.
  const kind = config ? "config" : (MEDIA_KINDS[mediaType] ?? "blob");
  const label = config ? t("explore.manifest.blobPage.config", "Config") : MEDIA_KINDS[mediaType] ? mediaLabel(t, mediaType) : t("explore.manifest.blobPage.blob", "Blob");
  const statement = useMemo(() => (b?.text ? decodeStatement(b.text) : null), [b]);
  const blobJson = t(
    "explore.manifest.blobPage.json",
    {
      config: "The config as JSON",
      ociIndex: "The oci index as JSON",
      dockerList: "The docker manifest list as JSON",
      ociManifest: "The oci manifest as JSON",
      dockerManifest: "The docker manifest as JSON",
      empty: "The empty as JSON",
      statement: "The in-toto statement as JSON",
      other: "The blob as JSON",
    },
    { select: kind },
  );
  const view = params.get("view") ?? (statement ? "statement" : "json");
  const json = useMemo(() => {
    if (!b?.text) return false;
    try {
      JSON.parse(b.text);
      return true;
    } catch {
      return false;
    }
  }, [b]);

  return (
    <div className="page page-detail">
      <Crumbs repository={repository} parent={{ label: tag ?? shortId(parent ?? ""), href: `/explore/manifest?ref=${encodeURIComponent(reference)}` }} current={label} />
      <DetailHeader
        subject={`${shortName(repository)}@${shortId(digest)}`}
        title={
          <span className="image-title">
            <span>{shortName(repository)}</span>
            <span className="image-tag mono" title={digest}>
              <Fingerprint size={12} aria-hidden="true" />
              {shortId(digest)}
            </span>
          </span>
        }
        status={
          <>
            <span title={mediaType}>{config ? t("explore.manifest.blobPage.config", "Config") : mediaLabel(t, mediaType)}</span>
            {b && <MetaItem>{formatBytes(b.size)}</MetaItem>}
            {b && <Verified verified={b.verified} />}
          </>
        }
      />
      <Facts
        label={t(
          "explore.manifest.blobPage.about",
          {
            config: "About this config",
            ociIndex: "About this oci index",
            dockerList: "About this docker manifest list",
            ociManifest: "About this oci manifest",
            dockerManifest: "About this docker manifest",
            empty: "About this empty",
            statement: "About this in-toto statement",
            other: "About this blob",
          },
          { select: kind },
        )}
      >
        <Fact icon={Fingerprint} label={t("explore.manifest.blobPage.digest", "Digest")} wide action={<CopyButton value={digest} label={t("explore.manifest.blobPage.copyDigest", "Copy digest")} />}>
          <span className="mono truncate fact-line" title={digest} translate="no">
            {digest}
          </span>
        </Fact>
        {mediaType && (
          <Fact icon={Braces} label={t("explore.manifest.blobPage.mediaType", "Media type")} wide={mediaType.length > 36}>
            <span className="mono truncate fact-line" title={mediaType} translate="no">
              {mediaType}
            </span>
          </Fact>
        )}
      </Facts>
      {blob.error ? (
        <Banner tone="danger" icon={TriangleExclamationPoint} title={t("explore.manifest.blobPage.couldntReadBlob", "Couldn't read this blob")}>
          {blob.error.message}
        </Banner>
      ) : !b ? (
        <SkeletonRows rows={8} label={t("explore.manifest.blobPage.readingRegistry", "Reading from the registry")} />
      ) : b.text === null ? (
        <EmptyState art={<File size={36} className="subtle" />} title={t("explore.manifest.blobPage.blobIsntText", "This blob isn't text")}>
          {mediaType
            ? t("explore.manifest.blobPage.binaryOfType", "It's {{size}} of binary data ({{mediaType}}), so there's nothing to show here. Its digest is verified.", { size: formatBytes(b.size), mediaType })
            : t("explore.manifest.blobPage.binary", "It's {{size}} of binary data, so there's nothing to show here. Its digest is verified.", { size: formatBytes(b.size) })}
        </EmptyState>
      ) : statement ? (
        <Tabs className="tabs" selectedKey={view} onSelectionChange={(k: Key) => setParams((p) => (p.set("view", String(k)), p), { replace: true })}>
          <div className="tabs-bar">
            <TabList className="tab-list" aria-label={t("explore.manifest.blobPage.blobViews", "Blob views")}>
              <Tab id="statement" className="tab">
                {t("explore.manifest.blobPage.statement", "Statement")}
              </Tab>
              <Tab id="json" className="tab">
                {t("explore.manifest.blobPage.envelope", "Envelope")}
              </Tab>
            </TabList>
          </div>
          <TabPanel id="statement" className="tab-panel">
            <JsonView text={statement} label={t("explore.manifest.blobPage.decodedStatementJson", "The decoded statement as JSON")} copied={t("explore.manifest.blobPage.copiedStatementJson", "Copied the statement as JSON")} />
          </TabPanel>
          <TabPanel id="json" className="tab-panel">
            <JsonView text={b.text} label={blobJson} copied={t("explore.manifest.blobPage.copiedEnvelopeJson", "Copied the envelope as JSON")} />
          </TabPanel>
        </Tabs>
      ) : json ? (
        <JsonView
          text={b.text}
          label={blobJson}
          copied={t(
            "explore.manifest.blobPage.copiedJson",
            {
              config: "Copied the config as JSON",
              ociIndex: "Copied the oci index as JSON",
              dockerList: "Copied the docker manifest list as JSON",
              ociManifest: "Copied the oci manifest as JSON",
              dockerManifest: "Copied the docker manifest as JSON",
              empty: "Copied the empty as JSON",
              statement: "Copied the in-toto statement as JSON",
              other: "Copied the blob as JSON",
            },
            { select: kind },
          )}
        />
      ) : (
        <pre
          className="json"
          tabIndex={0}
          aria-label={t(
            "explore.manifest.blobPage.text",
            {
              config: "The config as text",
              ociIndex: "The oci index as text",
              dockerList: "The docker manifest list as text",
              ociManifest: "The oci manifest as text",
              dockerManifest: "The docker manifest as text",
              empty: "The empty as text",
              statement: "The in-toto statement as text",
              other: "The blob as text",
            },
            { select: kind },
          )}
          translate="no"
        >
          {b.text}
        </pre>
      )}
    </div>
  );
}
