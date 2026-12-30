/**
 * Image updates you can inspect, verify and roll back (docs/specs/w1-image-updates-trust.md): update
 * checks, previews, signature checks, cosign, and taking or rolling back an update, answered from
 * memory so every action works in the demo. Without a scenario nothing has been checked yet.
 */
import type { Image, PackageChange, PullProgress } from "../../../src/lib/api";
import type {
  AppliedUpdate,
  CheckEvent,
  CheckSummary,
  CosignStatus,
  Expected,
  ImageUpdates,
  PreviewEvent,
  TrustReport,
  UpdateCheck,
  UpdateEvent,
  UpdateOutcome,
  UpdatePreview,
  UpdateSide,
  UsedBy,
} from "../../../src/lib/imageUpdates";
import { extraImages, images, imageDigest, type BuiltImage } from "../images";
import { job, sender, type Handler } from "../plumbing";
import { DAY, HOUR, MIN, hex, isoAgo, msAgo, sha } from "../util";
import { containerId, onLinux, onMac, scenario } from "../world";

const id = "w1-image-updates-trust";

export const scenarios = {
  [id]: "Images checked two hours ago: updates for postgres:17-alpine, nginx:1.29-alpine and cgr.dev/chainguard/nginx, the rest up to date or built here. Chainguard's update is signed and verified; the Docker Official Images carry unsigned build attestations.",
  [`${id}-updated`]: "postgres:17-alpine was updated an hour ago: it's up to date, Roll Back is offered, and the version it replaced is kept for 7 days.",
  [`${id}-no-cosign`]: "The same updates, without cosign on this computer, so signatures wait for Get cosign.",
  [`${id}-problems`]: "Checks that couldn't finish: a registry that wants a sign-in, a tag that's gone and a registry that didn't answer.",
  [`${id}-mismatch`]: "You expect Contoso's workflow to sign cgr.dev/chainguard/nginx, so Chainguard's own signature doesn't verify.",
  [`${id}-recreate`]:
    "The same updates, with four containers on postgres:17-alpine: shop-db-1 goes through shop's Apply Changes, pg-reports keeps everything, pg-scratch leaves its limit of 5 restarts and its random ports behind, and agent-db, a sandbox, stays on the current image.",
};

const is = (name?: string) => scenario === (name ? `${id}-${name}` : id);
const ours = scenario.startsWith(id);

const CHAINGUARD_IDENTITY = "https://github.com/chainguard-images/images/.github/workflows/release.yaml@refs/heads/main";
const GITHUB_ISSUER = "https://token.actions.githubusercontent.com";
const CONTOSO_IDENTITY = "https://github.com/contoso/images/.github/workflows/release.yml@refs/heads/main";

/** The tags with a newer image published, and how long ago. */
const PUBLISHED: Record<string, number> = {
  "postgres:17-alpine": 3 * DAY + 2 * HOUR,
  "nginx:1.29-alpine": 6 * DAY,
  "cgr.dev/chainguard/nginx:latest": 14 * HOUR,
};

const registryOf = (repository: string) => {
  const first = repository.split("/")[0];
  return repository.includes("/") && (first.includes(".") || first.includes(":")) ? first : "docker.io";
};
const latestOf = (image: BuiltImage) => sha(`digest:${image.def.seed}:next`);

// ───────────── What's been checked ─────────────

let checkedMs: number | null = ours ? msAgo(2 * HOUR) : null;
/** References updated in this session, and when, by previous image ID. */
const applied: AppliedUpdate[] = [];
let cosignInstalled = !is("no-cosign");
/** Whose signature you said to expect, by repository. */
const chosen = new Map<string, Expected>(is("mismatch") ? [["cgr.dev/chainguard/nginx", { kind: "keyless", identity: CONTOSO_IDENTITY, issuer: GITHUB_ISSUER }]] : []);

