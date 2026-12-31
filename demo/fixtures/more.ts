/** Builds, security scans, registries, Explore, diagnostics, network checks, watch and updates. */
import type {
  BuildRecord,
  BuildStep,
  DiskUsage,
  EngineKind,
  EngineResources,
  GhcrListing,
  HubTag,
  Preflight,
  Registry,
  RepoInfo,
  ScanReport,
  Scanner,
  SearchHit,
  SearchSource,
  Severity,
  UpdateInfo,
  Vulnerability,
  WatchProposal,
  WatchStatus,
} from "../../src/lib/api";
import type { Call, HealthCheck } from "../../src/lib/diagnostics";
import type { NetEndpoint, NetFinding, NetOverview, NetScope, TraceReport, TraceRequest } from "../../src/lib/netdiag";
import { findImage, images } from "./images";
import { demoDockerfiles } from "./dockerfileStore";
import { SHOP_DIR, SHOP_FILE, allDefs, containerId, defOf, engines, netDefs, onLinux, onMac, volumeSize, volumeUsers, volumes, writableOf } from "./world";
import { DAY, HOUR, MIN, NOW, hex, isoAgo, msAgo, rng } from "./util";
import pkg from "../../package.json";

export const APP_VERSION = pkg.version;
export const NEXT_VERSION = (() => {
  const [major, minor] = APP_VERSION.split(".").map(Number);
  return `${major}.${minor + 1}.0`;
})();

// ───────────── Builds ─────────────

const API_DOCKERFILE = `# syntax=docker/dockerfile:1
FROM node:22-alpine AS build
WORKDIR /src
COPY package.json package-lock.json ./
RUN npm ci
COPY tsconfig.json ./
COPY src ./src
RUN npm run build

FROM node:22-alpine
RUN apk add --no-cache tini
WORKDIR /app
ENV NODE_ENV=production
COPY package.json package-lock.json ./
RUN npm ci --omit=dev && npm cache clean --force && rm -rf /usr/local/lib/node_modules/npm /usr/local/bin/npm /usr/local/bin/npx
COPY --from=build --chown=node:node /src/dist ./dist
USER node
EXPOSE 3000
HEALTHCHECK --interval=10s --timeout=3s CMD ["wget", "-qO-", "http://localhost:3000/health"]
ENTRYPOINT ["/sbin/tini", "--"]
CMD ["node", "dist/server.js"]
`;

const WORKER_DOCKERFILE = `# syntax=docker/dockerfile:1
FROM python:3.12-slim
WORKDIR /srv/worker
ENV PYTHONDONTWRITEBYTECODE=1 PYTHONUNBUFFERED=1
COPY requirements.txt .
RUN pip install --no-cache-dir -r requirements.txt
RUN useradd --uid 1001 --create-home worker
COPY --chown=worker worker ./worker
USER worker
CMD ["python", "-m", "worker"]
`;

interface StepSpec {
  instruction: string;
  status: BuildStep["status"];
  ms: number;
  output?: string[];
}

function steps(specs: StepSpec[], startedMs: number): BuildStep[] {
  let t = startedMs + 900;
  return specs.map((s, i) => {
    const start = t;
    t += s.ms;
    return { index: i + 1, total: specs.length, instruction: s.instruction, status: s.status, output: s.output ?? [], startedMs: start, finishedMs: s.status === "running" ? null : t };
  });
}

const apiSteps = (fresh: boolean): StepSpec[] => [
  { instruction: "FROM docker.io/library/node:22-alpine@sha256:" + hex("digest:node"), status: "done", ms: 300, output: [`resolve docker.io/library/node:22-alpine@sha256:${hex("digest:node")} done`] },
  { instruction: "WORKDIR /src", status: "cached", ms: 0 },
  { instruction: "COPY package.json package-lock.json ./", status: fresh ? "done" : "cached", ms: fresh ? 120 : 0 },
  {
    instruction: "RUN npm ci",
    status: fresh ? "done" : "cached",
    ms: fresh ? 18_400 : 0,
    output: fresh ? ["npm warn deprecated inflight@1.0.6: This module is not supported, and leaks memory.", "", "added 248 packages, and audited 249 packages in 17s", "", "46 packages are looking for funding", "  run `npm fund` for details", "", "found 0 vulnerabilities"] : [],
  },
  { instruction: "COPY tsconfig.json ./", status: "cached", ms: 0 },
  { instruction: "COPY src ./src", status: "done", ms: 140 },
  { instruction: "RUN npm run build", status: "done", ms: 6_820, output: ["", "> shop-api@2.4.0 build", "> tsc -p tsconfig.json", ""] },
  { instruction: "RUN apk add --no-cache tini", status: "cached", ms: 0 },
  { instruction: "WORKDIR /app", status: "cached", ms: 0 },
  { instruction: "COPY package.json package-lock.json ./", status: fresh ? "done" : "cached", ms: fresh ? 90 : 0 },
  {
    instruction: "RUN npm ci --omit=dev && npm cache clean --force && rm -rf /usr/local/lib/node_modules/npm /usr/local/bin/npm /usr/local/bin/npx",
    status: fresh ? "done" : "cached",
    ms: fresh ? 9_700 : 0,
    output: fresh ? ["", "added 112 packages, and audited 113 packages in 8s", "", "found 0 vulnerabilities", "npm warn using --force Recommended protections disabled."] : [],
  },
  { instruction: "COPY --from=build --chown=node:node /src/dist ./dist", status: "done", ms: 210 },
];

const workerSteps: StepSpec[] = [
  { instruction: "FROM docker.io/library/python:3.12-slim@sha256:" + hex("digest:python"), status: "done", ms: 280 },
  { instruction: "WORKDIR /srv/worker", status: "cached", ms: 0 },
  { instruction: "COPY requirements.txt .", status: "cached", ms: 0 },
  { instruction: "RUN pip install --no-cache-dir -r requirements.txt", status: "cached", ms: 0 },
  { instruction: "RUN useradd --uid 1001 --create-home worker", status: "cached", ms: 0 },
  { instruction: "COPY --chown=worker worker ./worker", status: "done", ms: 160 },
];

const failedSteps: StepSpec[] = [
  { instruction: "FROM docker.io/library/node:22-alpine@sha256:" + hex("digest:node"), status: "done", ms: 410 },
  { instruction: "WORKDIR /src", status: "cached", ms: 0 },
  { instruction: "COPY package.json package-lock.json ./", status: "done", ms: 110 },
  {
    instruction: "RUN npm ci",
    status: "failed",
    ms: 4_900,
    output: [
      "npm error code EUSAGE",
      "npm error",
      "npm error `npm ci` can only install packages when your package.json and package-lock.json or npm-shrinkwrap.json are in sync. Please update your lock file with `npm install` before continuing.",
      "npm error",
      "npm error Missing: zod@4.1.12 from lock file",
      "npm error",
      "npm error Clean install a project",
      "npm error",
      "npm error Usage:",
      "npm error npm ci",
      "npm error A complete log of this run can be found in: /root/.npm/_logs/2026-12-16T10_42_07_118Z-debug-0.log",
    ],
  },
];

