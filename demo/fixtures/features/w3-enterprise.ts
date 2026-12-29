/**
 * Registry allowlist, organization reporting, offline bundles (docs/specs/w3-enterprise.md):
 * Settings > Organization, Explore's blocked registries and the Pull and Run dialogs' refusals,
 * reporting with exactly what each report sent, and creating and installing a bundle. Answered from
 * memory, so Send Now, Create, Install, Load Images and Let Scanners Update all work.
 *
 * `?policy=org` limits registries and names a collector; `?policy=org-signed` also requires signed
 * images and names a tools mirror. `?flags=org-reporting` with either turns reporting on. `wraps`
 * lays the policy over Settings > Network, the MCP server and AI's providers, which other files
 * answer, so every page reflects a demo policy.
 */
import type { AiView } from "../../../src/lib/ai";
import { checkReference, origin, POLICY_KEY, type Allowlist } from "../../../src/lib/allowlist";
import type { EngineErrorPayload, EngineKind, McpStatus } from "../../../src/lib/api";
import type { NetworkLocks, NetworkSettings, NetworkStatus } from "../../../src/lib/network";
import type {
  BundleCreated,
  BundleGroup,
  BundleItem,
  BundleManifest,
  BundlePlaced,
  BundlePlan,
  BundleProgress,
  BundleView,
  ImageCheck,
  InstalledBundle,
  OrgStatus,
  Planned,
  PlanGroup,
  ReportRecord,
  ReportingStatus,
  Verified,
} from "../../../src/lib/org";
import { APP_VERSION } from "../more";
import { flagOn } from "../params";
import { internals, job, saveAnswers, sender, type Args, type Handler } from "../plumbing";
import { pinned, policySection, rawPolicy } from "../policy";
import { onLinux, onMac, scenario } from "../world";
import type { DemoFlag } from "./w0-flags-policy";

const ID = "w3-enterprise";
const is = (name: string) => scenario === `${ID}-${name}`;
const MINUTE = 60_000;
const DAY = 24 * 60 * MINUTE;

export const scenarios = {
  [`${ID}-bundle`]: "An offline bundle installed two days ago: its images wait for an engine, and Trivy and Grype scan with its databases.",
  [`${ID}-tampered`]: "Install from an Offline Bundle picks a bundle whose database doesn't match its checksum, so nothing installs.",
  [`${ID}-collector-down`]: "Organization reporting on, and the collector didn't answer the last report.",
};

export const flags: DemoFlag[] = [
  {
    id: "org-reporting",
    title: "Organization reporting",
    summary: "Sends a summary of this Quayside to your organization's collector at the endpoint its policy names.",
    effects: [
      { kind: "sends", text: "Sends Quayside's version, engines and vulnerability totals to your organization" },
      { kind: "background", text: "Sends on the schedule your organization's policy sets" },
    ],
    docs: "managed-settings#organization-reporting",
    needsPolicy: ["reporting.endpoint", "Needs a collector from your organization's policy"],
  },
];

const fail = (message: string): Promise<never> => Promise.reject({ code: "invalidInput", message, detail: null } satisfies EngineErrorPayload);
const wait = (ms: number) => new Promise((resolve) => window.setTimeout(resolve, ms));
const emit = (event: string) => void internals().invoke("plugin:event|emit", { event, payload: null });

// ───────────── Registries and signatures ─────────────

const registries = () => policySection("registries");

function allowlist(): Allowlist {
  const allow = registries()?.allow;
  if (!Array.isArray(allow)) return { rules: [] };
  const patterns = allow.filter((p): p is string => typeof p === "string");
  return { rules: [{ key: POLICY_KEY, source: rawPolicy()!.source, patterns, engines: [], invalid: [] }] };
}

function signedStatus(): OrgStatus["signed"] {
  const required = registries()?.requireSigned;
  if (required === undefined || required === false) return null;
  const signers = Array.isArray(required) ? required.filter((s): s is string => typeof s === "string") : [];
  const any = required === true || signers.includes("*");
  return { any, signers: any ? [] : signers, source: rawPolicy()!.source };
}