function problemFor(reference: string): Pick<UpdateCheck, "status" | "message"> | null {
  if (!is("problems")) return null;
  if (reference.startsWith("ghcr.io/contoso/billing")) return { status: "needsSignIn", message: "ghcr.io wants a sign-in to read contoso/billing. Sign in under Settings > Registries." };
  if (reference === "cgr.dev/chainguard/nginx:latest") return { status: "notFound", message: "cgr.dev has no latest tag for chainguard/nginx any more." };
  if (reference === "ubuntu:24.04") return { status: "error", message: "registry-1.docker.io didn't answer within 30 seconds." };
  return null;
}

/** What a check finds for one image, now. */
function answer(image: BuiltImage, at: number): UpdateCheck | null {
  const reference = image.reference;
  if (!reference || !image.def.repository) return null;
  const base = { reference, imageId: image.id, registry: registryOf(image.def.repository), checkedMs: at, current: null, latest: null, published: null, message: null };
  if (!image.def.registry) return { ...base, status: "local", message: "Built on this computer, so there's no registry copy to compare it with." };
  const problem = problemFor(reference);
  if (problem) return { ...base, ...problem, current: imageDigest(image) };
  const update = applied.find((a) => a.reference === reference && a.rolledBackMs === null);
  if (reference in PUBLISHED && !update) return { ...base, status: "updateAvailable", current: imageDigest(image), latest: latestOf(image), published: isoAgo(PUBLISHED[reference]) };
  const current = update ? update.digest : imageDigest(image);
  return { ...base, status: "upToDate", current, latest: current };
}

function checks(): UpdateCheck[] {
  if (checkedMs === null) return [];
  return images.flatMap((i) => answer(i, checkedMs!) ?? []);
}

function cached(): ImageUpdates {
  const now = Date.now();
  return { checks: checks(), checkedMs, undoable: applied.filter((a) => a.rolledBackMs === null && a.untilMs > now).reverse() };
}

function runCheck(args: Record<string, unknown>) {
  const send = sender<CheckEvent>(args.onEvent);
  const refs = args.refs as string[] | null;
  const targets = images.filter((i) => i.reference && (!refs || refs.includes(i.reference)));
  const started = Date.now();
  return job<CheckSummary>(args.jobId as string | undefined, (resolve) => {
    send({ kind: "started", total: targets.length });
    const batches: BuiltImage[][] = [];
    for (let i = 0; i < targets.length; i += 3) batches.push(targets.slice(i, i + 3));
    let done = 0;
    const timers = batches.map((batch, n) =>
      window.setTimeout(() => {
        done += batch.length;
        if (!refs) checkedMs = Date.now();
        send({ kind: "checked", checks: batch.flatMap((i) => answer(i, Date.now()) ?? []), done, total: targets.length });
        if (n === batches.length - 1) {
          if (!refs) checkedMs = Date.now();
          else checkedMs ??= Date.now();
          const all = targets.flatMap((i) => answer(i, Date.now()) ?? []);
          resolve({
            checked: all.length,
            available: all.filter((c) => c.status === "updateAvailable").length,
            problems: all.filter((c) => c.status === "notFound" || c.status === "needsSignIn" || c.status === "error").length,
            cached: 0,
            elapsedMs: Date.now() - started,
          });
        }
      }, 250 + n * 220),
    );
    if (batches.length === 0) resolve({ checked: 0, available: 0, problems: 0, cached: 0, elapsedMs: 0 });
    return () => timers.forEach((t) => window.clearTimeout(t));
  });
}

// ───────────── Previews ─────────────

const pkg = (type: string, name: string, a: string | null, b: string | null): PackageChange => ({ type, name, a, b });
const counts = (critical: number, high: number, medium: number, low: number) => ({ critical, high, medium, low, unknown: 0 });

interface Story {
  size: [number, number];
  layers: { total: number; changed: number; download: number };
  config: UpdatePreview["config"];
  packages: PackageChange[];
  unchanged: number;
  fixed: ReturnType<typeof counts>;
  fresh: ReturnType<typeof counts>;
  fixedTop: { id: string; severity: "critical" | "high" | "medium" | "low"; package: string; version: string }[];
  newTop: { id: string; severity: "critical" | "high" | "medium" | "low"; package: string; version: string }[];
  containers: string[];
  signed: boolean;
}