function record(id: string, tag: string, context: string, status: BuildRecord["status"], agoSec: number, specs: StepSpec[], error: string | null = null): BuildRecord {
  const startedMs = msAgo(agoSec);
  const progress = { steps: steps(specs, startedMs), exporting: false, error };
  const finished = progress.steps.at(-1)?.finishedMs ?? startedMs;
  return {
    id,
    engine: "wslc",
    spec: { context, dockerfile: undefined, tags: [tag], buildArgs: tag.startsWith("shop-api") ? [{ key: "NODE_ENV", value: "production" }] : [], noCache: false, pull: false },
    status,
    startedMs,
    finishedMs: finished + (status === "succeeded" ? 1_400 : 300),
    progress,
    error,
    logBytes: 18_000 + specs.length * 900,
  };
}

const imageOf = (seed: string) => images.find((i) => i.def.seed === seed)?.id ?? null;

export const builds: BuildRecord[] = [
  { ...record("3f9c2a71-5b8e-4d0a-9c61-2e7b8f4d1a90", "shop-api:latest", `${SHOP_DIR}\\api`, "succeeded", 3 * HOUR + 13 * MIN, apiSteps(false)), imageId: imageOf("shop-api") },
  { ...record("8b14e6d2-0c3a-4f7e-a5b9-61d2c7e0f3a4", "shop-worker:latest", `${SHOP_DIR}\\worker`, "succeeded", 3 * HOUR + 10 * MIN, workerSteps), imageId: imageOf("shop-worker") },
  record("c27a9f05-e84b-4b1d-8f36-0a5e9d4c2b17", "shop-api:latest", `${SHOP_DIR}\\api`, "failed", 2 * DAY + 6 * HOUR, failedSteps, "process \"/bin/sh -c npm ci\" did not complete successfully: exit code: 1"),
  // The build before the latest one left this image dangling when `latest` moved on.
  { ...record("51e0b8c3-7d2f-4a69-b0e4-9f3c6a1d8e25", "shop-api:latest", `${SHOP_DIR}\\api`, "succeeded", 2 * DAY + 5 * HOUR, apiSteps(true)), imageId: imageOf("shop-api-prev") },
];

export function buildDockerfile(id: string) {
  const b = builds.find((x) => x.id === id) ?? builds[0];
  const worker = b.spec.tags[0].startsWith("shop-worker");
  return { path: `${b.spec.context}\\Dockerfile`, text: worker ? WORKER_DOCKERFILE : API_DOCKERFILE };
}

/** The Dockerfile a demo build used, by its path, so the workbench checks the same text. */
export function dockerfileAt(path: string): string | null {
  const written = demoDockerfiles.get(path);
  if (written !== undefined) return written;
  const b = builds.find((x) => `${x.spec.context}\\Dockerfile` === path);
  return b ? buildDockerfile(b.id).text : null;
}

export function buildLog(id: string): string {
  const b = builds.find((x) => x.id === id) ?? builds[0];
  const out: string[] = ["#0 building with \"default\" instance using docker driver", "", "#1 [internal] load build definition from Dockerfile", "#1 transferring dockerfile: 912B done", "#1 DONE 0.0s", "", "#2 [internal] load metadata for docker.io/library/node:22-alpine", "#2 DONE 0.6s", "", "#3 [internal] load .dockerignore", "#3 transferring context: 118B done", "#3 DONE 0.0s", ""];
  let n = 4;
  for (const s of b.progress.steps) {
    const secs = s.finishedMs && s.startedMs ? ((s.finishedMs - s.startedMs) / 1000).toFixed(1) : "0.0";
    out.push(`#${n} [${s.index}/${s.total}] ${s.instruction}`);
    if (s.status === "cached") out.push(`#${n} CACHED`);
    else {
      for (const line of s.output) out.push(`#${n} ${secs} ${line}`);
      out.push(s.status === "failed" ? `#${n} ERROR: process "/bin/sh -c ${s.instruction.replace(/^RUN /, "")}" did not complete successfully: exit code: 1` : `#${n} DONE ${secs}s`);
    }
    out.push("");
    n++;
  }
  if (b.status === "succeeded") {
    out.push(`#${n} exporting to image`, `#${n} exporting layers 0.4s done`, `#${n} writing image sha256:${hex(`image:${b.spec.tags[0]}`)} done`, `#${n} naming to docker.io/library/${b.spec.tags[0]} done`, `#${n} DONE 0.5s`);
  } else {
    out.push(`ERROR: failed to solve: ${b.error}`);
  }
  return `${out.join("\n")}\n`;
}

// ───────────── Security ─────────────

export const scanners: Scanner[] = [
  { kind: "trivy", path: "C:\\Users\\dev\\.quayside\\tools\\trivy\\trivy.exe", version: "0.67.2", managed: true },
  { kind: "grype", path: "C:\\Users\\dev\\AppData\\Local\\Microsoft\\WinGet\\Links\\grype.exe", version: "0.102.0", managed: false },
];

type V = [id: string, severity: Severity, pkg: string, installed: string, fixed: string | null, title: string];