const VERIFIED: Verified[] = [
  {
    reference: "ghcr.io/contoso/api:1.4.2",
    digest: "ghcr.io/contoso/api@sha256:4b1c09e27d5f6a8c3b2e1d0f9a8b7c6d5e4f3a2b1c0d9e8f7a6b5c4d3e2f1a0b",
    signer: "https://github.com/contoso/api/.github/workflows/release.yml@refs/tags/v1.4.2",
    checkedMs: Date.now() - 2 * 60 * MINUTE,
    policy: "a41f",
  },
  {
    reference: "ghcr.io/contoso/worker:1.4.2",
    digest: "ghcr.io/contoso/worker@sha256:9e8d7c6b5a4f3e2d1c0b9a8f7e6d5c4b3a2f1e0d9c8b7a6f5e4d3c2b1a0f9e8d",
    signer: "https://github.com/contoso/worker/.github/workflows/release.yml@refs/tags/v1.4.2",
    checkedMs: Date.now() - 26 * 60 * MINUTE,
    policy: "a41f",
  },
];

// ───────────── Reporting ─────────────

const INSTANCE = "7f3c9a1e5b2d4086";
/** Turned on with ?flags=, or in Labs while the demo runs (the `features_set` wrap below). */
let reportingChosen = flagOn("org-reporting");

function reportingPolicy() {
  const r = policySection("reporting");
  const endpoint = typeof r?.endpoint === "string" ? r.endpoint : null;
  const interval = typeof r?.interval === "number" ? r.interval : 60;
  const headers = r?.headers && typeof r.headers === "object" && !Array.isArray(r.headers) ? Object.keys(r.headers) : [];
  return { endpoint, interval, names: r?.includeNames === true, headers };
}

function reportingActive(): boolean {
  const rule = policySection("features")?.["org-reporting"];
  const on = rule === "on" ? true : rule === "off" || rule === "hidden" ? false : reportingChosen;
  return on && !!reportingPolicy().endpoint;
}

/** The report as OTLP/HTTP JSON, built the way src-tauri/src/org/report.rs builds it. */
function payload(atMs: number, names: boolean): unknown {
  const ns = `${atMs}000000`;
  const s = (key: string, value: string) => ({ key, value: { stringValue: value } });
  const b = (key: string, value: boolean) => ({ key, value: { boolValue: value } });
  const point = (attributes: unknown[], value: number) => ({ attributes, timeUnixNano: ns, asInt: String(value) });
  const gauge = (name: string, description: string, unit: string, dataPoints: unknown[]) => ({ name, description, unit, gauge: { dataPoints } });
  const os = onMac ? "darwin" : onLinux ? "linux" : "windows";
  const resource = [
    s("service.name", "quayside"),
    s("service.namespace", "quayside"),
    s("service.version", APP_VERSION),
    s("service.instance.id", INSTANCE),
    s("os.type", os),
    s("host.arch", onMac ? "aarch64" : "x86_64"),
    { key: "quayside.flags", value: { arrayValue: { values: [{ stringValue: "org-reporting" }] } } },
    b("quayside.policy.managed", true),
  ];
  if (names) resource.push(s("host.name", "DEV-7F3C"), s("user.name", "you"));
  const engine = s("quayside.engine", "wslc");
  const images = [
    { id: "sha256:2d4f8c1b9e3a7f6d5c4b3a2918f7e6d5c4b3a2f1e0d9c8b7a6f5e4d3c2b1a0f9", name: "postgres:17-alpine", counts: [0, 1, 4, 9, 0], fixable: 6 },
    { id: "sha256:7a1e5d9c3b8f2a6e4d1c9b7a5f3e8d2c6b4a1f9e7d5c3b8a2f6e4d1c9b7a5f3e", name: "shop-api:latest", counts: [1, 3, 7, 12, 2], fixable: 11 },
    { id: "sha256:c3b8a2f6e4d1c9b7a5f3e8d2c6b4a1f9e7d5c3b8a2f6e4d1c9b7a5f3e8d2c6b4", name: "redis:8", counts: [0, 0, 2, 5, 0], fixable: 1 },
  ];
  const severities = ["critical", "high", "medium", "low", "unknown"];
  const imageAttributes = (i: (typeof images)[number]) => [s("container.image.id", i.id), engine, ...(names ? [s("container.image.name", i.name)] : [])];
  return {
    resourceMetrics: [
      {
        resource: { attributes: resource },
        scopeMetrics: [
          {
            scope: { name: "quayside.organization", version: "1" },
            metrics: [
              gauge("quayside.engine.info", "Each engine Quayside found, with its state and versions", "1", [
                point([engine, s("quayside.engine.state", "ready"), b("quayside.engine.active", true), s("quayside.engine.client.version", "2.6.1"), s("quayside.engine.server.version", "2.6.1")], 1),
                point([s("quayside.engine", "docker"), s("quayside.engine.state", "stopped"), b("quayside.engine.active", false), s("quayside.engine.client.version", "29.10.2")], 1),
              ]),
              gauge("quayside.containers", "Containers on the engine in use, by state", "{container}", [point([engine, s("container.state", "running")], 6), point([engine, s("container.state", "stopped")], 3)]),
              gauge("quayside.images", "Images on the engine in use", "{image}", [point([engine], 14)]),
              gauge("quayside.volumes", "Volumes on the engine in use", "{volume}", [point([engine], 5)]),
              gauge("quayside.apps", "Compose apps on the engine in use", "{app}", [point([engine], 2)]),
              gauge(
                "quayside.policy.exceptions",
                "What doesn't follow the policy: images from registries it leaves out, running containers not verified as signed, and policy keys Quayside skipped",
                "1",
                [point([s("quayside.policy.key", "skipped")], 0), point([s("quayside.policy.key", POLICY_KEY)], 2)],
              ),
              gauge(
                "quayside.image.vulnerabilities",
                "Known vulnerabilities in each scanned image, by severity",
                "{vulnerability}",
                images.flatMap((i) => severities.map((sev, n) => point([...imageAttributes(i), s("vulnerability.severity", sev)], i.counts[n]))),
              ),
              gauge("quayside.image.vulnerabilities.fixable", "Vulnerabilities with a fixed version, in each scanned image", "{vulnerability}", images.map((i) => point(imageAttributes(i), i.fixable))),
            ],
          },
        ],
      },
    ],
  };
}

