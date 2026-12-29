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
import { formatBytes, pluralize, shortId } from "../lib/format";
import { SortableColumn, TableFrame } from "../lib/list";
import { useUi } from "../lib/ui";
import { Lamp } from "../components/status";
import { useT, type Translate } from "../lib/i18n";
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
const shortName = (repository: string) => repository.replace(/^(quay\.io|mcr\.microsoft\.com|ghcr\.io|docker\.io)\//, "").replace(/^library\//, "");

const MEDIA_LABELS: Record<string, string> = {
  "application/vnd.oci.image.index.v1+json": "OCI index",
  "application/vnd.docker.distribution.manifest.list.v2+json": "Docker manifest list",
  "application/vnd.oci.image.manifest.v1+json": "OCI manifest",
  "application/vnd.docker.distribution.manifest.v2+json": "Docker manifest",
  "application/vnd.oci.image.config.v1+json": "OCI config",
  "application/vnd.docker.container.image.v1+json": "Docker config",
  "application/vnd.oci.empty.v1+json": "Empty",
  "application/vnd.in-toto+json": "in-toto statement",
};

/** A short, readable name for a media type; the full type goes in a tooltip. */
export function mediaLabel(mediaType: string) {
  if (MEDIA_LABELS[mediaType]) return MEDIA_LABELS[mediaType];
  const layer = /^application\/vnd\.(?:oci\.image\.layer\.v1\.tar|docker\.image\.rootfs\.(?:foreign\.)?diff\.tar)(?:[.+](\w+))?/.exec(mediaType);
  if (layer) return layer[1] ? `Layer (${layer[1]})` : "Layer (tar)";
  return mediaType || "Unknown";
}

/** A manifest for a runnable image, rather than an artifact such as a signature or attestation. */
const isImage = (m: RegistryManifest) => m.kind === "index" || (m.config?.kind === "config" && !m.artifactType && m.layers.every((l) => l.kind === "layer"));

function kindLabel(m: RegistryManifest) {
  if (m.kind === "index") return m.mediaType.includes("docker") ? "Manifest list" : "Image index";
  return isImage(m) ? "Image manifest" : "Artifact";
}

const CATEGORIES: Record<ReferrerCategory, { label: string; icon: LucideIcon }> = {
  signature: { label: "Signature", icon: Signature },
  sbom: { label: "SBOM", icon: ScrollText },
  attestation: { label: "Attestation", icon: BadgeCheck },
  other: { label: "Artifact", icon: File },
};

const FOUND: Record<ReferrerFound, string> = {
  api: "Referrers API",
  tagSchema: "Referrers tag",
  cosignTag: "Cosign tag",
  index: "Image index",
};

// ───────────── Links between documents ─────────────

const manifestHref = (repository: string, digest: string, index?: string | null) =>
  `/explore/manifest?ref=${encodeURIComponent(`${repository}@${digest}`)}${index ? `&index=${encodeURIComponent(index)}` : ""}`;
const blobHref = (reference: string, digest: string, mediaType: string) =>
  `/explore/manifest?ref=${encodeURIComponent(reference)}&blob=${encodeURIComponent(digest)}&type=${encodeURIComponent(mediaType)}`;
const filesHref = (repository: string, digest: string, layer: number) => `/explore/files?ref=${encodeURIComponent(`${repository}@${digest}`)}&layer=${layer}`;

/** Where each digest in a document leads: manifests to their view, configs and small blobs to theirs, layers to their files. */
function documentLinks(m: RegistryManifest, repository: string): Map<string, { href: string; label: string }> {
  const links = new Map<string, { href: string; label: string }>();
  const pinned = `${repository}@${m.digest}`;
  for (const e of m.manifests) links.set(e.digest, { href: manifestHref(repository, e.digest, m.kind === "index" ? m.digest : null), label: e.platform ? `Open the ${e.platform} manifest` : "Open this manifest" });
  if (m.subject) links.set(m.subject.digest, { href: manifestHref(repository, m.subject.digest), label: "Open the subject" });
  if (m.config) links.set(m.config.digest, { href: blobHref(pinned, m.config.digest, m.config.mediaType), label: "Open the config" });
  const image = isImage(m);
  m.layers.forEach((l, i) => {
    if (l.kind === "layer" && image) links.set(l.digest, { href: filesHref(repository, m.digest, i + 1), label: `Browse the files in layer ${i + 1}` });
    else if (l.kind !== "layer" && l.size <= MAX_BLOB) links.set(l.digest, { href: blobHref(pinned, l.digest, l.mediaType), label: "Open this blob" });
  });
  return links;
}

const LINKED_KEYS = new Set(["digest", "vnd.docker.reference.digest"]);

function DigestLink({ digest, href, label }: { digest: string; href: string | null; label?: string }) {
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
      <CopyButton value={digest} label="Copy digest" />
    </span>
  );
}