const STORIES: Record<string, Story> = {
  "postgres:17-alpine": {
    size: [108_412_331, 108_977_014],
    layers: { total: 13, changed: 4, download: 41_316_772 },
    config: [
      { section: "env", key: "PG_VERSION", before: "17.7", after: "17.8" },
      { section: "env", key: "PG_SHA256", before: "ef9e343302ec…", after: "c71a5f0b3b1e…" },
    ],
    packages: [pkg("apk", "libcrypto3", "3.5.4-r0", "3.5.5-r0"), pkg("apk", "libssl3", "3.5.4-r0", "3.5.5-r0"), pkg("apk", "libxml2", "2.13.8-r0", "2.13.9-r0"), pkg("apk", "musl", "1.2.5-r10", "1.2.5-r11"), pkg("apk", "postgresql17", "17.7-r0", "17.8-r0"), pkg("apk", "zlib", "1.3.1-r2", "1.3.1-r3"), pkg("apk", "icu-data-en", null, "76.1-r1")],
    unchanged: 58,
    fixed: counts(1, 3, 4, 1),
    fresh: counts(0, 0, 1, 0),
    fixedTop: [
      { id: "CVE-2025-9230", severity: "critical", package: "libcrypto3", version: "3.5.4-r0" },
      { id: "CVE-2026-1102", severity: "high", package: "postgresql17", version: "17.7-r0" },
      { id: "CVE-2025-9232", severity: "high", package: "libssl3", version: "3.5.4-r0" },
    ],
    newTop: [{ id: "CVE-2026-0144", severity: "medium", package: "libxml2", version: "2.13.9-r0" }],
    containers: ["shop-db-1"],
    signed: false,
  },
  "nginx:1.29-alpine": {
    size: [21_734_102, 21_802_880],
    layers: { total: 9, changed: 2, download: 3_204_118 },
    config: [{ section: "env", key: "NGINX_VERSION", before: "1.29.3", after: "1.29.4" }],
    packages: [pkg("apk", "nginx", "1.29.3-r1", "1.29.4-r1"), pkg("apk", "curl", "8.17.0-r0", "8.17.0-r1"), pkg("apk", "libcurl", "8.17.0-r0", "8.17.0-r1")],
    unchanged: 44,
    fixed: counts(0, 1, 2, 0),
    fresh: counts(0, 0, 0, 0),
    fixedTop: [{ id: "CVE-2026-2210", severity: "high", package: "curl", version: "8.17.0-r0" }],
    newTop: [],
    containers: ["shop-web-1"],
    signed: false,
  },
  "cgr.dev/chainguard/nginx:latest": {
    size: [9_112_406, 9_130_112],
    layers: { total: 1, changed: 1, download: 9_130_112 },
    config: [],
    packages: [pkg("apk", "nginx-mainline", "1.29.3-r2", "1.29.4-r0"), pkg("apk", "openssl", "3.5.4-r1", "3.5.5-r0")],
    unchanged: 21,
    fixed: counts(0, 0, 1, 0),
    fresh: counts(0, 0, 0, 0),
    fixedTop: [{ id: "CVE-2025-9231", severity: "medium", package: "openssl", version: "3.5.4-r1" }],
    newTop: [],
    containers: [],
    signed: true,
  },
};

/** A Compose app's container on an image goes through the app's Apply Changes. */
const usedBy = (name: string): UsedBy => {
  const app = name.startsWith("shop-");
  return {
    id: containerId(name),
    name,
    running: true,
    app: app ? "shop" : null,
    service: app ? name.replace(/^shop-|-1$/g, "") : null,
    recreation: app ? "app" : "alone",
    leftOut: [],
    problem: null,
  };
};