function record(sentMs: number, trigger: ReportRecord["trigger"], failed = false): ReportRecord {
  const p = reportingPolicy();
  const body = payload(sentMs, p.names);
  return {
    id: `r${sentMs.toString(16)}`,
    sentMs,
    endpoint: p.endpoint ?? "",
    outcome: failed ? "failed" : "sent",
    trigger,
    status: failed ? null : 200,
    error: failed ? "The collector didn't answer within 30 seconds." : null,
    bytes: JSON.stringify(body).length,
    tookMs: failed ? 30_000 : 84 + (sentMs % 40),
    headers: p.headers,
    names: p.names,
    payload: body,
  };
}

/** Reports kept so far, newest first: the last few hours on schedule, and one sent by hand. */
let reports: ReportRecord[] = reportingActive()
  ? [
      record(Date.now() - 12 * MINUTE, "schedule", is("collector-down")),
      record(Date.now() - 72 * MINUTE, "schedule"),
      record(Date.now() - 101 * MINUTE, "you"),
      record(Date.now() - 132 * MINUTE, "schedule"),
    ]
  : [];

function reportingStatus(): ReportingStatus {
  const p = reportingPolicy();
  const on = reportingActive();
  const last = reports[0] ?? null;
  const nextMs = !on ? null : last ? last.sentMs + (last.outcome === "failed" ? 15 : p.interval) * MINUTE : Date.now() + 2 * MINUTE;
  return {
    on,
    available: !!p.endpoint,
    reason: p.endpoint ? null : "Needs a collector from your organization's policy",
    endpoint: p.endpoint,
    minutes: p.endpoint ? p.interval : null,
    names: p.names,
    headers: p.headers,
    source: p.endpoint ? rawPolicy()!.source : null,
    last: last && { sentMs: last.sentMs, outcome: last.outcome, trigger: last.trigger, status: last.status, error: last.error },
    nextMs,
    instance: INSTANCE,
  };
}

// ───────────── Offline bundles ─────────────

const planned = (id: string, kind: Planned["kind"], group: BundleGroup, name: string, version: string, source: string, engine: EngineKind | null): Planned => ({
  id,
  kind,
  group,
  name,
  version,
  source,
  pinned: kind === "tool" || kind === "binary" || kind === "scanner" ? "pinned" : null,
  blocked: kind === "image" ? (checkReference(allowlist(), engine, source)?.message ?? null) : null,
});

