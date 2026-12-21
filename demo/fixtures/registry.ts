/**
 * A registry's view of images for Explore's manifest view: indexes, manifests, configs, and the
 * signatures, SBOMs and attestations that refer to them. Every document is generated from its
 * reference and remembered by digest, so following digests around always lands somewhere real.
 */

import type { OciEntry, Referrer, RegistryBlob, RegistryManifest, RegistryReferrers, TagDetails } from "../../src/lib/api";
import { DAY, isoAgo, rng, sha } from "./util";

const OCI_INDEX = "application/vnd.oci.image.index.v1+json";
const OCI_MANIFEST = "application/vnd.oci.image.manifest.v1+json";
const OCI_CONFIG = "application/vnd.oci.image.config.v1+json";
const OCI_EMPTY = "application/vnd.oci.empty.v1+json";
const LAYER = "application/vnd.oci.image.layer.v1.tar+gzip";
const IN_TOTO = "application/vnd.in-toto+json";
const BUNDLE = "application/vnd.dev.sigstore.bundle.v0.3+json";

type Json = Record<string, unknown>;
interface Stored {
  repository: string;
  text: string;
  manifest?: Omit<RegistryManifest, "registry" | "repository" | "tag" | "digest" | "size" | "verified" | "text">;
}

const documents = new Map<string, Stored>();
const referrers = new Map<string, Referrer[]>();

const entry = (mediaType: string, digest: string, size: number, extra: Partial<OciEntry> = {}): OciEntry => ({
  mediaType,
  kind: mediaType === OCI_INDEX ? "index" : mediaType === OCI_MANIFEST ? "manifest" : mediaType === OCI_CONFIG ? "config" : mediaType === OCI_EMPTY ? "empty" : mediaType === LAYER ? "layer" : "blob",
  digest,
  size,
  platform: null,
  artifactType: null,
  annotations: {},
  describes: null,
  ...extra,
});

const json = (doc: Json) => JSON.stringify(doc);
const descriptor = (e: OciEntry) => ({
  mediaType: e.mediaType,
  digest: e.digest,
  size: e.size,
  ...(e.artifactType ? { artifactType: e.artifactType } : {}),
  ...(e.platform ? { platform: platformJson(e.platform) } : {}),
  ...(Object.keys(e.annotations).length ? { annotations: e.annotations } : {}),
});

function platformJson(label: string) {
  const [os, architecture, variant] = label.split("/");
  return variant ? { architecture, os, variant } : { architecture, os };
}

function blob(repository: string, seed: string, doc: Json): OciEntry & { text: string } {
  const text = json(doc);
  const digest = sha(`blob:${repository}:${seed}`);
  documents.set(digest, { repository, text });
  return { ...entry("", digest, text.length), text };
}

function manifestDoc(repository: string, seed: string, mediaType: string, body: Json, described: Stored["manifest"]): string {
  const digest = sha(`manifest:${repository}:${seed}`);
  documents.set(digest, { repository, text: json({ schemaVersion: 2, mediaType, ...body }), manifest: described });
  return digest;
}

function described(mediaType: string, parts: Partial<NonNullable<Stored["manifest"]>>): NonNullable<Stored["manifest"]> {
  const layers = parts.layers ?? [];
  return {
    mediaType,
    kind: mediaType === OCI_INDEX ? "index" : "manifest",
    artifactType: null,
    manifests: [],
    config: null,
    subject: null,
    annotations: {},
    layersSize: layers.reduce((n, l) => n + l.size, 0),
    ...parts,
    layers,
  };
}