/** postgres:17-alpine's containers in the recreate scenario, as the preview reads them. */
const RECREATING: UsedBy[] = [
  usedBy("shop-db-1"),
  usedBy("pg-reports"),
  {
    ...usedBy("pg-scratch"),
    running: false,
    leftOut: [
      { key: "restartLimit", value: "5", detail: null },
      { key: "publishAll", value: "", detail: null },
    ],
  },
  {
    ...usedBy("agent-db"),
    recreation: "refused",
    problem: "This container is a sandbox. Quayside keeps a sandbox to what you reviewed, so it doesn't recreate one on another image.",
  },
];
const containersOf = (reference: string, story: Story) => (is("recreate") && reference === "postgres:17-alpine" ? RECREATING : story.containers.map(usedBy));

function preview(args: Record<string, unknown>) {
  const reference = String(args.reference);
  const image = images.find((i) => i.reference === reference);
  const story = STORIES[reference];
  const send = sender<PreviewEvent>(args.onEvent);
  if (!image || !story) return Promise.reject({ code: "invalidInput", message: `${reference} has no update to compare.`, detail: null });
  const side = (digest: string, size: number, createdAgo: number, signed: boolean): UpdateSide => ({
    digest,
    platformDigest: sha(`platform:${digest}`),
    platform: "linux/amd64",
    created: isoAgo(createdAgo),
    size,
    layers: story.layers.total,
    signed,
    localOnly: false,
  });
  const result: UpdatePreview = {
    reference,
    imageId: image.id,
    current: side(imageDigest(image)!, story.size[0], image.def.createdAgo, story.signed),
    latest: side(latestOf(image), story.size[1], PUBLISHED[reference] + 40 * MIN, story.signed),
    published: isoAgo(PUBLISHED[reference]),
    samePlatform: false,
    layers: { shared: story.layers.total - story.layers.changed, changed: story.layers.changed, added: 0, removed: 0, downloadBytes: story.layers.download },
    config: story.config,
    packages: null,
    packagesNote: null,
    vulnerabilities: null,
    vulnerabilitiesNote: null,
    containers: containersOf(reference, story),
  };
  const added = story.packages.filter((p) => p.a === null).length;
  const removed = story.packages.filter((p) => p.b === null).length;
  return job<UpdatePreview>(args.jobId as string | undefined, (resolve) => {
    const steps: [number, () => void][] = [
      [60, () => send({ part: "status", message: `Reading ${reference} from ${registryOf(image.def.repository!)}…` })],
      [380, () => send({ part: "overview", preview: { ...result } })],
      [420, () => send({ part: "status", message: "Reading SBOMs…" })],
      [
        820,
        () => {
          result.packages = { added, removed, changed: story.packages.length - added - removed, unchanged: story.unchanged, changes: story.packages, truncated: false, currentFromHere: false };
          send({ part: "packages", packages: result.packages, note: null });
        },
      ],
      [860, () => send({ part: "status", message: "Scanning both SBOMs with Grype…" })],
      [
        1500,
        () => {
          result.vulnerabilities = { fixed: story.fixed, new: story.fresh, fixedTop: story.fixedTop, newTop: story.newTop, scanner: "grype" };
          send({ part: "vulnerabilities", vulnerabilities: result.vulnerabilities, note: null });
          resolve({ ...result });
        },
      ],
    ];
    const timers = steps.map(([at, run]) => window.setTimeout(run, at));
    return () => timers.forEach((t) => window.clearTimeout(t));
  });
}

// ───────────── Signatures ─────────────

const CHAINGUARD_COMMIT = "8c41d9e2a7f04b6c93d1e5f2a8b07c4d6e9f1a23";