const VULNS: Record<string, V[]> = {
  "shop-api:latest": [
    ["CVE-2025-7783", "critical", "form-data", "4.0.0", "4.0.4", "form-data: Unsafe random function in form-data for choosing boundary"],
    ["CVE-2024-45590", "high", "body-parser", "1.20.2", "1.20.3", "body-parser: Denial of Service Vulnerability in body-parser"],
    ["CVE-2024-21538", "high", "cross-spawn", "7.0.3", "7.0.5", "cross-spawn: regular expression denial of service"],
    ["CVE-2024-45296", "high", "path-to-regexp", "0.1.7", "0.1.10", "path-to-regexp: Backtracking regular expressions cause ReDoS"],
    ["CVE-2025-9230", "high", "libcrypto3", "3.5.1-r0", "3.5.4-r0", "openssl: Out-of-bounds read & write in RFC 3211 KEK Unwrap"],
    ["CVE-2025-9230", "high", "libssl3", "3.5.1-r0", "3.5.4-r0", "openssl: Out-of-bounds read & write in RFC 3211 KEK Unwrap"],
    ["CVE-2024-52798", "high", "path-to-regexp", "0.1.7", "0.1.12", "path-to-regexp: path-to-regexp Unpatched `path-to-regexp` ReDoS in 0.1.x"],
    ["CVE-2024-43796", "medium", "express", "4.19.2", "4.20.0", "express: Improper Input Handling in Express Redirects"],
    ["CVE-2024-43799", "medium", "send", "0.18.0", "0.19.0", "send: Code Execution Vulnerability in Send Library"],
    ["CVE-2024-43800", "medium", "serve-static", "1.15.0", "1.16.0", "serve-static: Improper Sanitization in serve-static"],
    ["CVE-2025-9232", "medium", "libcrypto3", "3.5.1-r0", "3.5.4-r0", "openssl: Out-of-bounds read in HTTP client no_proxy handling"],
    ["CVE-2025-9231", "medium", "libcrypto3", "3.5.1-r0", "3.5.4-r0", "openssl: Timing side-channel in SM2 algorithm on 64 bit ARM"],
    ["CVE-2024-47764", "low", "cookie", "0.6.0", "0.7.0", "cookie: cookie accepts cookie name, path, and domain with out of bounds characters"],
    ["CVE-2025-7339", "low", "on-headers", "1.0.2", "1.1.0", "on-headers: on-headers vulnerable to http response header manipulation"],
    ["CVE-2025-5889", "low", "brace-expansion", "2.0.1", "2.0.2", "brace-expansion: juliangruber brace-expansion index.js expand redos"],
    ["CVE-2023-42363", "medium", "busybox", "1.37.0-r18", null, "busybox: use-after-free in awk"],
  ],
  "shop-worker:latest": [
    ["CVE-2023-45853", "critical", "zlib1g", "1:1.2.13.dfsg-1", null, "zlib: integer overflow and resultant heap-based buffer overflow in zipOpenNewFileInZip4_6"],
    ["CVE-2025-4802", "high", "libc6", "2.36-9+deb12u10", "2.36-9+deb12u11", "glibc: static setuid binary dlopen may incorrectly search LD_LIBRARY_PATH"],
    ["CVE-2025-6965", "high", "libsqlite3-0", "3.40.1-2+deb12u1", null, "sqlite: Integer Truncation in SQLite"],
    ["CVE-2023-31484", "high", "perl-base", "5.36.0-7+deb12u2", null, "perl: CPAN.pm does not verify TLS certificates when downloading distributions over HTTPS"],
    ["CVE-2025-8194", "medium", "python3.12", "3.12.11", "3.12.12", "cpython: Cpython infinite loop when parsing a tarfile"],
    ["CVE-2024-28757", "medium", "libexpat1", "2.5.0-1+deb12u1", null, "expat: XML Entity Expansion"],
    ["CVE-2022-27943", "low", "libstdc++6", "12.2.0-14+deb12u1", null, "binutils: libiberty/rust-demangle.c: stack exhaustion in demangle_const"],
    ["CVE-2011-3374", "low", "apt", "2.6.1", null, "It was found that apt-key in apt, all versions, do not correctly validate gpg keys with the master keyring, leading to a potential man-in-the-middle attack."],
    ["CVE-2013-4392", "low", "libsystemd0", "252.38-1~deb12u1", null, "systemd: TOCTOU race condition when updating file permissions and SELinux security contexts"],
  ],
  "postgres:17-alpine": [
    ["CVE-2025-22871", "critical", "stdlib", "v1.24.1", "1.23.8, 1.24.2", "net/http: Request smuggling due to acceptance of invalid chunked data in net/http"],
    ["CVE-2025-47907", "high", "stdlib", "v1.24.1", "1.23.12, 1.24.6", "database/sql: Postgres Scan Race Condition"],
    ["CVE-2025-4673", "medium", "stdlib", "v1.24.1", "1.23.10, 1.24.4", "net/http: Sensitive headers not cleared on cross-origin redirect in net/http"],
    ["CVE-2023-42363", "medium", "busybox", "1.37.0-r18", null, "busybox: use-after-free in awk"],
  ],
  "nginx:1.29-alpine": [
    ["CVE-2025-9230", "high", "libcrypto3", "3.5.1-r0", "3.5.4-r0", "openssl: Out-of-bounds read & write in RFC 3211 KEK Unwrap"],
    ["CVE-2025-9232", "medium", "libcrypto3", "3.5.1-r0", "3.5.4-r0", "openssl: Out-of-bounds read in HTTP client no_proxy handling"],
    ["CVE-2025-6021", "high", "libxml2", "2.13.4-r5", "2.13.4-r6", "libxml2: Integer Overflow in xmlBuildQName() Leads to Stack Buffer Overflow"],
    ["CVE-2025-32415", "medium", "libxml2", "2.13.4-r5", "2.13.4-r6", "libxml2: Out-of-bounds Read in xmlSchemaIDCFillNodeTables"],
    ["CVE-2025-5222", "high", "icu-libs", "76.1-r0", "76.1-r1", "icu: Stack buffer overflow in the SRBRoot::addTag function"],
  ],
  "redis:8-alpine": [["CVE-2023-42363", "medium", "busybox", "1.37.0-r18", null, "busybox: use-after-free in awk"]],
  "mcr.microsoft.com/aspire/nightly/dashboard:latest": [],
};

const SCANNED: Record<string, number> = { "shop-api:latest": 2 * HOUR + 40 * MIN, "shop-worker:latest": 2 * HOUR + 38 * MIN, "postgres:17-alpine": DAY + 2 * HOUR, "nginx:1.29-alpine": DAY + 2 * HOUR, "redis:8-alpine": DAY + 2 * HOUR, "mcr.microsoft.com/aspire/nightly/dashboard:latest": 3 * DAY };

/** Both demo scanners find everything; Grype finds every other one too, and rates some highs a step above Trivy. */
function vulnerabilities(image: string): Vulnerability[] {
  return (VULNS[image] ?? []).map(([id, severity, pkg, installed, fixed, title], i) => ({
    id,
    severity,
    package: pkg,
    installed,
    fixed,
    title,
    url: id.startsWith("CVE") ? `https://avd.aquasec.com/nvd/${id.toLowerCase()}` : null,
    ratings:
      i % 2 === 0
        ? [
            { scanner: "trivy" as const, severity: severity === "high" ? ("medium" as const) : severity },
            { scanner: "grype" as const, severity },
          ]
        : [{ scanner: "trivy" as const, severity }],
  }));
}

export function scanReport(engine: EngineKind, image: string, full = true): ScanReport | null {
  const ref = findImage(image)?.reference ?? image;
  if (!(ref in VULNS)) return null;
  const list = vulnerabilities(ref);
  const count = (s: Severity) => list.filter((v) => v.severity === s).length;
  const by = (kind: "trivy" | "grype") => list.filter((v) => v.ratings?.some((r) => r.scanner === kind)).length;
  return {
    image: ref,
    imageId: findImage(ref)?.id ?? null,
    engine,
    scanner: "trivy",
    scannerVersion: "0.67.2",
    scannedMs: msAgo(SCANNED[ref] ?? DAY),
    summary: { critical: count("critical"), high: count("high"), medium: count("medium"), low: count("low"), unknown: count("unknown"), fixable: list.filter((v) => v.fixed).length },
    vulnerabilities: full ? list : [],
    scanners: [
      { kind: "trivy", version: "0.67.2", found: by("trivy") },
      { kind: "grype", version: "0.102.0", found: by("grype") },
    ],
  };
}

export const scanReports = (engine: EngineKind) => Object.keys(VULNS).map((i) => scanReport(engine, i, false)!);

// ───────────── Registries, disk, resources ─────────────