function plan(engine: EngineKind | null): BundlePlan {
  const image = (reference: string, group: BundleGroup, name: string, version: string) => planned(`image:${reference}`, "image", group, name, version, reference, engine);
  const group = (id: BundleGroup, title: string, summary: string, items: Planned[], chosen: boolean, reason: string | null = null): PlanGroup => ({
    id,
    title,
    summary,
    items,
    available: !reason && items.length > 0,
    reason,
    chosen,
  });
  const windows = !onMac && !onLinux;
  return {
    os: onMac ? "macos" : onLinux ? "linux" : "windows",
    arch: onMac ? "aarch64" : "x86_64",
    groups: [
      group(
        "dockerCli",
        "Docker CLI",
        "The docker CLI with Compose and Buildx, for Quayside's Docker API",
        [
          planned("tool:docker", "tool", "dockerCli", "The docker CLI", "29.10.2", "https://download.docker.com/win/static/stable/x86_64/docker-29.10.2.zip", engine),
          planned("tool:docker-compose", "tool", "dockerCli", "Docker Compose", "5.8.1", "https://github.com/docker/compose/releases/download/v5.8.1/docker-compose-windows-x86_64.exe", engine),
          planned("tool:docker-buildx", "tool", "dockerCli", "Docker Buildx", "0.39.1", "https://github.com/docker/buildx/releases/download/v0.39.1/buildx-v0.39.1.windows-amd64.exe", engine),
        ],
        true,
      ),
      group(
        "scanners",
        "Scanners",
        "Trivy and Grype, which scan images for vulnerabilities",
        [
          planned("scanner:trivy", "scanner", "scanners", "Trivy", "0.77.0", "https://github.com/aquasecurity/trivy/releases/download/v0.77.0/trivy_0.77.0_windows-64bit.zip", engine),
          planned("scanner:grype", "scanner", "scanners", "Grype", "0.124.0", "https://github.com/anchore/grype/releases/download/v0.124.0/grype_0.124.0_windows_amd64.zip", engine),
        ],
        windows,
        windows ? null : "Quayside installs Trivy and Grype on Windows. Elsewhere, install them with your package manager.",
      ),
      group(
        "databases",
        "Vulnerability databases",
        "What Trivy and Grype check images against, as of today",
        [
          planned("database:trivy", "database", "databases", "Trivy's vulnerability database", "latest", "ghcr.io/aquasecurity/trivy-db", engine),
          planned("database:grype", "database", "databases", "Grype's vulnerability database", "latest", "https://grype.anchore.io/databases", engine),
        ],
        true,
      ),
      group(
        "kubernetes",
        "Kubernetes",
        "k3s, k3d, Helm and kubectl, and the images Quayside's cluster runs",
        [
          planned("tool:k3d", "tool", "kubernetes", "k3d", "5.9.0", "https://github.com/k3d-io/k3d/releases/download/v5.9.0/k3d-windows-amd64.exe", engine),
          planned("tool:helm", "tool", "kubernetes", "Helm", "3.19.2", "https://get.helm.sh/helm-v3.19.2-windows-amd64.zip", engine),
          planned("binary:kubectl", "binary", "kubernetes", "kubectl", "v1.37.4", "https://dl.k8s.io/release/v1.37.4/bin/windows/amd64/kubectl.exe", engine),
          planned("binary:k3s", "binary", "kubernetes", "k3s", "v1.37.4+k3s1", "https://github.com/k3s-io/k3s/releases/download/v1.37.4%2Bk3s1/k3s", engine),
          image("docker.io/rancher/k3s:v1.37.4-k3s1", "kubernetes", "rancher/k3s", "v1.37.4-k3s1"),
          image("ghcr.io/k3d-io/k3d-proxy:5.9.0", "kubernetes", "ghcr.io/k3d-io/k3d-proxy", "5.9.0"),
          image("registry.k8s.io/metrics-server/metrics-server:v0.9.2", "kubernetes", "registry.k8s.io/metrics-server/metrics-server", "v0.9.2"),
        ],
        true,
      ),
      group("cosign", "cosign", "Checks image signatures", [planned("tool:cosign", "tool", "cosign", "cosign", "3.1.7", "https://github.com/sigstore/cosign/releases/download/v3.1.7/cosign-windows-amd64.exe", engine)], true),
      group(
        "helpers",
        "Helper images",
        "BusyBox and the other images Quayside runs to look inside containers and networks",
        [
          image("docker.io/library/busybox:1.37", "helpers", "busybox", "1.37"),
          image("docker.io/nicolaka/netshoot:v0.17", "helpers", "nicolaka/netshoot", "v0.17"),
          image("docker.io/library/alpine:3.21", "helpers", "alpine", "3.21"),
          image("docker.io/alpine/socat:1.8.1.3", "helpers", "alpine/socat", "1.8.1.3"),
        ],
        true,
      ),
      group(
        "templates",
        "Template images",
        "Every image the templates launch",
        [
          image("docker.io/library/postgres:18.7-alpine", "templates", "postgres", "18.7-alpine"),
          image("docker.io/library/redis:8.4-alpine", "templates", "redis", "8.4-alpine"),
          image("mcr.microsoft.com/mssql/server:2025-CU11-GDR1-ubuntu-24.04", "templates", "mcr.microsoft.com/mssql/server", "2025-CU11-GDR1-ubuntu-24.04"),
        ],
        false,
      ),
    ],
    mirror: typeof policySection("tools")?.mirror === "string" ? (policySection("tools")!.mirror as string) : null,
  };
}