function report(reference: string, digest: string, expected: Expected | null): TrustReport {
  const repository = reference.replace(/:[^/:]+$/, "");
  const base: TrustReport = { reference, digest, verdict: "unsigned", summary: "Not signed", reason: null, publisher: null, signers: [], provenance: null, attached: [], signatures: 0, checkedMs: Date.now() };
  if (repository === "cgr.dev/chainguard/nginx") {
    const attached: TrustReport["attached"] = [
      { kind: "sbom", predicateType: "https://spdx.dev/Document", signed: true },
      { kind: "provenance", predicateType: "https://slsa.dev/provenance/v1", signed: true },
    ];
    if (!cosignInstalled) return { ...base, verdict: "notChecked", summary: "Signed, not checked yet", reason: "Get cosign to check who signed it.", attached, signatures: 1 };
    const want = expected ?? chosen.get(repository) ?? null;
    const publisher = want ? { name: "You", expected: want, chosen: true } : { name: "Chainguard", expected: { kind: "keyless", identity: CHAINGUARD_IDENTITY, issuer: GITHUB_ISSUER } as Expected, chosen: false };
    const signer = {
      identity: CHAINGUARD_IDENTITY,
      issuer: GITHUB_ISSUER,
      signedAt: isoAgo(14 * HOUR + 3 * MIN),
      log: "https://rekor.sigstore.dev",
      logIndex: 412_877_310,
      logUrl: "https://search.sigstore.dev/?logIndex=412877310",
      sourceRepository: "https://github.com/chainguard-images/images",
      sourceCommit: CHAINGUARD_COMMIT,
      sourceRef: "refs/heads/main",
      run: "https://github.com/chainguard-images/images/actions/runs/19824517730/attempts/1",
      key: false,
    };
    if (want && (want.kind !== "keyless" || want.identity !== CHAINGUARD_IDENTITY)) {
      return {
        ...base,
        verdict: "failed",
        summary: "Not signed by the expected signer",
        reason: `It's signed by ${CHAINGUARD_IDENTITY} (${GITHUB_ISSUER}), not ${want.kind === "keyless" ? want.identity : "the publisher's key"}.`,
        publisher,
        signers: [{ ...signer, signedAt: null, log: null, logIndex: null, logUrl: null, sourceRepository: null, sourceCommit: null, sourceRef: null, run: null }],
        attached,
        signatures: 1,
      };
    }
    return {
      ...base,
      verdict: "verified",
      summary: `Signed by ${CHAINGUARD_IDENTITY}`,
      publisher,
      signers: [signer],
      provenance: { predicateType: "https://slsa.dev/provenance/v1", builder: CHAINGUARD_IDENTITY, sourceRepository: "https://github.com/chainguard-images/images", commit: CHAINGUARD_COMMIT, built: isoAgo(14 * HOUR + 40 * MIN), verified: true },
      attached,
      signatures: 1,
    };
  }
  if (repository === "mcr.microsoft.com/aspire/nightly/dashboard") {
    return { ...base, verdict: "notation", summary: "Signed with Notation, not checked", attached: [{ kind: "signature", predicateType: "application/vnd.cncf.notary.signature", signed: true }], signatures: 1 };
  }
  const official = !repository.includes("/");
  return {
    ...base,
    provenance: official
      ? { predicateType: "https://slsa.dev/provenance/v0.2", builder: "https://github.com/docker-library/meta/actions", sourceRepository: `https://github.com/docker-library/${repository}`, commit: hex(`commit:${digest}`, 40), built: isoAgo(PUBLISHED[reference] ?? 9 * DAY), verified: false }
      : null,
    attached: official
      ? [
          { kind: "sbom", predicateType: "https://spdx.dev/Document", signed: false },
          { kind: "provenance", predicateType: "https://slsa.dev/provenance/v0.2", signed: false },
        ]
      : [],
  };
}

function verify(args: Record<string, unknown>) {
  const reference = String(args.reference);
  const expected = (args.expected as Expected | null) ?? null;
  const repository = reference.replace(/:[^/:]+$/, "");
  if (expected) chosen.set(repository, expected);
  return job<TrustReport>(args.jobId as string | undefined, (resolve) => {
    const timer = window.setTimeout(() => resolve(report(reference, String(args.digest), expected)), cosignInstalled && repository.startsWith("cgr.dev/") ? 1400 : 500);
    return () => window.clearTimeout(timer);
  });
}

const cosignPath = onMac ? "/Users/dev/Library/Application Support/dev.quayside.app/tools/cosign/cosign" : onLinux ? "/home/dev/.local/share/dev.quayside.app/tools/cosign/cosign" : "C:\\Users\\dev\\AppData\\Local\\dev.quayside.app\\tools\\cosign\\cosign.exe";
const cosign = (): CosignStatus => ({ path: cosignInstalled ? cosignPath : null, managed: cosignInstalled, pinned: "3.1.7" });