export const registries = (engine: EngineKind): Registry[] => [
  { engine, server: "ghcr.io", username: "contoso-dev", source: "gh" },
  { engine, server: "contosoregistry.azurecr.io", username: "00000000-0000-0000-0000-000000000000", source: "az" },
  { engine, server: "docker.io", username: "contosodev", source: "docker-config" },
];

/** What a private registry lists at `/v2/_catalog`; registries without one say so. */
export function registryCatalog(server: string): string[] {
  if (server === "contosoregistry.azurecr.io") return ["contoso/api", "contoso/web", "contoso/worker", "contoso/migrations", "tools/dotnet-dump", "base/aspnet"];
  if (server.includes(".dkr.ecr.")) throw { code: "unsupported", message: `${server} doesn't list its repositories. Open one by name instead.`, detail: null };
  throw { code: "invalidInput", message: `${server} wouldn't share its repositories without a sign-in. Sign in to it from Explore or Settings, or with \`docker login\`.`, detail: null };
}

/** The build cache's entries, until Clear Build Cache takes the ones no build is using. */
let buildCache = { count: 63, sizeBytes: 1_284_000_000, reclaimableBytes: 1_131_000_000 };

/** Clears the build cache, as `builder prune` does: what no build is using goes. Returns the bytes freed. */
export function clearBuildCache(): number {
  const freed = buildCache.reclaimableBytes;
  buildCache = { count: 4, sizeBytes: buildCache.sizeBytes - freed, reclaimableBytes: 0 };
  return freed;
}

/** Running containers' writable layers; a stopped one's is its own (`writableOf`), which Remove Stopped frees. */
const RUNNING_WRITABLE = 3_371_000;
const anonymous = (name: string) => /^[0-9a-f]{64}$/.test(name);

export function diskUsage(): DiskUsage {
  const imageBytes = images.reduce((n, i) => n + i.size, 0);
  const shared = Math.round(imageBytes * 0.36);
  const stopped = allDefs().filter((d) => d.state !== "running");
  const stoppedBytes = stopped.reduce((n, d) => n + writableOf(d), 0);
  const used = (name: string) => volumeUsers(name).length > 0;
  return {
    categories: [
      { kind: "images", count: images.length, active: 6, sizeBytes: imageBytes - shared, reclaimableBytes: Math.round((images.find((i) => !i.reference)?.size ?? 0) + (findImage("node:22-alpine")?.size ?? 0) * 0.2 + (findImage("python:3.12-slim")?.size ?? 0) * 0.3) },
      { kind: "containers", count: allDefs().length, active: allDefs().filter((d) => d.state === "running").length, sizeBytes: RUNNING_WRITABLE + stoppedBytes, reclaimableBytes: stoppedBytes },
      {
        kind: "volumes",
        count: volumes.length,
        active: volumes.filter((v) => used(v.name)).length,
        sizeBytes: volumes.reduce((n, v) => n + volumeSize(v.name), 0),
        reclaimableBytes: volumes.filter((v) => anonymous(v.name) && !used(v.name)).reduce((n, v) => n + volumeSize(v.name), 0),
      },
      { kind: "buildCache", count: buildCache.count, active: 0, sizeBytes: buildCache.sizeBytes, reclaimableBytes: buildCache.reclaimableBytes },
    ],
    // Only WSL Containers keeps everything in one virtual disk; the real app reports none for the others.
    diskFile: onMac || onLinux ? null : { path: "C:\\Users\\dev\\AppData\\Local\\wslc\\images\\ext4.vhdx", sizeBytes: 9_860_000_000 },
  };
}

export const engineResources = (engine: EngineKind): EngineResources =>
  engine === "wslc"
    ? { editable: true, reason: null, fields: ["cpus", "memory", "disk", "idle", "exposePorts"], values: { cpus: 8, memoryBytes: 8_589_934_592, diskBytes: 137_438_953_472, idleSeconds: 600, exposePorts: true }, hostCpus: 16, hostMemoryBytes: 34_359_738_368, location: "C:\\Users\\dev\\.wslconfig" }
    : engine === "podman"
      ? { editable: true, reason: null, fields: ["cpus", "memory", "disk"], values: { cpus: 4, memoryBytes: 4_294_967_296, diskBytes: 107_374_182_400, idleSeconds: null, exposePorts: null }, hostCpus: 16, hostMemoryBytes: 34_359_738_368, location: "podman-machine-default" }
      : { editable: false, reason: "Docker Engine runs inside your WSL distro, which shares WSL's settings. Change them in WSL Settings.", fields: ["cpus", "memory"], values: { cpus: null, memoryBytes: null, diskBytes: null, idleSeconds: null, exposePorts: null }, hostCpus: 16, hostMemoryBytes: 34_359_738_368, location: null };

// ───────────── Explore ─────────────

const HUB: SearchHit[] = [
  { name: "library/nginx", description: "Official build of Nginx.", stars: 21_180, pulls: 12_400_000_000, official: true },
  { name: "library/redis", description: "Redis is the world’s fastest data platform for caching, vector search, and NoSQL databases.", stars: 13_190, pulls: 7_900_000_000, official: true },
  { name: "library/postgres", description: "The PostgreSQL object-relational database system provides reliability and data integrity.", stars: 14_380, pulls: 9_100_000_000, official: true },
  { name: "library/node", description: "Node.js is a JavaScript-based platform for server-side and networking applications.", stars: 13_960, pulls: 6_200_000_000, official: true },
  { name: "library/python", description: "Python is an interpreted, interactive, object-oriented, open-source programming language.", stars: 10_120, pulls: 7_100_000_000, official: true },
  { name: "library/alpine", description: "A minimal Docker image based on Alpine Linux with a complete package index and only 5 MB in size!", stars: 11_480, pulls: 10_800_000_000, official: true },
  { name: "library/ubuntu", description: "Ubuntu is a Debian-based Linux operating system based on free software.", stars: 17_390, pulls: 9_600_000_000, official: true },
  { name: "library/mysql", description: "MySQL is a widely used, open-source relational database management system (RDBMS).", stars: 15_810, pulls: 3_100_000_000, official: true },
  { name: "library/mongo", description: "MongoDB document databases provide high availability and easy scalability.", stars: 10_430, pulls: 2_200_000_000, official: true },
  { name: "library/rabbitmq", description: "RabbitMQ is an open source multi-protocol messaging broker.", stars: 5_270, pulls: 1_900_000_000, official: true },
  { name: "bitnami/redis", description: "Bitnami container image for Redis", stars: 1_041, pulls: 1_000_000_000, official: false },
  { name: "redis/redis-stack", description: "redis-stack installs a Redis server with additional database capabilities", stars: 132, pulls: 64_000_000, official: false },
  { name: "redis/redisinsight", description: "Redis Insight - our best-in-class developer tool for Redis", stars: 112, pulls: 31_000_000, official: false },
  { name: "nginxinc/nginx-unprivileged", description: "Unprivileged NGINX Dockerfiles", stars: 164, pulls: 1_200_000_000, official: false },
  { name: "bitnami/postgresql", description: "Bitnami container image for PostgreSQL", stars: 314, pulls: 1_000_000_000, official: false },
  { name: "postgis/postgis", description: "PostGIS spatial database extension with PostgreSQL object-relational database", stars: 811, pulls: 210_000_000, official: false },
  { name: "oliver006/redis_exporter", description: "Prometheus Exporter for Redis Metrics. Supports Redis 2.x, 3.x, 4.x, 5.x, 6.x, and 7.x", stars: 104, pulls: 230_000_000, official: false },
  { name: "rediscommander/redis-commander", description: "Redis management tool written in node.js", stars: 70, pulls: 50_000_000, official: false },
  { name: "grafana/grafana", description: "The official Grafana docker container", stars: 3_180, pulls: 3_400_000_000, official: false },
  { name: "prom/prometheus", description: "The Prometheus monitoring system and time series database.", stars: 1_860, pulls: 1_800_000_000, official: false },
];