const SIZES: Record<string, number> = {
  "tool:docker": 21_847_211,
  "tool:docker-compose": 73_910_784,
  "tool:docker-buildx": 61_234_688,
  "tool:cosign": 98_123_776,
  "scanner:trivy": 63_782_912,
  "scanner:grype": 84_639_744,
  "database:trivy": 74_895_360,
  "database:grype": 203_817_984,
};

function fileOf(item: Planned): string {
  const safe = (text: string) => text.replace(/[^A-Za-z0-9._-]/g, "_");
  switch (item.kind) {
    case "tool":
    case "binary":
      return `${item.kind === "tool" ? "tools" : "binaries"}/${safe(item.source.split("/").pop() ?? item.id)}`;
    case "scanner":
      return `scanners/${safe(item.name.toLowerCase())}.zip`;
    case "database":
      return `databases/${safe(item.id.replace("database:", ""))}.tar`;
    default:
      return `images/${safe(`${item.name}_${item.version}`)}.tar`;
  }
}

function digestOf(text: string): string {
  let h = 2166136261;
  for (const c of text) h = Math.imul(h ^ c.charCodeAt(0), 16777619) >>> 0;
  return Array.from({ length: 8 }, (_, i) => ((h ^ (i * 2654435761)) >>> 0).toString(16).padStart(8, "0")).join("");
}

/** A bundle's manifest. One being made leaves out what the policy here refuses; one made elsewhere has it all. */
function manifestOf(groups: BundleGroup[], engine: EngineKind | null, createdMs: number, made = false): BundleManifest {
  const p = plan(engine);
  const items: BundleItem[] = p.groups
    .filter((g) => groups.includes(g.id) && g.available)
    .flatMap((g) => g.items.filter((i) => !made || !i.blocked))
    .map((i) => ({
      id: i.id,
      kind: i.kind,
      group: i.group,
      name: i.name,
      version: i.kind === "database" ? "2026-12-28" : i.version,
      source: i.source,
      file: fileOf(i),
      sha256: digestOf(i.id),
      size: SIZES[i.id] ?? 3_000_000 + (digestOf(i.id).charCodeAt(0) % 9) * 7_340_032,
      ...(i.kind === "image" ? { digest: `sha256:${digestOf(`${i.id}:manifest`)}`, config: `sha256:${digestOf(`${i.id}:config`)}` } : {}),
    }));
  return { format: 1, createdMs, quayside: APP_VERSION, os: p.os, arch: p.arch, items };
}

function destination(item: BundleItem): string {
  switch (item.kind) {
    case "tool":
    case "scanner":
      return "Quayside's tools folder";
    case "binary":
      return "Quayside's offline downloads, used when a cluster is set up";
    case "database":
      return "Quayside's tools folder, for scans to use without updating";
    default:
      return "The engine, loaded from its OCI archive";
  }
}