function Verified({ verified }: { verified: boolean }) {
  return verified ? (
    <MetaItem title="Quayside checked that the SHA-256 of what the registry sent matches its digest.">
      <span className="oci-verified">
        <ShieldCheck size={14} aria-hidden="true" /> Verified
      </span>
    </MetaItem>
  ) : (
    <MetaItem title="The registry didn't name a digest to check against, so Quayside computed it from what it sent.">Digest computed</MetaItem>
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

const PLATFORM_COLUMNS: readonly Column<PlatformRow>[] = [
  {
    id: "platform",
    label: "Platform",
    min: 120,
    max: 240,
    grow: 1,
    text: (r) => (r.platform ? `${r.platform}${r.entry.osVersion ? ` ${r.entry.osVersion}` : ""}` : "No platform"),
    render: (r) => (
      <span className="cell-primary">
        <span className="cell-title mono">{r.platform ?? <span className="subtle">No platform</span>}</span>
        {r.entry.osVersion && <OsVersion version={r.entry.osVersion} />}
      </span>
    ),
  },
  { id: "digest", label: "Digest", min: 150, keep: true, text: (r) => r.entry.digest, render: (r) => <DigestLink digest={r.entry.digest} href={r.href} label={r.platform ? `Open the ${r.platform} manifest` : undefined} /> },
  {
    id: "type",
    label: "Type",
    min: 110,
    max: 220,
    hide: 2,
    text: (r) => r.entry.mediaType,
    render: (r) => (
      <span className="muted truncate" title={r.entry.mediaType}>
        {r.entry.artifactType ? mediaLabel(r.entry.artifactType) : mediaLabel(r.entry.mediaType)}
      </span>
    ),
  },
  {
    id: "attested",
    label: "Attestations",
    min: 96,
    hide: 1,
    keep: true,
    render: (r) => (r.attestations ? <span className="muted">{pluralize(r.attestations, "attestation")}</span> : <span className="subtle">—</span>),
  },
  { id: "size", label: "Manifest", className: "col-size", min: 72, hide: 3, keep: true, render: (r) => <span className="muted num">{formatBytes(r.entry.size)}</span> },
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
  return [PLATFORM_COLUMNS[0], column, ...PLATFORM_COLUMNS.slice(1)];
}

interface PartRow {
  id: string;
  href: string | null;
  role: string;
  entry: OciEntry;
}

const PART_COLUMNS: readonly Column<PartRow>[] = [
  { id: "role", label: "Part", min: 96, max: 160, keep: true, text: (r) => r.role, render: (r) => <span className="cell-title">{r.role}</span> },
  { id: "digest", label: "Digest", min: 150, keep: true, text: (r) => r.entry.digest, render: (r) => <DigestLink digest={r.entry.digest} href={r.href} label={r.role} /> },
  {
    id: "type",
    label: "Type",
    min: 110,
    max: 320,
    grow: 1,
    hide: 1,
    text: (r) => r.entry.mediaType,
    render: (r) => {
      const predicate = r.entry.annotations["in-toto.io/predicate-type"];
      return (
        <span className="muted truncate" title={predicate ? `${r.entry.mediaType} · ${predicate}` : r.entry.mediaType}>
          {mediaLabel(r.entry.mediaType)}
          {predicate && ` · ${predicate.replace(/^https?:\/\//, "")}`}
        </span>
      );
    },
  },
  { id: "size", label: "Size", className: "col-size", min: 72, keep: true, render: (r) => <span className="muted num">{formatBytes(r.entry.size)}</span> },
];

interface ReferrerRow {
  id: string;
  href: string | null;
  referrer: Referrer;
}

const REFERRER_COLUMNS: readonly Column<ReferrerRow>[] = [
  {
    id: "kind",
    label: "Kind",
    min: 120,
    keep: true,
    text: (r) => CATEGORIES[r.referrer.category].label,
    render: (r) => {
      const { label, icon: Icon } = CATEGORIES[r.referrer.category];
      return (
        <span className="cell-title oci-category">
          <Icon size={14} aria-hidden="true" />
          {label}
        </span>
      );
    },
  },
  {
    id: "type",
    label: "Artifact type",
    min: 140,
    max: 380,
    grow: 1,
    text: (r) => r.referrer.artifactType ?? r.referrer.mediaType,
    render: (r) => (
      <span className="mono muted truncate" title={r.referrer.artifactType ?? r.referrer.mediaType}>
        {r.referrer.artifactType ?? r.referrer.tag ?? mediaLabel(r.referrer.mediaType)}
      </span>
    ),
  },
  {
    id: "created",
    label: "Created",
    className: "col-created",
    min: 96,
    hide: 2,
    keep: true,
    render: (r) => (
      <span className="muted num" title={r.referrer.created ?? undefined}>
        {r.referrer.created ? new Date(r.referrer.created).toLocaleDateString() : "—"}
      </span>
    ),
  },
  { id: "digest", label: "Digest", min: 150, keep: true, text: (r) => r.referrer.digest, render: (r) => <DigestLink digest={r.referrer.digest} href={r.href} label={`Open this ${CATEGORIES[r.referrer.category].label.toLowerCase()}`} /> },
  { id: "found", label: "Found in", min: 110, hide: 1, keep: true, render: (r) => <span className="muted">{FOUND[r.referrer.found]}</span> },
];

// ───────────── Referrers ─────────────

function ReferrersPanel({ repository, digest, index, what }: { repository: string; digest: string; index: string | null; what: string }) {
  const referrers = useReferrers(repository, digest, index);
  if (referrers.isPending) return <SkeletonRows rows={3} label="Looking for signatures, SBOMs and attestations" />;
  if (referrers.error)
    return (
      <Banner tone="danger" icon={TriangleExclamationPoint} title="Couldn't list what refers to this">
        {referrers.error.message}
      </Banner>
    );
  const { source, items } = referrers.data;
  const how =
    source === "api"
      ? "The registry listed these through its referrers API."
      : source === "tagSchema"
        ? `This registry has no referrers API, so these come from its ${digest.replace(":", "-").slice(0, 19)}… tag, as the OCI spec describes.`
        : null;
  if (items.length === 0)
    return (
      <EmptyState art={<Signature size={36} className="subtle" />} title="Nothing refers to this yet">
        {`No signatures, SBOMs or attestations point at this ${what}.`} {source === null && "The registry has no referrers API, and no fallback tag or cosign tags either."}
      </EmptyState>
    );
  const rows = items.map((r) => ({ id: r.digest, href: manifestHref(repository, r.digest), referrer: r }));
  const signed = items.some((r) => r.category === "signature");
  return (
    <div className="oci-stack">
      {how && <p className="muted oci-note">{how}</p>}
      {signed && (
        <p className="muted oci-note">
          Quayside lists and shows signatures but doesn't check them against a key or identity. To verify one, run <code className="mono">cosign verify</code> or{" "}
          <code className="mono">notation verify</code> with the signer's key or certificate identity.
        </p>
      )}
      <DataTable name="explore-referrers" label={`Signatures, SBOMs and attestations for ${what}`} columns={REFERRER_COLUMNS} rows={rows} />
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
  const [params] = useSearchParams();
  const reference = params.get("ref") ?? "";
  const blob = params.get("blob");
  if (!reference) {
    return (
      <div className="page">
        <EmptyState title="Choose an image to inspect">Open a repository in Explore, then choose View Manifest on one of its tags.</EmptyState>
      </div>
    );
  }
  // Keyed, so moving between documents starts each one fresh (their tabs and tables differ).
  return blob ? <BlobPage key={`${reference} ${blob}`} reference={reference} digest={blob} mediaType={params.get("type") ?? ""} /> : <ManifestPage key={reference} reference={reference} />;
}

function Crumbs({ repository, current, parent }: { repository: string; current: string; parent?: { label: string; href: string } }) {
  return (
    <div className="detail-crumbs">
      <Breadcrumbs className="breadcrumbs">
        <Breadcrumb>
          <Link href="/explore">Explore</Link>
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
  const focus = useDetailFocus();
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
  const links = useMemo(() => (m ? documentLinks(m, repository) : new Map<string, { href: string; label: string }>()), [m, repository]);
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
  const t = useT();
  const platformColumns = useMemo(() => (windowsHost ? withFit(windowsHost, t) : PLATFORM_COLUMNS), [windowsHost, t]);

  const crumb = tag ?? shortId(asked ?? "");
  if (manifest.error)
    return (
      <div className="page page-detail">
        <Crumbs repository={repository} current={crumb} />
        <Banner
          tone="danger"
          icon={TriangleExclamationPoint}
          title={`Couldn't read ${shortName(repository)}${tag ? `:${tag}` : ""} from the registry`}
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
  const what = m ? kindLabel(m).toLowerCase() : "manifest";
  const created = m?.annotations["org.opencontainers.image.created"];
  const source = m?.annotations["org.opencontainers.image.source"];
  const revision = m?.annotations["org.opencontainers.image.revision"];
  const base = m?.annotations["org.opencontainers.image.base.name"];
  const attestationsFor = (digest: string) => m?.manifests.filter((e) => e.describes === digest).length ?? 0;
  const platformRows: PlatformRow[] = (m?.manifests ?? []).filter((e) => !e.describes).map((e) => ({ id: e.digest, href: links.get(e.digest)?.href ?? null, platform: e.platform, entry: e, attestations: attestationsFor(e.digest) }));
  const partRows: PartRow[] = m
    ? [
        ...(m.config ? [{ id: `config:${m.config.digest}`, href: links.get(m.config.digest)?.href ?? null, role: "Config", entry: m.config }] : []),
        ...m.layers.map((l, i) => ({ id: `layer:${i}`, href: links.get(l.digest)?.href ?? null, role: `${l.kind === "layer" ? "Layer" : "Blob"} ${i + 1}`, entry: l })),
      ]
    : [];

  return (
    <div className="page page-detail" data-focus={focus.expanded || undefined}>
      <Crumbs repository={repository} current={crumb} parent={index ? { label: shortId(index), href: manifestHref(repository, index) } : undefined} />
      <Collapsible collapsed={focus.expanded}>
        <DetailHeader
          title={
            <span className="image-title">
              <span>{shortName(repository)}</span>
              <RefChip tag={tag} digest={asked} />
            </span>
          }
          status={
            <>
              <span>{registryLabel(repository)}</span>
              {m && <MetaItem>{kindLabel(m)}</MetaItem>}
              {m && isIndex && <MetaItem>{pluralize(platformRows.length, "platform")}</MetaItem>}
              {m && !isIndex && <MetaItem>{pluralize(m.layers.length, image ? "layer" : "blob")}</MetaItem>}
              {m && !isIndex && m.layersSize > 0 && <MetaItem>{image ? `${formatBytes(m.layersSize)} compressed` : formatBytes(m.layersSize)}</MetaItem>}
              {m && <Verified verified={m.verified} />}
            </>
          }
          actions={
            m && image ? (
              <>
                <Button icon={FolderTree} onPress={() => navigate(`/explore/files?ref=${encodeURIComponent(isIndex ? reference : pinned)}`)}>
                  Browse Files
                </Button>
                <Button variant="primary" icon={Download} onPress={() => (pull(engine, tag ? reference : pinned), setActivityOpen(true))}>
                  Pull
                </Button>
              </>
            ) : null
          }
        />
        {m ? (
          <Facts label={`About this ${what}`}>
            <Fact icon={Fingerprint} label="Digest" wide action={<CopyButton value={m.digest} label="Copy digest" />}>
              <span className="mono truncate fact-line" title={m.digest} translate="no">
                {m.digest}
              </span>
            </Fact>
            <Fact icon={Braces} label="Media type" wide={m.mediaType.length > 36}>
              <span className="mono truncate fact-line" title={m.mediaType} translate="no">
                {m.mediaType}
              </span>
            </Fact>
            {m.artifactType && (
              <Fact icon={Package} label="Artifact type" wide={m.artifactType.length > 36}>
                <span className="mono truncate fact-line" title={m.artifactType} translate="no">
                  {m.artifactType}
                </span>
              </Fact>
            )}
            {m.subject && (
              <Fact icon={Link2} label="Refers to" action={<CopyButton value={m.subject.digest} label="Copy digest" />}>
                <Link className="cell-link mono" href={manifestHref(repository, m.subject.digest)}>
                  {shortId(m.subject.digest)}
                </Link>
              </Fact>
            )}
            {created && (
              <Fact icon={Calendar} label="Created">
                <span title={created}>{new Date(created).toLocaleString()}</span>
              </Fact>
            )}
            {base && (
              <Fact icon={Package} label="Based on" wide={base.length > 28}>
                <span className="mono truncate fact-line" title={base} translate="no">
                  {base}
                </span>
              </Fact>
            )}
            {source && (
              <Fact icon={Code} label="Source" wide={source.length > 36}>
                {/^https?:\/\//.test(source) ? (
                  <Link className="link truncate fact-line" onPress={() => void openUrl(source.split("#")[0])} aria-label={`Open source at ${source}`}>
                    {source.replace(/^https?:\/\/(www\.)?/, "")}
                  </Link>
                ) : (
                  <span className="mono truncate fact-line">{source}</span>
                )}
              </Fact>
            )}
            {revision && (
              <Fact icon={GitCommitHorizontal} label="Revision" action={<CopyButton value={revision} label="Copy revision" />}>
                <span className="mono" title={revision}>
                  {revision.slice(0, 12)}
                </span>
              </Fact>
            )}
          </Facts>
        ) : (
          <SkeletonRows rows={2} label="Reading from the registry" />
        )}
      </Collapsible>

      {m && (
        <Tabs className="tabs" selectedKey={view} onSelectionChange={(k: Key) => setParams((p) => (p.set("view", String(k)), p), { replace: true })}>
          <div className="tabs-bar">
            <TabList className="tab-list" aria-label="Manifest views">
              {isIndex ? (
                <Tab key="platforms" id="platforms" className="tab">
                  Platforms
                </Tab>
              ) : (
                <Tab key="contents" id="contents" className="tab">
                  {image ? "Layers" : "Contents"}
                </Tab>
              )}
              <Tab id="referrers" className="tab">
                Referrers{referrerCount ? ` (${referrerCount})` : ""}
              </Tab>
              <Tab id="json" className="tab">
                JSON
              </Tab>
            </TabList>
            <FocusToggle expanded={focus.expanded} onToggle={focus.toggle} />
          </div>
          {isIndex ? (
            <TabPanel key="platforms" id="platforms" className="tab-panel">
              {platformRows.length ? (
                <DataTable name="explore-platforms" label={`Platforms in ${shortName(repository)}`} columns={platformColumns} rows={platformRows} />
              ) : (
                <EmptyState title="No platforms listed">This index doesn't list any manifests.</EmptyState>
              )}
            </TabPanel>
          ) : (
            <TabPanel key="contents" id="contents" className="tab-panel">
              {partRows.length ? (
                <DataTable name="explore-parts" label={`What this ${what} is made of`} columns={PART_COLUMNS} rows={partRows} />
              ) : (
                <EmptyState title="Nothing listed">This manifest has no config or layers.</EmptyState>
              )}
            </TabPanel>
          )}
          <TabPanel id="referrers" className="tab-panel">
            <ReferrersPanel repository={repository} digest={m.digest} index={index} what={what} />
          </TabPanel>
          <TabPanel id="json" className="tab-panel">
            <JsonView text={m.text} label={`The ${what} as JSON`} link={linker} copied={`Copied the ${what} as JSON`} />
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
  const label = config ? "Config" : (MEDIA_LABELS[mediaType] ?? "Blob");
  const statement = useMemo(() => (b?.text ? decodeStatement(b.text) : null), [b]);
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
            <span title={mediaType}>{config ? "Config" : mediaLabel(mediaType)}</span>
            {b && <MetaItem>{formatBytes(b.size)}</MetaItem>}
            {b && <Verified verified={b.verified} />}
          </>
        }
      />
      <Facts label={`About this ${label.toLowerCase()}`}>
        <Fact icon={Fingerprint} label="Digest" wide action={<CopyButton value={digest} label="Copy digest" />}>
          <span className="mono truncate fact-line" title={digest} translate="no">
            {digest}
          </span>
        </Fact>
        {mediaType && (
          <Fact icon={Braces} label="Media type" wide={mediaType.length > 36}>
            <span className="mono truncate fact-line" title={mediaType} translate="no">
              {mediaType}
            </span>
          </Fact>
        )}
      </Facts>
      {blob.error ? (
        <Banner tone="danger" icon={TriangleExclamationPoint} title="Couldn't read this blob">
          {blob.error.message}
        </Banner>
      ) : !b ? (
        <SkeletonRows rows={8} label="Reading from the registry" />
      ) : b.text === null ? (
        <EmptyState art={<File size={36} className="subtle" />} title="This blob isn't text">
          {`It's ${formatBytes(b.size)} of binary data${mediaType ? ` (${mediaType})` : ""}, so there's nothing to show here. Its digest is verified.`}
        </EmptyState>
      ) : statement ? (
        <Tabs className="tabs" selectedKey={view} onSelectionChange={(k: Key) => setParams((p) => (p.set("view", String(k)), p), { replace: true })}>
          <div className="tabs-bar">
            <TabList className="tab-list" aria-label="Blob views">
              <Tab id="statement" className="tab">
                Statement
              </Tab>
              <Tab id="json" className="tab">
                Envelope
              </Tab>
            </TabList>
          </div>
          <TabPanel id="statement" className="tab-panel">
            <JsonView text={statement} label="The decoded statement as JSON" copied="Copied the statement as JSON" />
          </TabPanel>
          <TabPanel id="json" className="tab-panel">
            <JsonView text={b.text} label={`The ${label.toLowerCase()} as JSON`} copied="Copied the envelope as JSON" />
          </TabPanel>
        </Tabs>
      ) : json ? (
        <JsonView text={b.text} label={`The ${label.toLowerCase()} as JSON`} copied={`Copied the ${label.toLowerCase()} as JSON`} />
      ) : (
        <pre className="json" tabIndex={0} aria-label={`The ${label.toLowerCase()} as text`} translate="no">
          {b.text}
        </pre>
      )}
    </div>
  );
}