const QUAY: SearchHit[] = [
  { name: "quay.io/prometheus/prometheus", description: "The Prometheus monitoring system and time series database", stars: 213, pulls: null, official: false },
  { name: "quay.io/keycloak/keycloak", description: "Keycloak, open source identity and access management", stars: 197, pulls: null, official: false },
  { name: "quay.io/coreos/etcd", description: "Distributed reliable key-value store for the most critical data of a distributed system", stars: 112, pulls: null, official: false },
  { name: "quay.io/minio/minio", description: "High performance, Kubernetes-native object storage", stars: 64, pulls: null, official: false },
];

const MCR: SearchHit[] = [
  { name: "mcr.microsoft.com/dotnet/aspnet", description: "Official images for the ASP.NET Core runtime", stars: null, pulls: null, official: true },
  { name: "mcr.microsoft.com/dotnet/sdk", description: "Official images for the .NET SDK", stars: null, pulls: null, official: true },
  { name: "mcr.microsoft.com/aspire/dashboard", description: "A browser-based dashboard for OpenTelemetry logs, traces and metrics", stars: null, pulls: null, official: true },
  { name: "mcr.microsoft.com/mssql/server", description: "Official images for Microsoft SQL Server on Linux", stars: null, pulls: null, official: true },
  { name: "mcr.microsoft.com/azure-sql-edge", description: "Azure SQL Edge, an optimized relational database engine for IoT", stars: null, pulls: null, official: true },
];

export function search(source: SearchSource, query: string): SearchHit[] {
  const all = source === "quay" ? QUAY : source === "mcr" ? MCR : HUB;
  const q = query.toLowerCase();
  const hits = all.filter((h) => h.name.toLowerCase().includes(q) || h.description.toLowerCase().includes(q));
  return hits.length ? hits : all.slice(0, 8);
}

export function ghcr(owner: string): GhcrListing {
  const o = owner.toLowerCase();
  return {
    packages: ["runtime", "sdk", "aspire-dashboard", "monitor", "devcontainers/base", "nginx-proxy"].map((p, i) => ({ name: `ghcr.io/${o}/${p}`, description: `${p} container images published by ${owner}`, stars: null, pulls: 4_200_000 / (i + 1), official: false })),
    unavailable: null,
    fix: null,
  };
}

const NGINX_README = `# Quick reference

- **Maintained by**: [the NGINX Docker Maintainers](https://github.com/nginx/docker-nginx)
- **Where to get help**: the Docker Community Slack, Server Fault, Unix & Linux, or Stack Overflow

# Supported tags

- \`1.29.3\`, \`mainline\`, \`1\`, \`1.29\`, \`latest\`
- \`1.29.3-alpine\`, \`mainline-alpine\`, \`1-alpine\`, \`1.29-alpine\`, \`alpine\`
- \`1.28.0\`, \`stable\`, \`1.28\`
- \`1.28.0-alpine\`, \`stable-alpine\`, \`1.28-alpine\`

# What is nginx?

Nginx (pronounced "engine-x") is an open source reverse proxy server for HTTP, HTTPS, SMTP, POP3, and IMAP protocols, as well as a load balancer, HTTP cache, and a web server (origin server). The nginx project started with a strong focus on high concurrency, high performance and low memory usage.

# How to use this image

## Hosting some simple static content

\`\`\`console
$ docker run --name some-nginx -v /some/content:/usr/share/nginx/html:ro -d nginx
\`\`\`

Alternatively, a simple \`Dockerfile\` can be used to generate a new image that includes the necessary content:

\`\`\`dockerfile
FROM nginx
COPY static-html-directory /usr/share/nginx/html
\`\`\`

## Exposing external port

\`\`\`console
$ docker run --name some-nginx -d -p 8080:80 some-content-nginx
\`\`\`

Then you can hit \`http://localhost:8080\` or \`http://host-ip:8080\` in your browser.

## Using environment variables in nginx configuration

Out-of-the-box, nginx doesn't support environment variables inside most configuration blocks. But this image has a function, which will extract environment variables before nginx starts.

| Variable | Default | Purpose |
| --- | --- | --- |
| \`NGINX_ENVSUBST_TEMPLATE_DIR\` | \`/etc/nginx/templates\` | Folder of templates |
| \`NGINX_ENVSUBST_OUTPUT_DIR\` | \`/etc/nginx/conf.d\` | Where the results go |
| \`NGINX_ENTRYPOINT_QUIET_LOGS\` | unset | Silence the entrypoint |

# Image Variants

## \`nginx:<version>\`

This is the defacto image. If you are unsure about what your needs are, you probably want to use this one.

## \`nginx:<version>-alpine\`

This image is based on the popular Alpine Linux project. Alpine Linux is much smaller than most distribution base images (~5MB), and thus leads to much slimmer images in general.
`;