const BUNDLE_PATH = onMac || onLinux ? "/Volumes/USB/quayside-offline-2026-12-28.zip" : "E:\\quayside-offline-2026-12-28.zip";
const TAMPERED_PATH = onMac || onLinux ? "/Volumes/USB/quayside-offline-tampered.zip" : "E:\\quayside-offline-tampered.zip";
const BUNDLE_GROUPS: BundleGroup[] = ["dockerCli", "scanners", "databases", "cosign", "helpers"];

function placedOf(item: BundleItem, engine: EngineKind | null): BundlePlaced {
  const outcome: BundlePlaced["outcome"] =
    item.kind === "image" ? (engine ? "loaded" : "waiting") : item.kind === "scanner" || item.kind === "database" || item.id === "tool:cosign" ? "installed" : "kept";
  return { id: item.id, name: item.name, version: item.version, kind: item.kind, outcome, note: outcome === "loaded" ? "Loaded into WSL Containers" : null };
}

let installed: InstalledBundle | null = is("bundle")
  ? (() => {
      const manifest = manifestOf(BUNDLE_GROUPS, null, Date.now() - 3 * DAY);
      return { file: "quayside-offline-2026-12-26.zip", installedMs: Date.now() - 2 * DAY, createdMs: manifest.createdMs, quayside: APP_VERSION, items: manifest.items.map((i) => placedOf(i, null)) };
    })()
  : null;
let offlineDatabases: string[] = is("bundle") ? ["Trivy", "Grype"] : [];

function status(): OrgStatus {
  const policy = rawPolicy();
  const signed = signedStatus();
  const mirror = policySection("tools")?.mirror;
  return {
    managed: !!policy && Object.keys(policy.policy).some((k) => k !== "version"),
    allowlist: allowlist(),
    signed,
    verified: signed ? VERIFIED : [],
    cosign: signed
      ? { path: onMac || onLinux ? "~/.quayside/tools/cosign" : "C:\\Users\\you\\.quayside\\tools\\cosign.exe", managed: true, pinned: "3.1.7" }
      : { path: null, managed: false, pinned: "3.1.7" },
    reporting: reportingStatus(),
    mirror: typeof mirror === "string" ? mirror : null,
    // sec-review-3.ts lays the policy's bundles.publicKey over this.
    bundleKey: null,
    bundle: installed,
    offlineDatabases,
  };
}

function check(engine: EngineKind | null, reference: string): ImageCheck | Promise<never> {
  const trimmed = reference.trim();
  if (!trimmed) return fail("Enter an image reference, such as mcr.microsoft.com/dotnet/aspnet:9.0.");
  const refusal = checkReference(allowlist(), engine, trimmed);
  const o = origin(trimmed);
  return { reference: trimmed, allowed: !refusal, refusal, origin: o ? `${o.registry}/${o.repository}` : null, needsSignature: !!signedStatus() };
}

/** A bundle job: each part in turn, a progress message for each step, then `result`. */
function bundleJob<T>(jobId: string | undefined, channel: unknown, items: { id: string; name: string }[], phases: BundleProgress["phase"][], result: () => T): Promise<T> {
  const send = sender<BundleProgress>(channel);
  const steps = items.flatMap((item, i) => phases.map((phase) => ({ item: item.id, name: item.name, index: i + 1, total: items.length, phase, note: null })));
  return job<T>(jobId, (resolve) => {
    let at = 0;
    const timer = window.setInterval(() => {
      if (at < steps.length) send(steps[at++]);
      else {
        window.clearInterval(timer);
        resolve(result());
      }
    }, 120);
    return () => window.clearInterval(timer);
  });
}

saveAnswers.push((options: Args) => (options.title === "Save the offline bundle" ? `${onMac || onLinux ? "/Volumes/USB/" : "E:\\"}${String(options.defaultPath ?? "quayside-offline.zip")}` : null));

export const dialogs: Record<string, () => unknown> = {
  "Install from an offline bundle": () => (is("tampered") ? TAMPERED_PATH : BUNDLE_PATH),
  "Export policy templates": () => (onMac || onLinux ? "/Users/you/Documents/Quayside policy" : "C:\\Users\\you\\Documents\\Quayside policy"),
};