// ───────────── Updating and rolling back ─────────────

/** Streams a pull of `layers` (bytes each) over about two seconds, then runs `after`. */
function pullThen(args: Record<string, unknown>, lines: string[], layers: number[], after: () => UpdateOutcome) {
  const send = sender<UpdateEvent>(args.onEvent);
  return job<UpdateOutcome>(args.jobId as string | undefined, (resolve) => {
    const ids = layers.map((_, i) => hex(`layer:${args.reference}:${i}`, 12));
    const progress = (t: number): PullProgress => ({
      layers: layers.map((total, i) => {
        const share = Math.max(0, Math.min(1, t * 1.6 - i * 0.2));
        return { id: ids[i], phase: share >= 1 ? "done" : share > 0.85 ? "extracting" : share > 0 ? "downloading" : "queued", currentBytes: Math.round(total * Math.min(share, 1)), totalBytes: total };
      }),
      message: null,
    });
    const timers: number[] = [];
    timers.push(window.setTimeout(() => send({ kind: "line", text: lines[0] }), 40));
    for (let step = 1; step <= 10; step++) timers.push(window.setTimeout(() => send({ kind: "pull", progress: progress(step / 10) }), 80 + step * 160));
    lines.slice(1).forEach((text, i) => timers.push(window.setTimeout(() => send({ kind: "line", text }), 1800 + i * 260)));
    timers.push(window.setTimeout(() => resolve(after()), 1900 + lines.length * 260));
    return () => timers.forEach((t) => window.clearTimeout(t));
  });
}

const held = (reference: string) => extraImages.findIndex((i) => i.held?.reference === reference);

function keepPrevious(image: BuiltImage, untilMs: number): Image {
  const previous: Image = {
    id: sha(`image:${image.def.seed}:previous`),
    repository: null,
    tag: null,
    sizeBytes: image.size,
    createdAt: image.created,
    containers: 0,
    pin: "rollback",
    held: { reference: image.reference!, untilMs },
  };
  const at = held(image.reference!);
  if (at >= 0) extraImages.splice(at, 1);
  extraImages.push(previous);
  return previous;
}

/** The volumes the demo's containers mount, which an update takes save points of first. */
const MOUNTS: Record<string, string[]> = { "shop-db-1": ["shop_pgdata"] };
const savePointOf = (volume: string, atMs: number) => `quayside-sp-${volume}-${new Date(atMs).toISOString().slice(0, 19).replace(/[-:]/g, "").replace("T", "-")}`;

function record(image: BuiltImage, containers: string[], atMs: number): AppliedUpdate {
  const untilMs = atMs + 7 * DAY * 1000;
  const previous = keepPrevious(image, untilMs);
  const volumes = containers.flatMap((c) => MOUNTS[c] ?? []);
  const entry: AppliedUpdate = {
    engine: "wslc",
    reference: image.reference!,
    previousId: previous.id,
    previousDigest: imageDigest(image),
    id: image.id,
    digest: latestOf(image),
    containers,
    atMs,
    untilMs,
    rolledBackMs: null,
    ...(volumes.length ? { saved: { group: `g${atMs.toString(16)}`, volumes } } : {}),
  };
  applied.push(entry);
  return entry;
}

if (is("updated")) {
  const postgres = images.find((i) => i.reference === "postgres:17-alpine");
  if (postgres) record(postgres, ["shop-db-1"], msAgo(HOUR));
}