export function repositoryInfo(name: string): RepoInfo {
  const bare = name.replace(/^library\//, "").replace(/^(docker\.io|quay\.io|mcr\.microsoft\.com|ghcr\.io)\//, "").replace(/^library\//, "");
  const hit = [...HUB, ...QUAY, ...MCR].find((h) => h.name.replace(/^library\//, "") === name.replace(/^library\//, ""));
  const registry = name.startsWith("quay.io/") ? "quay.io" : name.startsWith("mcr.microsoft.com/") ? "mcr.microsoft.com" : name.startsWith("ghcr.io/") ? "ghcr.io" : "docker.io";
  return {
    name,
    registry,
    description: hit?.description ?? `${bare} container images`,
    readme: bare === "nginx" ? NGINX_README : `# ${bare}\n\n${hit?.description ?? "A container image."}\n\n## Run it\n\n\`\`\`console\n$ docker run -d ${bare}\n\`\`\`\n`,
    stars: hit?.stars ?? null,
    pulls: hit?.pulls ?? null,
    updated: isoAgo(2 * DAY + 3 * HOUR),
    publisher: hit?.official ? "Docker Official Image" : (bare.split("/")[0] ?? null),
    official: !!hit?.official,
    url: registry === "docker.io" ? `https://hub.docker.com/_/${bare}` : `https://${registry}/repository/${bare}`,
  };
}

export function hubTags(repository: string): HubTag[] {
  const bare = repository.replace(/^library\//, "").split("/").pop() ?? repository;
  const all = ["linux/amd64", "linux/arm64", "linux/arm/v7", "linux/386", "linux/ppc64le", "linux/s390x"];
  const sets: Record<string, string[]> = {
    nginx: ["latest", "mainline", "1.29.3", "1.29", "1", "alpine", "1.29-alpine", "1.29.3-alpine", "alpine-slim", "1.29-alpine-slim", "stable", "1.28.0", "1.28", "stable-alpine", "1.28-alpine", "perl", "alpine-perl", "otel", "alpine-otel"],
    redis: ["latest", "8", "8.2", "8.2.3", "alpine", "8-alpine", "8.2-alpine", "bookworm", "8-bookworm", "7.4", "7.4-alpine", "7.2", "7.2-alpine"],
    postgres: ["latest", "18", "18.1", "17", "17.7", "17-alpine", "17.7-alpine", "16", "16-alpine", "15", "15-alpine", "bookworm", "trixie"],
    node: ["latest", "current", "25", "lts", "24", "24-alpine", "22", "22-alpine", "22-slim", "22-bookworm", "20", "20-alpine"],
  };
  const names = sets[bare] ?? ["latest", "2", "2.1", "2.1.4", "alpine", "2-alpine", "1", "1.9"];
  const next = rng(`tags:${bare}`);
  // GitHub's registry only lists tag names; the Tags table reads sizes and dates from manifests.
  const namesOnly = repository.startsWith("ghcr.io/");
  return names.map((n, i) => ({
    name: n,
    updated: namesOnly ? null : isoAgo(i < 6 ? (i + 1) * 9 * HOUR : (i + 2) * 3 * DAY),
    sizeBytes: namesOnly ? null : Math.round((n.includes("alpine") ? 18_000_000 : 62_000_000) * (0.85 + next() * 0.3)),
    platforms: namesOnly ? [] : n.includes("perl") || n.includes("otel") ? all.slice(0, 2) : all.slice(0, n.includes("alpine") ? 6 : 5),
  }));
}

// ───────────── Diagnostics ─────────────

export const healthChecks = (engine: EngineKind | null): HealthCheck[] => {
  const info = engines.find((e) => e.kind === engine);
  const version = info && "version" in info.state ? info.state.version : "";
  return [
  info
    ? { id: "engine", label: info.displayName, status: "ok", summary: `Ready · version ${version}`, detail: info.executable, durationMs: 182 }
    : { id: "engine", label: "Engine", status: "warn", summary: "No engine is selected.", detail: null, durationMs: null },
  ...(engine ? [{ id: "engine-response", label: "Engine response", status: "ok" as const, summary: `Listed ${allDefs().length} containers in 96 ms`, detail: null, durationMs: 96 }] : []),
  { id: "registry-hub", label: "Docker Hub", status: "ok", summary: "Reachable in 214 ms", detail: "registry-1.docker.io", durationMs: 214 },
  { id: "registry-ghcr", label: "GitHub Container Registry", status: "ok", summary: "Reachable in 131 ms", detail: "ghcr.io", durationMs: 131 },
  { id: "registry-quay", label: "Quay", status: "warn", summary: "Reachable in 1,742 ms", detail: "quay.io", durationMs: 1_742 },
  { id: "registry-mcr", label: "Microsoft Artifact Registry", status: "ok", summary: "Reachable in 88 ms", detail: "mcr.microsoft.com", durationMs: 88 },
  { id: "data-folder", label: "Quayside data folder", status: "ok", summary: "Writable", detail: onMac ? "/Users/dev/.quayside" : onLinux ? "/home/dev/.quayside" : "C:\\Users\\dev\\.quayside", durationMs: null },
  { id: "disk", label: "Free disk space", status: "ok", summary: "212 GB free", detail: null, durationMs: null },
  { id: "logs", label: "Quayside logs", status: "info", summary: "7 files · 3.8 MB · keeping 7 days, up to 100.0 MB", detail: onMac ? "/Users/dev/Library/Logs/dev.quayside.app" : onLinux ? "/home/dev/.local/share/dev.quayside.app/logs" : "C:\\Users\\dev\\AppData\\Local\\dev.quayside.app\\logs", durationMs: null },
  ];
};

const PULL_DENIED = [
  "Pulling shop/api:1.4 from registry-1.docker.io",
  "Trying to pull registry-1.docker.io/shop/api:1.4...",
  "Error: initializing source docker://shop/api:1.4: reading manifest 1.4 in registry-1.docker.io/shop/api: requested access to the resource is denied",
  "Error response from daemon: pull access denied for shop/api, repository does not exist or may require 'docker login'",
].join("\n");

let callSeq = 0;
const CALL_TEMPLATES: [Call["kind"], string, string, number, Call["outcome"]?, string?, string?][] = [
  ["command", "wslc container list", "wslc.exe container list --all --format json", 96],
  ["command", "wslc image list", "wslc.exe image list --format json", 71],
  ["command", "wslc volume list", "wslc.exe volume list --format json", 54],
  ["command", "wslc network list", "wslc.exe network list --format json", 49],
  ["stream", "wslc stats", "wslc.exe stats --format json", 3_004],
  ["stream", "wslc events", "wslc.exe events --format json", 61_000],
  ["command", "wslc container inspect", `wslc.exe container inspect ${containerId("shop-api-1").slice(0, 12)}`, 38],
  ["command", "wslc image inspect", "wslc.exe image inspect shop-api:latest", 42],
  ["stream", "wslc logs", `wslc.exe logs --follow --timestamps --tail 1000 ${containerId("shop-api-1").slice(0, 12)}`, 184_220],
  ["http", "GET registry-1.docker.io", "GET https://registry-1.docker.io/v2/library/nginx/manifests/1.29-alpine", 312],
  ["http", "GET hub.docker.com", "GET https://hub.docker.com/v2/search/repositories?query=redis&page_size=25", 268],
  ["command", "wslc compose ps", `wslc.exe compose --project-name shop --file ${SHOP_FILE} ps --format json`, 211],
  ["command", "wslc image inspect", "wslc.exe image inspect mysql:8.4", 33, "rejected", "Error: No such image: mysql:8.4"],
  ["command", "wslc image pull", "wslc.exe image pull shop/api:1.4", 2_140, "error", "Pull access denied for shop/api, repository does not exist or may require 'docker login'", PULL_DENIED],
  ["command", "wslc container exec", `wslc.exe container exec ${containerId("shop-db-1").slice(0, 12)} pg_isready -U shop`, 128],
  ["http", "GET ghcr.io", "GET https://ghcr.io/v2/", 133],
  ["command", "trivy image", "trivy.exe image --format json --quiet shop-api:latest", 14_820],
  ["http", "GET quay.io", "GET https://quay.io/api/v1/find/repositories?query=keycloak", 1_742, "timedOut", "Timed out"],
  // An agent at work through the MCP server; for these the last field is what you answered.
  ["mcp", "MCP · list_containers", 'Visual Studio Code · list_containers {"running":true}', 6],
  ["mcp", "MCP · get_logs", 'Visual Studio Code · get_logs {"container":"shop-api-1","lines":200}', 41],
  ["mcp", "MCP · get_preflight", "Visual Studio Code · read quayside://apps/shop/preflight", 312],
  ["mcp", "MCP · restart_container", 'Visual Studio Code · restart_container {"container":"shop-api-1"}', 6_240, "ok", "Allowed by you"],
];

function hexId(seed: string, length: number) {
  const next = rng(seed);
  return Array.from({ length }, () => Math.floor(next() * 16).toString(16)).join("");
}

function makeCall(at: number, template = CALL_TEMPLATES[callSeq % CALL_TEMPLATES.length]): Call {
  const [kind, operation, detail, ms, outcome, error, output] = template;
  const jitter = rng(`call${callSeq}`)();
  const durationMs = Math.round(ms * (0.7 + jitter * 0.6));
  const ids = { traceId: hexId(`trace${callSeq}`, 32), spanId: hexId(`span${callSeq}`, 16) };
  if (kind === "mcp") return { id: ++callSeq, at, kind, operation, detail, durationMs, outcome: outcome ?? "ok", status: error ?? null, error: null, ...ids };
  const status = kind === "http" ? (outcome ? null : "200") : outcome === "error" ? "1" : outcome ? null : "0";
  return { id: ++callSeq, at, kind, operation, detail, durationMs, outcome: outcome ?? "ok", status, error: error ?? null, output: output ?? null, ...ids };
}

/** A Docker client's request and the engine commands Quayside ran to answer it, as one trace. */
function dockerApiTrace(at: number): Call[] {
  const parent = makeCall(at, ["dockerApi", "Docker API · POST /containers/{id}/start", `POST /containers/${containerId("shop-api-1").slice(0, 12)}/start`, 640]);
  parent.status = "204";
  const child = (offset: number, template: (typeof CALL_TEMPLATES)[number]) => ({ ...makeCall(at + offset, template), traceId: parent.traceId, parentId: parent.spanId });
  const id = containerId("shop-api-1").slice(0, 12);
  return [
    parent,
    child(4, ["command", "wslc container inspect", `wslc.exe container inspect ${id}`, 38]),
    child(48, ["command", "wslc container start", `wslc.exe container start ${id}`, 512]),
  ];
}

const history: Call[] = [];
for (let i = 0; i < 140; i++) history.push(makeCall(NOW - (140 - i) * 4_100));
history.push(...dockerApiTrace(NOW - 2_000));

/** Adds a call to the log, as a feature's fixture records what its commands did. */
export function recordCall(call: Omit<Call, "id">): Call {
  const c = { ...call, id: ++callSeq };
  history.push(c);
  return c;
}

export function calls(since: number): Call[] {
  const fresh = history.filter((c) => Number(c.id) > since);
  if (since > 0 && Math.random() < 0.7) {
    const c = makeCall(Date.now(), CALL_TEMPLATES[Math.floor(Math.random() * 6)]);
    history.push(c);
    fresh.push(c);
  }
  return fresh;
}

// ───────────── Network diagnostics ─────────────

function endpoints(): NetEndpoint[] {
  return allDefs().map((d) => ({ id: containerId(d.name), name: d.name, service: d.service, project: d.project, running: d.state === "running", ports: d.ports.map((p) => p.containerPort), udpPorts: [], networks: d.networks }));
}

const startBeforeReady: NetFinding = {
  id: "start-before-ready:web:api",
  kind: "start-before-ready",
  severity: "warning",
  containers: ["web", "api"],
  title: "web may start before api is ready",
  detail: "web waits only for api to start, but api has a health check. Until it passes, api may refuse connections, so web can fail on its first tries.",
  fix: "Make web wait until api is healthy.",
  snippet: "depends_on:\n  api:\n    condition: service_healthy",
};

const dashboardNote: NetFinding = {
  id: "default-bridge:aspire-dashboard",
  kind: "default-bridge",
  severity: "note",
  containers: ["aspire-dashboard"],
  title: "aspire-dashboard is on the default bridge",
  detail: "Containers on the default bridge network can't reach each other by name. The shop services can send telemetry to it only by IP address, which changes when it restarts.",
  fix: "Put it on a network you create, and connect the services that send it telemetry.",
  snippet: "wslc network create telemetry\nwslc network connect telemetry aspire-dashboard",
};

export function netOverview(scope: NetScope): NetOverview {
  const all = endpoints();
  const view = (name: string) => {
    const n = netDefs().find((x) => x.name === name)!;
    return { name, driver: n.driver, internal: n.internal, dns: name !== "bridge", gateway: n.gateway };
  };
  let container: NetOverview["container"] = null;
  let findings: NetFinding[] = [];
  let proxies: NetOverview["proxies"] = [];
  if (scope.kind === "container") {
    const def = defOf(scope.id);
    if (def) {
      container = {
        networkMode: def.networks[0] === "bridge" ? "bridge" : def.networks[0],
        networks: def.networks.map((n) => ({ ...view(n), composeKey: n.startsWith("shop_") ? n.slice(5) : null, ip: def.ips[n] ?? null, aliases: def.service ? [def.service, def.name, containerId(def.name).slice(0, 12)] : [] })),
        ports: def.ports.map((p) => p.containerPort),
      };
      if (def.name === "aspire-dashboard") findings = [dashboardNote];
      if (def.service === "web") findings = [startBeforeReady];
      if (def.service === "web") proxies = [{ kind: "nginx", container: def.name, files: ["/etc/nginx/nginx.conf", "/etc/nginx/conf.d/default.conf"], targets: 1, note: null }];
    }
  } else if (scope.kind === "app") {
    findings = [startBeforeReady];
    proxies = [{ kind: "nginx", container: "shop-web-1", files: ["/etc/nginx/nginx.conf", "/etc/nginx/conf.d/default.conf"], targets: 1, note: null }];
  } else {
    findings = [startBeforeReady, dashboardNote];
    proxies = [{ kind: "nginx", container: "shop-web-1", files: ["/etc/nginx/nginx.conf", "/etc/nginx/conf.d/default.conf"], targets: 1, note: null }];
  }
  return {
    findings,
    endpoints: scope.kind === "app" ? all.filter((e) => e.project === scope.name) : all,
    container,
    proxies,
    helper: { image: "busybox:1.37", installed: true },
    support: { verified: true, note: null },
  };
}

export function traceSteps(request: TraceRequest): TraceReport {
  const source = defOf(request.source);
  const host = request.target.replace(/^https?:\/\//, "").split(/[:/]/)[0];
  const target = allDefs().find((d) => d.service === host || d.name === host);
  const port = request.port ?? (Number(request.target.split(":")[1]?.split("/")[0]) || target?.ports[0]?.containerPort || 80);
  const shared = target?.networks.find((n) => source?.networks.includes(n));
  const ip = target && shared ? target.ips[shared] : null;
  const from = source?.service ?? source?.name ?? "container";
  const cid = source ? containerId(source.name).slice(0, 12) : "";
  const steps: TraceReport["steps"] = [
    { id: "probe", title: "Start a probe", status: "pass", summary: `Joined ${from}'s network namespace`, explanation: null, evidence: [{ command: `wslc run --rm --network container:${cid} busybox:1.37 true`, output: "" }], elapsedMs: 340 },
    {
      id: "resolve",
      title: `Look up ${host}`,
      status: ip ? "pass" : "fail",
      summary: ip ? `${host} is ${ip}` : `${host} doesn't resolve`,
      explanation: ip ? `The engine's DNS server (127.0.0.11) answers for containers on ${shared}.` : `${host} isn't on any network ${from} is on.`,
      evidence: [{ command: `nslookup ${host}`, output: ip ? `Server:\t\t127.0.0.11\nAddress:\t127.0.0.11:53\n\nNon-authoritative answer:\nName:\t${host}\nAddress: ${ip}\n` : `** server can't find ${host}: NXDOMAIN` }],
      elapsedMs: 10,
    },
    { id: "network", title: "Shared network", status: shared ? "pass" : "fail", summary: shared ? `Both are on ${shared}` : "No shared network", explanation: null, evidence: [], elapsedMs: null },
    { id: "listen", title: `${host} listens on ${port}`, status: "pass", summary: `Port ${port} is open on all addresses`, explanation: null, evidence: [{ command: "netstat -tln", output: `Active Internet connections (only servers)\nProto Recv-Q Send-Q Local Address           Foreign Address         State\ntcp        0      0 0.0.0.0:${port}            0.0.0.0:*               LISTEN\ntcp        0      0 127.0.0.11:40139        0.0.0.0:*               LISTEN` }], elapsedMs: 20 },
    { id: "connect", title: `Connect to ${ip ?? host}:${port}`, status: "pass", summary: "Connected", explanation: null, evidence: [{ command: `nc -z -w 3 ${host} ${port}`, output: "" }], elapsedMs: 0 },
  ];
  if (port === 3000 || port === 80) {
    steps.push({ id: "http", title: "HTTP request", status: "pass", summary: `GET /health answered 200 OK`, explanation: null, evidence: [{ command: `wget -S -O- http://${host}:${port}/health`, output: `Connecting to ${host}:${port} (${ip}:${port})\n  HTTP/1.1 200 OK\n  Content-Type: application/json; charset=utf-8\n  Content-Length: 49\n  Connection: close\n\n{"status":"ok","db":"fulfilled","cache":"fulfilled"}` }], elapsedMs: 30 });
  }
  return {
    engine: "wslc",
    source: from,
    target: request.target,
    host,
    port,
    protocol: "tcp",
    url: /^https?:/.test(request.target) ? request.target : null,
    targetContainer: target?.name ?? null,
    helperImage: "busybox:1.37",
    startedMs: Date.now(),
    steps,
    verdict: { status: "pass", summary: `${from} can reach ${host} on port ${port}.`, fix: null, snippet: null },
  };
}

export const preflight = (file: string): Preflight => ({ findings: file === SHOP_FILE ? [startBeforeReady] : [], checkedMs: Date.now() - 40_000 });

// ───────────── Watch ─────────────

let eventId = 40;
const ev = (agoSec: number, kind: WatchStatus["events"][number]["kind"], service: string | null, message: string, files: string[] = [], tookMs: number | null = null, detail: string | null = null, jobId: string | null = null) => ({
  id: eventId--,
  atMs: msAgo(agoSec),
  kind,
  service,
  message,
  detail,
  files,
  moreFiles: 0,
  jobId,
  tookMs,
});

export const watchStatus = (engine: EngineKind): WatchStatus[] => [
  {
    engine,
    app: "shop",
    file: SHOP_FILE,
    state: "watching",
    activity: null,
    services: ["api", "web", "worker"],
    startedMs: msAgo(3 * HOUR + 5 * MIN),
    stoppedReason: null,
    remembered: true,
    events: [
      ev(38, "synced", "web", "Synced 2 files to web", [`${SHOP_DIR}\\web\\public\\index.html`, `${SHOP_DIR}\\web\\public\\assets\\app-9e02aa.css`], 41),
      ev(4 * MIN + 12, "restarted", "api", "Synced 1 file and restarted api", [`${SHOP_DIR}\\api\\src\\routes\\cart.ts`], 1_830),
      ev(9 * MIN, "ran", "worker", "Synced 1 file and ran kill -HUP 1 in worker", [`${SHOP_DIR}\\worker\\worker\\jobs\\orders.py`], 212),
      ev(17 * MIN, "rebuilt", "api", "Rebuilt api and recreated its container", [`${SHOP_DIR}\\api\\package.json`], 31_400, null, builds[0].id),
      ev(17 * MIN + 32, "rebuilding", "api", "package.json changed, rebuilding api", [`${SHOP_DIR}\\api\\package.json`], null, null, builds[0].id),
      ev(26 * MIN, "failed", "api", "Couldn't restart api", [`${SHOP_DIR}\\api\\src\\routes\\checkout.ts`], 2_100, "api exited with code 1 right after restarting: SyntaxError: Unexpected token '}' in /app/src/routes/checkout.ts:88"),
      ev(29 * MIN, "synced", "web", "Synced 1 file to web", [`${SHOP_DIR}\\web\\public\\index.html`], 36),
      ev(3 * HOUR + 5 * MIN, "started", null, "Watching api, web and worker"),
    ],
  },
];

export const watchProposal = (file: string): WatchProposal => ({
  file,
  services: file === SHOP_FILE ? [] : [{ name: "ghost", rules: [{ action: "sync+restart", path: "./content/themes", target: "/var/lib/ghost/content/themes", ignore: ["node_modules/"], why: "Theme files are read at startup, so Ghost restarts to pick them up." }], snippet: "    develop:\n      watch:\n        - action: sync+restart\n          path: ./content/themes\n          target: /var/lib/ghost/content/themes", afterLine: 14 }],
  canApply: true,
  blocked: null,
  hash: hex(`proposal:${file}`, 16),
});

// ───────────── Updates, Aspire ─────────────

export const updateInfo = (): UpdateInfo => ({
  version: NEXT_VERSION,
  currentVersion: APP_VERSION,
  dateMs: NOW - 2 * DAY * 1000,
  notes: `### What's new\n\n- **Watch** now shows each rebuild's steps live, and links to it in Builds.\n- **Network checks** trace requests over HTTPS, with the certificate the server sent.\n- **Images** can be compared layer by layer.\n\n### Fixes\n\n- Logs no longer jump when a long JSON line wraps.\n- The terminal keeps its scrollback when you switch tabs.\n- Podman machines that start slowly no longer show as stopped.`,
  downloaded: false,
});

export const aspireInfo = () => ({ path: "C:\\Users\\dev\\.aspire\\bin\\aspire.exe", version: "13.0.2+3a4b2c1" });