export const handlers: Record<string, Handler> = {
  org_status: () => status(),
  org_check_image: (a) => check((a.engine as EngineKind | null) ?? null, String(a.reference ?? "")),
  org_reports: () => reports,
  org_report_send: async () => {
    if (!reportingActive()) return fail("Organization reporting is off. Turn it on in Settings > Labs.");
    await wait(600);
    const sent = record(Date.now(), "you", is("collector-down"));
    reports = [sent, ...reports].slice(0, 10);
    emit("org-report");
    return sent;
  },
  org_report_preview: () => payload(Date.now(), reportingPolicy().names),
  org_templates_export: (a) => {
    const folder = String(a.folder ?? "");
    const sep = folder.includes("\\") ? "\\" : "/";
    return ["Quayside.admx", `en-US${sep}Quayside.adml`, "Quayside.mobileconfig", "policy.json", "QuaysidePolicy.wxs", "msi-properties.md"].map((f) => `${folder}${sep}${f}`);
  },
  bundle_plan: (a) => plan((a.engine as EngineKind | null) ?? null),
  bundle_create: (a) => {
    const choices = a.choices as { groups: BundleGroup[] };
    if (!choices?.groups?.length) return fail("Choose at least one part for the bundle.");
    const manifest = manifestOf(choices.groups, null, Date.now(), true);
    const skipped: [string, string][] = plan(null)
      .groups.filter((g) => choices.groups.includes(g.id))
      .flatMap((g) => g.items.filter((i) => i.blocked).map((i): [string, string] => [i.name, i.blocked!]));
    return bundleJob(a.jobId as string, a.onProgress, manifest.items, ["fetching", "writing"], (): BundleCreated => ({
      path: String(a.path),
      bytes: manifest.items.reduce((n, i) => n + i.size, 0) + 4_096,
      manifest,
      skipped,
      signedWith: null,
    }));
  },
  bundle_inspect: async (a) => {
    await wait(300);
    if (String(a.path) === TAMPERED_PATH)
      return Promise.reject({
        code: "invalidInput",
        message: "databases/trivy.tar doesn't match its checksum, so the bundle was changed after Quayside made it. Quayside installed nothing.",
        detail: null,
      } satisfies EngineErrorPayload);
    const manifest = manifestOf(BUNDLE_GROUPS, null, Date.now() - DAY);
    const view: BundleView = {
      path: String(a.path),
      bytes: manifest.items.reduce((n, i) => n + i.size, 0) + 4_096,
      manifest,
      destinations: manifest.items.map(destination),
      signature: { state: "unsigned" },
    };
    return view;
  },
  bundle_install: (a) => {
    const engine = (a.engine as EngineKind | null) ?? null;
    const manifest = manifestOf(BUNDLE_GROUPS, null, Date.now() - DAY);
    return bundleJob(a.jobId as string, a.onProgress, manifest.items, ["checking", "installing"], (): InstalledBundle => {
      installed = { file: String(a.path).split(/[\\/]/).pop() ?? "bundle.zip", installedMs: Date.now(), createdMs: manifest.createdMs, quayside: APP_VERSION, items: manifest.items.map((i) => placedOf(i, engine)) };
      offlineDatabases = ["Trivy", "Grype"];
      return installed;
    });
  },
  bundle_load_images: async (a) => {
    if (!installed) return fail("No offline bundle is installed.");
    await wait(800);
    const engine = String(a.engine);
    installed = {
      ...installed,
      items: installed.items.map((i) => (i.outcome === "waiting" ? { ...i, outcome: "loaded", note: `Loaded into ${engine === "docker" ? "Docker Engine" : engine === "podman" ? "Podman" : "WSL Containers"}` } : i)),
    };
    return installed;
  },
  bundle_release_databases: () => {
    offlineDatabases = [];
    return null;
  },
};

// ───────────── The policy over other pages ─────────────

/** A handler's answer, sync or not, passed through `change`. */
const after =
  <T>(base: Handler, change: (value: T) => T): Handler =>
  (a) => {
    const result = base(a);
    return result instanceof Promise ? result.then((v) => change(v as T)) : change(result as T);
  };

const NETWORK_FIELDS: (keyof NetworkSettings & keyof NetworkLocks)[] = ["mode", "httpProxy", "httpsProxy", "bypass", "pacUrl"];