function update(args: Record<string, unknown>) {
  const reference = String(args.reference);
  const image = images.find((i) => i.reference === reference);
  if (!image) return Promise.reject({ code: "invalidInput", message: `${reference} isn't on this engine.`, detail: null });
  const story = STORIES[reference];
  const on = args.recreate && story ? containersOf(reference, story) : [];
  const containers = on.filter((c) => c.recreation !== "refused").map((c) => c.name);
  const failed = on.filter((c) => c.recreation === "refused").map((c) => ({ name: c.name, message: c.problem ?? "" }));
  const digest = latestOf(image);
  const now = Date.now();
  const saves = containers.flatMap((name) => (MOUNTS[name] ?? []).map((volume) => ({ name, volume })));
  const lines = [
    `Pulling ${image.def.repository}@${digest.slice(0, 19)}…`,
    `Tagged it as ${reference}`,
    `Keeping the previous image until ${new Date(now + 7 * DAY * 1000).toLocaleDateString()} so you can roll back`,
    ...saves.map((s) => `${s.name}: save point of ${s.volume} taken: ${savePointOf(s.volume, now)}`),
    ...on.filter((c) => c.leftOut.length).map((c) => `${c.name}: left out: ${c.leftOut.map((o) => o.key).join(", ")}`),
    ...containers.map((name) => `Recreated ${name}`),
  ];
  return pullThen(args, lines, [2_310_118, 31_204_660, 6_802_004, story?.layers.download ? Math.max(1, story.layers.download - 40_316_782) : 1_000_000], () => {
    const entry = record(image, containers, now);
    const savePoint = saves.length === 1 ? `Save point of ${saves[0].volume} taken (${savePointOf(saves[0].volume, now)}).` : saves.length ? `Save points taken of ${saves.map((s) => s.volume).join(", ")}.` : null;
    return { reference, digest, imageId: image.id, previousId: entry.previousId, keptUntilMs: entry.untilMs, recreated: containers, failed, savePoint, restored: [] };
  });
}

function rollBack(args: Record<string, unknown>) {
  const reference = String(args.reference);
  const entry = [...applied].reverse().find((a) => a.reference === reference && a.rolledBackMs === null);
  if (!entry) return Promise.reject({ code: "invalidInput", message: `There's no update of ${reference} to roll back.`, detail: null });
  if (args.restore && !entry.saved) return Promise.reject({ code: "invalidInput", message: `The update of ${reference} took no save point, so there's no data to put back.`, detail: null });
  const restored = args.restore && entry.saved ? entry.saved.volumes : [];
  const at = held(reference);
  const lines = [
    at >= 0 ? `Tagging the previous image as ${reference} again` : `Pulling the previous image of ${reference}…`,
    ...entry.containers.map((name) => `Recreated ${name}`),
    ...(restored.length ? [`Putting back ${restored.join(", ")} as it was before the update`, ...restored.map((v) => `Restoring ${v} from ${savePointOf(v, entry.atMs)}`)] : []),
  ];
  return pullThen(args, lines, at >= 0 ? [] : [12_400_000], () => {
    entry.rolledBackMs = Date.now();
    const kept = held(reference);
    if (kept >= 0) extraImages.splice(kept, 1);
    return { reference, digest: entry.previousDigest ?? entry.digest, imageId: entry.previousId, previousId: entry.id, keptUntilMs: null, recreated: entry.containers, failed: [], savePoint: null, restored };
  });
}

export const handlers: Record<string, Handler> = {
  image_updates: () => cached(),
  images_check_updates: (args) => runCheck(args),
  image_update_preview: (args) => preview(args),
  image_verify: (args) => verify(args),
  image_signer_forget: (args) => {
    chosen.delete(String(args.reference).replace(/:[^/:]+$/, ""));
    return null;
  },
  cosign_status: () => cosign(),
  cosign_install: (args) => {
    const send = sender<string>(args.onOutput);
    return job<CosignStatus>(args.jobId as string | undefined, (resolve) => {
      const lines = ["Downloading cosign 3.1.7 from github.com/sigstore/cosign…", "Checked it against the published SHA-256", "cosign 3.1.7 is ready"];
      const timers = lines.map((line, i) => window.setTimeout(() => send(line), 200 + i * 450));
      timers.push(
        window.setTimeout(() => {
          cosignInstalled = true;
          resolve(cosign());
        }, 200 + lines.length * 450),
      );
      return () => timers.forEach((t) => window.clearTimeout(t));
    });
  },
  cosign_uninstall: () => {
    cosignInstalled = false;
    return cosign();
  },
  image_update: (args) => update(args),
  image_rollback: (args) => rollBack(args),
};