/** A signature that refers to `subject`, stored as a sigstore bundle with an in-toto statement inside. */
function signature(repository: string, subject: OciEntry, created: string): Referrer {
  const statement = { _type: "https://in-toto.io/Statement/v1", subject: [{ name: repository, digest: { sha256: subject.digest.replace("sha256:", "") } }], predicateType: "https://sigstore.dev/cosign/sign/v1", predicate: {} };
  const bundle = blob(repository, `bundle:${subject.digest}`, {
    mediaType: BUNDLE,
    verificationMaterial: { certificate: { rawBytes: "MIIC1zCCAl2gAwIBAgIU…" }, tlogEntries: [{ logIndex: "421337", kindVersion: { kind: "dsse", version: "0.0.1" }, integratedTime: "1766000000" }] },
    dsseEnvelope: { payload: btoa(JSON.stringify(statement)), payloadType: "application/vnd.in-toto+json", signatures: [{ sig: "MEUCIQDx…", keyid: "" }] },
  });
  const empty = entry(OCI_EMPTY, "sha256:44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a", 2);
  const layer = { ...bundle, mediaType: BUNDLE, kind: "blob" as const };
  const annotations = { "dev.sigstore.bundle.content": "dsse-envelope", "dev.sigstore.bundle.predicateType": "https://sigstore.dev/cosign/sign/v1", "org.opencontainers.image.created": created };
  const digest = manifestDoc(
    repository,
    `signature:${subject.digest}`,
    OCI_MANIFEST,
    { artifactType: BUNDLE, config: { ...descriptor(empty), data: "e30=" }, layers: [descriptor(layer)], subject: descriptor(subject), annotations },
    described(OCI_MANIFEST, { artifactType: BUNDLE, config: empty, layers: [layer], subject, annotations }),
  );
  return { ...entry(OCI_MANIFEST, digest, 1013, { artifactType: BUNDLE, annotations }), category: "signature", created, found: "api", tag: null };
}

/** An image index for a tag: three platforms, each with layers and a config, and BuildKit attestations beside amd64. */
function generate(repository: string, tag: string): string {
  const bare = repository.split("/").pop() ?? repository;
  const next = rng(`registry:${repository}:${tag}`);
  const created = isoAgo(2 * DAY + Math.round(next() * 20 * DAY));
  const platforms = ["linux/amd64", "linux/arm64", "linux/arm/v7"];
  const images = platforms.map((platform) => {
    const [os, architecture, variant] = platform.split("/");
    const sizes = [3_600_000, 12_400_000, 28_000_000, 410_000].map((s) => Math.round(s * (0.7 + next() * 0.6)));
    const layers = sizes.map((size, i) => entry(LAYER, sha(`layer:${repository}:${tag}:${platform}:${i}`), size));
    const config = blob(repository, `config:${tag}:${platform}`, {
      architecture,
      os,
      ...(variant ? { variant } : {}),
      created,
      config: { Env: ["PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"], Cmd: [bare], WorkingDir: "/" },
      rootfs: { type: "layers", diff_ids: layers.map((l) => sha(`diff:${l.digest}`)) },
      history: [{ created, created_by: "ADD rootfs.tar.gz / # buildkit" }, { created, created_by: `RUN apk add --no-cache ${bare} # buildkit` }, { created, created_by: `CMD ["${bare}"]`, empty_layer: true }],
    });
    const configEntry = entry(OCI_CONFIG, config.digest, config.size);
    const annotations = { "org.opencontainers.image.created": created, "org.opencontainers.image.source": `https://github.com/example/${bare}`, "org.opencontainers.image.version": tag };
    const digest = manifestDoc(
      repository,
      `${tag}:${platform}`,
      OCI_MANIFEST,
      { config: descriptor(configEntry), layers: layers.map(descriptor), annotations },
      described(OCI_MANIFEST, { config: configEntry, layers, annotations }),
    );
    const size = 400 + layers.length * 180;
    return { entry: entry(OCI_MANIFEST, digest, size, { platform }), created, layers, config: configEntry };
  });

  // BuildKit's SBOM and provenance for amd64, listed in the index rather than as referrers.
  const amd64 = images[0].entry;
  const sbom = blob(repository, `sbom:${tag}`, { _type: "https://in-toto.io/Statement/v0.1", predicateType: "https://spdx.dev/Document", subject: [{ name: `pkg:docker/${repository}@${tag}`, digest: { sha256: amd64.digest.slice(7) } }], predicate: { spdxVersion: "SPDX-2.3", name: `${bare}:${tag}`, packages: [{ name: bare, versionInfo: tag }, { name: "musl", versionInfo: "1.2.5-r1" }, { name: "busybox", versionInfo: "1.36.1-r29" }] } });
  const provenance = blob(repository, `provenance:${tag}`, { _type: "https://in-toto.io/Statement/v0.1", predicateType: "https://slsa.dev/provenance/v0.2", subject: [{ name: `pkg:docker/${repository}@${tag}`, digest: { sha256: amd64.digest.slice(7) } }], predicate: { builder: { id: "https://github.com/example/actions/runs/1" }, buildType: "https://mobyproject.org/buildkit@v1" } });
  const attestationLayers = [
    { ...sbom, mediaType: IN_TOTO, kind: "blob" as const, annotations: { "in-toto.io/predicate-type": "https://spdx.dev/Document" } },
    { ...provenance, mediaType: IN_TOTO, kind: "blob" as const, annotations: { "in-toto.io/predicate-type": "https://slsa.dev/provenance/v0.2" } },
  ];
  const attConfig = blob(repository, `attestation-config:${tag}`, { architecture: "unknown", os: "unknown", config: {}, rootfs: { type: "layers", diff_ids: [] } });
  const attConfigEntry = entry(OCI_CONFIG, attConfig.digest, attConfig.size);
  const attestationDigest = manifestDoc(
    repository,
    `${tag}:attestation`,
    OCI_MANIFEST,
    { config: descriptor(attConfigEntry), layers: attestationLayers.map(descriptor) },
    described(OCI_MANIFEST, { config: attConfigEntry, layers: attestationLayers }),
  );
  const attestation = entry(OCI_MANIFEST, attestationDigest, 838, {
    annotations: { "vnd.docker.reference.digest": amd64.digest, "vnd.docker.reference.type": "attestation-manifest" },
    describes: amd64.digest,
  });
  const listed = [...images.map((i) => i.entry), attestation];
  const index = manifestDoc(
    repository,
    `${tag}:index`,
    OCI_INDEX,
    { manifests: listed.map((e) => ({ ...descriptor(e), ...(e.describes ? { platform: { architecture: "unknown", os: "unknown" } } : {}) })) },
    described(OCI_INDEX, { manifests: listed }),
  );
  const indexEntry = entry(OCI_INDEX, index, 1609);
  referrers.set(index, [signature(repository, indexEntry, created)]);
  referrers.set(amd64.digest, [signature(repository, amd64, created)]);
  tags.set(`${repository}:${tag}`, {
    digest: index,
    platform: "linux/amd64",
    platformDigest: amd64.digest,
    size: images[0].layers.reduce((n, l) => n + l.size, 0),
    created,
    reproducible: false,
    platforms,
  });
  return index;
}