/** Settings > Network: what `network.*` sets, locked unless the policy says `"locked": false`. */
function networkWithPolicy(view: NetworkStatus): NetworkStatus {
  const network = policySection("network");
  if (!network || !view) return view;
  const settings = { ...view.settings } as NetworkSettings & Record<string, unknown>;
  const locks = { ...view.locks };
  for (const field of NETWORK_FIELDS) {
    const p = pinned(network[field]);
    if (!p || typeof p.value !== "string") continue;
    settings[field] = p.value as never;
    locks[field] = p.locked;
  }
  for (const [field, key] of [
    ["containerProxy", "containerProxy"],
    ["containerCertificates", "containerCertificates"],
  ] as const) {
    const p = pinned(network[key]);
    if (p) locks[field] = p.locked;
  }
  // Where the usual addresses go follows the proxy the policy sets.
  const via = settings.mode === "manual" ? (settings.httpsProxy || settings.httpProxy).replace(/^https?:\/\//, "").replace(/\/$/, "") || null : settings.mode === "off" ? null : undefined;
  const routes = via === undefined ? view.routes : view.routes.map((r) => ({ ...r, proxy: via }));
  return { ...view, settings, locks, routes };
}

/** The MCP server: `mcp.enabled` turns it on or off for good. */
function mcpWithPolicy(view: McpStatus): McpStatus {
  const enabled = policySection("mcp")?.enabled;
  if (typeof enabled !== "boolean" || !view) return view;
  const source = rawPolicy()!.source;
  return enabled
    ? { ...view, enabled: true, listening: true, address: view.address ?? "\\\\.\\pipe\\quayside-mcp", managed: source }
    : { ...view, enabled: false, listening: false, clients: [], address: null, managed: source };
}

/** AI's providers: `ai.off` allows none, `ai.allowedProviders` names the rest. */
function aiWithPolicy(view: AiView): AiView {
  const ai = policySection("ai");
  if (!ai || !view) return view;
  const source = rawPolicy()!.source;
  if (ai.off === true) return { ...view, managed: { allowed: [], source } };
  const allowed = Array.isArray(ai.allowedProviders) ? (ai.allowedProviders.filter((p) => typeof p === "string") as AiView["settings"]["provider"][]) : null;
  return allowed ? { ...view, managed: { allowed, source } } : view;
}

export const wraps: Record<string, (base: Handler) => Handler> = {
  network_status: (base) => after(base, networkWithPolicy),
  network_save: (base) => (a) => {
    const network = policySection("network");
    const next = a.settings as NetworkSettings | undefined;
    const changed = NETWORK_FIELDS.some((field) => {
      const p = pinned(network?.[field]);
      return p?.locked && next && next[field] !== p.value;
    });
    return changed ? fail("Your organization sets this, so it can't be changed here.") : after(base, networkWithPolicy)(a);
  },
  network_sign_in: (base) => after(base, networkWithPolicy),
  network_sign_out: (base) => after(base, networkWithPolicy),
  network_cert_add: (base) => after(base, networkWithPolicy),
  network_cert_trust: (base) => after(base, networkWithPolicy),
  network_cert_remove: (base) => after(base, networkWithPolicy),
  mcp_status: (base) => after(base, mcpWithPolicy),
  mcp_set_enabled: (base) => (a) => (typeof policySection("mcp")?.enabled === "boolean" ? fail("Your organization manages the MCP server, so it can't be turned on or off here.") : after(base, mcpWithPolicy)(a)),
  ai_settings: (base) => after(base, aiWithPolicy),
  ai_settings_save: (base) => after(base, aiWithPolicy),
  ai_secret_save: (base) => after(base, aiWithPolicy),
  ai_secret_forget: (base) => after(base, aiWithPolicy),
  ai_runtime_install: (base) => after(base, aiWithPolicy),
  ai_runtime_remove: (base) => after(base, aiWithPolicy),
  // Labs turns reporting on and off while the demo runs.
  features_set: (base) => (a) => {
    const result = base(a);
    const remember = () => {
      if (a.id === "org-reporting") reportingChosen = Boolean(a.on);
    };
    if (result instanceof Promise) return result.then((v) => (remember(), v));
    remember();
    return result;
  },
};