const tags = new Map<string, TagDetails>();

function split(reference: string) {
  const at = reference.indexOf("@");
  if (at >= 0) return { repository: reference.slice(0, at), tag: null, digest: reference.slice(at + 1) };
  const slash = reference.lastIndexOf("/");
  const colon = reference.lastIndexOf(":");
  return colon > slash ? { repository: reference.slice(0, colon), tag: reference.slice(colon + 1), digest: null } : { repository: reference, tag: "latest", digest: null };
}

function indexFor(repository: string, tag: string) {
  return tags.get(`${repository}:${tag}`)?.digest ?? generate(repository, tag);
}

export function registryManifest(reference: string): RegistryManifest {
  const { repository, tag, digest } = split(reference);
  // A digest nobody has opened yet in this session (a pasted link) shows latest's index.
  const resolved = digest && documents.has(digest) ? digest : indexFor(repository, tag ?? "latest");
  const stored = documents.get(resolved)!;
  const host = repository.split("/")[0];
  const registry = repository.includes("/") && /[.:]/.test(host) ? host : "docker.io";
  return {
    registry,
    repository: registry === "docker.io" && !repository.includes("/") ? `library/${repository}` : repository.replace(`${registry}/`, ""),
    tag,
    digest: resolved,
    size: stored.text.length,
    verified: true,
    text: stored.text,
    ...stored.manifest!,
  };
}

export function registryBlob(reference: string): RegistryBlob {
  const { digest } = split(reference);
  const stored = digest ? documents.get(digest) : undefined;
  if (!stored) throw new Error("The registry has no blob with that digest.");
  return { digest: digest!, size: stored.text.length, verified: true, text: stored.text };
}

export function registryReferrers(reference: string, index: string | null): RegistryReferrers {
  const { digest } = split(reference);
  const items = [...(referrers.get(digest ?? "") ?? [])];
  if (index) {
    const parent = documents.get(index)?.manifest;
    for (const e of parent?.manifests ?? []) if (e.describes === digest) items.push({ ...e, category: "attestation", created: null, found: "index", tag: null });
  }
  return { source: "api", items };
}

export function registryTagDetails(reference: string): TagDetails {
  const { repository, tag } = split(reference);
  indexFor(repository, tag ?? "latest");
  return tags.get(`${repository}:${tag ?? "latest"}`)!;
}
