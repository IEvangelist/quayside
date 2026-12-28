/**
 * Bake, builders and BuildKit history (docs/specs/w2-builds-bake.md): the shop's docker-bake.hcl
 * read and baked target by target, each target joining the build history; Docker Engine's builders
 * made, used, started, stopped and removed; and the builds BuildKit recorded. Each engine's support
 * is added to the world's engines here, as `capabilities()` in src-tauri/src/engine/mod.rs reports it.
 */
import type { Builder, BuilderNode, BuildRecord, BuildStep, EngineErrorPayload, EngineInfo, EngineKind } from "../../../src/lib/api";
import type {
  BakeDefinition,
  BakeFolder,
  BakeRequest,
  BakeTarget,
  HistoryAbility,
  HistoryDetail,
  HistoryList,
  HistoryRecord,
  NewBuilder,
  Planned,
  RunReport,
  SetupReport,
  SetupStep,
  TargetRun,
} from "../../../src/lib/buildkit";
import { builds } from "../more";
import { job, saveAnswers, sender, timeline, type Handler } from "../plumbing";
import { DAY, HOUR, MIN, hex, isoAgo, msAgo } from "../util";
import { SHOP_DIR, engines, onLinux, onMac, scenario } from "../world";

const ID = "w2-builds-bake";

export const scenarios = {
  [ID]: "Docker Engine with the shop's docker-bake.hcl, a past Bake run in the build history, three builders and BuildKit's records",
  [`${ID}-failed`]: "Baking the shop fails: api's npm ci can't install from an out-of-date lock file, and Bake stops the rest",
  [`${ID}-error`]: "Bake can't read docker-bake.hcl: a tag uses a variable the file never defines",
  [`${ID}-empty`]: "A Bake file with no targets, nothing baked before, only the engine's own builder and no BuildKit records",
  [`${ID}-unreachable`]: "Making a remote builder fails: nothing answers at its address, so it's made but doesn't start",
  [`${ID}-old-buildx`]: "Docker Engine's Buildx is too old to have BuildKit history",
  [`${ID}-wslc`]: "WSL Containers is in use: Bake, making builders, cache options and BuildKit history say why they aren't there",
};

const is = (name: string) => scenario === `${ID}-${name}`;
/** This feature's scenarios on Docker Engine; the rest of the demo keeps its own builds and builders. */
const ours = (scenario === ID || scenario.startsWith(`${ID}-`)) && !is("wslc");

// ───────────── What each engine can do ─────────────

const no = (reason: string) => ({ support: "unsupported" as const, reason });
const yes = { support: "available" as const };

function capabilities(kind: EngineKind): EngineInfo["capabilities"] {
  const manage =
    kind === "docker"
      ? yes
      : kind === "wslc"
        ? no("WSL Containers builds with its own builder, and wslc build can't use another, so Quayside doesn't make or choose builders there.")
        : kind === "podman"
          ? no("Podman builds with Buildah, which has no builders to make or choose.")
          : no("Apple's engine builds with the one builder in its own VM.");
  const bake =
    kind === "docker"
      ? yes
      : kind === "wslc"
        ? no("Bake would run inside WSL Containers' session, which can't read the files on this PC. Use Docker Engine to bake, or build each image on its own.")
        : kind === "podman"
          ? no("Podman builds with Buildah, which has no Bake. Build each image on its own, or use Docker Engine to bake.")
          : no("Apple's builder has no Bake. Build each image on its own.");
  const history =
    kind === "docker"
      ? yes
      : kind === "wslc"
        ? no("The Buildx in WSL Containers' session has no history command.")
        : kind === "podman"
          ? no("Podman builds with Buildah, which keeps no BuildKit history.")
          : no("Apple's builder keeps no BuildKit history Quayside can read.");
  const cache = (k: "local" | "registry" | "inline") =>
    kind === "docker" || (kind === "podman" && k === "registry")
      ? yes
      : kind === "podman"
        ? no(k === "local" ? "Podman keeps a build cache in a registry repository, not in a folder." : "Podman can't write a cache into the image; it pushes cached steps to a registry repository instead.")
        : kind === "wslc"
          ? no("WSL Containers' build has no cache options. Use Docker Engine to read or save a build cache.")
          : no("Apple's builder takes no cache options from Quayside yet.");
  return [
    { feature: "builds.builders", ...manage },
    { feature: "builds.bake", ...bake },
    { feature: "builds.history", ...history },
    { feature: "builds.cache.local", ...cache("local") },
    { feature: "builds.cache.registry", ...cache("registry") },
    { feature: "builds.cache.inline", ...cache("inline") },
  ];
}

for (const e of engines) e.capabilities.push(...capabilities(e.kind));

// ───────────── The shop's Bake definition ─────────────

const DIGEST_NODE = hex("digest:node");
const DIGEST_PY = hex("digest:python");
const DIGEST_NGINX = hex("digest:nginx");

interface StepSpec {
  instruction: string;
  /** How the step ends, and how long it takes. */
  ends: "done" | "cached" | "failed";
  ms: number;
  stage?: string;
  output?: string[];
}

interface TargetSpec {
  name: string;
  description: string | null;
  context: string;
  dockerfile: string;
  stage: string | null;
  tags: string[];
  platforms: string[];
  /** `target:` contexts: name → the target it comes from. */
  contexts: Record<string, string>;
  args: Record<string, string>;
  cacheFrom: string[];
  cacheTo: string[];
  outputs: string[];
  steps: StepSpec[];
}

const npmCiFails = is("failed");

const TARGETS: TargetSpec[] = [
  {
    name: "node-base",
    description: "Node 22 on Alpine with tini, for every Node image",
    context: ".",
    dockerfile: "docker/node-base.Dockerfile",
    stage: null,
    tags: [],
    platforms: ["linux/amd64", "linux/arm64"],
    contexts: {},
    args: {},
    cacheFrom: [],
    cacheTo: [],
    outputs: ["type=cacheonly"],
    steps: [
      { instruction: `FROM docker.io/library/node:22-alpine@sha256:${DIGEST_NODE}`, ends: "done", ms: 300 },
      { instruction: "RUN apk add --no-cache tini", ends: "cached", ms: 0 },
      { instruction: "WORKDIR /app", ends: "cached", ms: 0 },
    ],
  },
  {
    name: "api",
    description: "The shop's API",
    context: "api",
    dockerfile: "api/Dockerfile",
    stage: null,
    tags: ["shop-api:2.4.0", "ghcr.io/contoso/shop-api:2.4.0"],
    platforms: ["linux/amd64", "linux/arm64"],
    contexts: { base: "node-base" },
    args: { NODE_ENV: "production" },
    cacheFrom: ["type=registry,ref=ghcr.io/contoso/shop-api:cache"],
    cacheTo: ["type=registry,ref=ghcr.io/contoso/shop-api:cache,mode=max"],
    outputs: ["type=docker"],
    steps: [
      { instruction: "FROM base AS build", ends: "done", ms: 120, stage: "build" },
      { instruction: "COPY package.json package-lock.json ./", ends: "cached", ms: 0, stage: "build" },
      {
        instruction: "RUN npm ci",
        ends: npmCiFails ? "failed" : "cached",
        ms: npmCiFails ? 4_900 : 0,
        stage: "build",
        output: npmCiFails
          ? [
              "npm error code EUSAGE",
              "npm error `npm ci` can only install packages when your package.json and package-lock.json or npm-shrinkwrap.json are in sync. Please update your lock file with `npm install` before continuing.",
              "npm error Missing: zod@4.1.12 from lock file",
            ]
          : [],
      },
      { instruction: "COPY src ./src", ends: "done", ms: 140, stage: "build" },
      { instruction: "RUN npm run build", ends: "done", ms: 3_200, stage: "build", output: ["> shop-api@2.4.0 build", "> tsc -p tsconfig.json"] },
      { instruction: "COPY --from=build --chown=node:node /src/dist ./dist", ends: "done", ms: 210 },
    ],
  },
  {
    name: "worker",
    description: "Background jobs in Python",
    context: "worker",
    dockerfile: "worker/Dockerfile",
    stage: null,
    tags: ["shop-worker:2.4.0", "ghcr.io/contoso/shop-worker:2.4.0"],
    platforms: ["linux/amd64", "linux/arm64"],
    contexts: {},
    args: { PYTHON_VERSION: "3.12" },
    cacheFrom: [],
    cacheTo: [],
    outputs: ["type=docker"],
    steps: [
      { instruction: `FROM docker.io/library/python:3.12-slim@sha256:${DIGEST_PY}`, ends: "done", ms: 280 },
      { instruction: "WORKDIR /srv/worker", ends: "cached", ms: 0 },
      { instruction: "COPY requirements.txt .", ends: "cached", ms: 0 },
      { instruction: "RUN pip install --no-cache-dir -r requirements.txt", ends: "cached", ms: 0 },
      { instruction: "COPY --chown=worker worker ./worker", ends: "done", ms: 160 },
    ],
  },
  {
    name: "web",
    description: "The storefront, served by nginx",
    context: "web",
    dockerfile: "web/Dockerfile",
    stage: null,
    tags: ["shop-web:2.4.0", "ghcr.io/contoso/shop-web:2.4.0"],
    platforms: ["linux/amd64", "linux/arm64"],
    contexts: { "node-base": "node-base" },
    args: {},
    cacheFrom: [],
    cacheTo: [],
    outputs: ["type=docker"],
    steps: [
      { instruction: "FROM node-base AS build", ends: "done", ms: 90, stage: "build" },
      { instruction: "COPY package.json package-lock.json ./", ends: "cached", ms: 0, stage: "build" },
      { instruction: "RUN npm ci", ends: "cached", ms: 0, stage: "build" },
      { instruction: "COPY . .", ends: "done", ms: 180, stage: "build" },
      { instruction: "RUN npm run build", ends: "done", ms: 5_400, stage: "build", output: ["vite v7.1.3 building for production...", "✓ 412 modules transformed.", "✓ built in 4.81s"] },
      { instruction: `FROM docker.io/library/nginx:1.27-alpine@sha256:${DIGEST_NGINX}`, ends: "cached", ms: 0 },
      { instruction: "COPY --from=build /src/dist /usr/share/nginx/html", ends: "done", ms: 120 },
    ],
  },
  {
    name: "api-test",
    description: "Runs the API's tests; keeps no image",
    context: "api",
    dockerfile: "api/Dockerfile",
    stage: "test",
    tags: [],
    platforms: [],
    contexts: { base: "node-base" },
    args: { NODE_ENV: "test" },
    cacheFrom: ["type=registry,ref=ghcr.io/contoso/shop-api:cache"],
    cacheTo: [],
    outputs: ["type=cacheonly"],
    steps: [
      { instruction: "FROM base AS build", ends: "cached", ms: 0, stage: "build" },
      { instruction: "RUN npm ci", ends: "cached", ms: 0, stage: "build" },
      { instruction: "COPY src ./src", ends: "done", ms: 140, stage: "test" },
      { instruction: "RUN npm test", ends: "done", ms: 6_100, stage: "test", output: ["> shop-api@2.4.0 test", "> vitest run", "", " ✓ 84 tests passed (6 files)"] },
    ],
  },
];

const GROUPS = [
  { name: "default", description: null, members: ["api", "worker", "web"] },
  { name: "release", description: "Every image the shop ships", members: ["api", "worker", "web"] },
  { name: "ci", description: "What CI builds: the images and the API's tests", members: ["release", "api-test"] },
];

const VARIABLES = [
  { name: "REGISTRY", value: "ghcr.io/contoso", description: "Where release images are pushed" },
  { name: "TAG", value: "2.4.0", description: "The version every image is tagged with" },
  { name: "NODE_VERSION", value: "22", description: null },
];

const expand = (name: string): string[] => {
  const group = GROUPS.find((g) => g.name === name);
  return group ? group.members.flatMap(expand) : [name];
};

const join = (folder: string, path: string) => (path === "." ? folder : `${folder}\\${path.replaceAll("/", "\\")}`);

function bakeTarget(t: TargetSpec, folder: string): BakeTarget {
  return {
    name: t.name,
    description: t.description,
    context: t.context,
    contextPath: join(folder, t.context),
    dockerfile: t.dockerfile.split("/").pop() ?? t.dockerfile,
    dockerfilePath: join(folder, t.dockerfile),
    dockerfileInline: null,
    tags: t.tags,
    args: Object.entries(t.args).map(([key, value]) => ({ key, value })),
    stage: t.stage,
    platforms: t.platforms,
    contexts: Object.entries(t.contexts).map(([name, target]) => ({ name, source: `target:${target}`, target })),
    dependsOn: [...new Set(Object.values(t.contexts))],
    cacheFrom: t.cacheFrom,
    cacheTo: t.cacheTo,
    outputs: t.outputs,
    secrets: [],
    network: null,
    noCache: false,
    pull: false,
    groups: GROUPS.filter((g) => g.name !== "default" && expand(g.name).includes(t.name)).map((g) => g.name),
  };
}

function definition(folder: string, files: string[]): BakeDefinition {
  const read = files.length ? files : [`${folder}\\docker-bake.hcl`];
  if (is("empty")) return { folder, files: read, targets: [], groups: [], variables: [], defaultTargets: [], notes: [], tookMs: 412 };
  return {
    folder,
    files: read,
    targets: TARGETS.map((t) => bakeTarget(t, folder)),
    groups: GROUPS.map((g) => ({ ...g, targets: [...new Set(expand(g.name))] })),
    variables: VARIABLES,
    defaultTargets: expand("default"),
    notes: [],
    tookMs: 812,
  };
}

function readError(files: string[]): EngineErrorPayload {
  const file = (files[0] ?? "docker-bake.hcl").split("\\").pop();
  return {
    code: "command",
    message: `${file}:14,25-33: Unknown variable; There is no variable named "REGISTRY".`,
    detail: `ERROR: ${file}:14,25-33: Unknown variable; There is no variable named "REGISTRY".\n\n  13 | target "api" {\n  14 |   tags = ["\${REGISTRY}/shop-api:\${TAG}"]\n  15 | }`,
  };
}

// ───────────── Bake runs, each target a build in the history ─────────────

/** BuildKit's record ids are 25 lowercase letters and digits. */
const recordId = (seed: string) => hex(`bk:${seed}`).replace(/[^0-9a-z]/g, "").slice(0, 25).padEnd(25, "q");

let currentBuilder = "default";

function steps(specs: StepSpec[], startedMs: number, upTo = specs.length): BuildStep[] {
  let t = startedMs + 600;
  return specs.slice(0, upTo).map((s, i) => {
    const start = t;
    t += s.ms;
    return { stage: s.stage ?? null, index: i + 1, total: specs.length, instruction: s.instruction, status: s.ends, output: s.output ?? [], startedMs: start, finishedMs: t };
  });
}

function record(t: TargetSpec, folder: string, files: string[], asked: string[], run: string, startedMs: number, status: BuildRecord["status"], progressSteps: BuildStep[], error: string | null = null): BuildRecord {
  const id = hex(`bake:${run}:${t.name}`).replace(/^(.{8})(.{4})(.{4})(.{4})(.{12}).*$/, "$1-$2-$3-$4-$5");
  return {
    id,
    engine: "docker",
    spec: {
      context: join(folder, t.context),
      dockerfile: join(folder, t.dockerfile),
      tags: t.tags,
      buildArgs: Object.entries(t.args).map(([key, value]) => ({ key, value })),
      target: t.stage ?? undefined,
      noCache: false,
      pull: false,
    },
    status,
    startedMs,
    finishedMs: status === "running" ? null : (progressSteps.at(-1)?.finishedMs ?? startedMs) + 900,
    progress: { steps: progressSteps, exporting: false, error },
    error,
    logBytes: 9_000 + progressSteps.length * 700,
    bake: { folder, files, target: t.name, asked, run, platforms: t.platforms, builder: null },
    buildkitRef: `${currentBuilder}/${currentBuilder}/${recordId(`${run}:${t.name}`)}`,
  };
}

// The run an hour ago, already in the history.
if (ours && !is("empty")) {
  const run = "c3c1e4a7b0d94f25";
  const started = msAgo(HOUR + 12 * MIN);
  const past = ["node-base", "api", "worker", "web"].map((name, i) => {
    const t = TARGETS.find((x) => x.name === name)!;
    const at = started + (name === "node-base" ? 0 : 1_400) + i * 40;
    return record(t, SHOP_DIR, [], [], run, at, "succeeded", steps(t.steps, at));
  });
  builds.unshift(...past.reverse());
}

/** Every target the run builds, what they build on first, in Bake's order. */
function runOrder(asked: string[]): TargetSpec[] {
  const wanted = (asked.length ? asked : ["default"]).flatMap(expand);
  const out: TargetSpec[] = [];
  const visit = (name: string) => {
    const t = TARGETS.find((x) => x.name === name);
    if (!t || out.includes(t)) return;
    Object.values(t.contexts).forEach(visit);
    out.push(t);
  };
  wanted.forEach(visit);
  return out;
}

const TICK = 600;

function bakeRun(engine: EngineKind, request: BakeRequest, jobId: string, onProgress: unknown): Promise<RunReport> {
  const send = sender<RunReport>(onProgress);
  const folder = request.source.folder;
  const files = request.source.files;
  const run = hex(`run:${Date.now()}`).slice(0, 16);
  const order = runOrder(request.targets);
  if (order.length === 0) return Promise.reject({ code: "invalidInput", message: "Bake found nothing to build there.", detail: null } satisfies EngineErrorPayload);
  const now = Date.now();
  const records = order.map((t) => {
    const r = record(t, folder, files, request.targets, run, now, "running", []);
    r.spec.noCache = request.options.noCache;
    r.spec.pull = request.options.pull;
    r.spec.builder = request.options.builder ?? undefined;
    r.bake!.builder = request.options.builder ?? null;
    return r;
  });
  builds.unshift(...[...records].reverse());
  // How far each target is: steps done, and whether its current step has started.
  const state = order.map(() => ({ next: 0, running: false, exporting: false, ended: false }));
  let error: string | null = null;

  const report = (finished: boolean): RunReport => ({
    run,
    targets: order.map((t, i): TargetRun => ({ name: t.name, build: records[i].id, status: records[i].status, progress: records[i].progress })),
    error,
    finished,
  });
  const ready = (i: number) => Object.values(order[i].contexts).every((dep) => {
    const at = order.findIndex((t) => t.name === dep);
    return at < 0 || records[at].status === "succeeded";
  });
  const setStep = (i: number, upTo: number, last: BuildStep["status"] | null) => {
    const r = records[i];
    const list = steps(order[i].steps, r.startedMs, upTo);
    if (last && list.length) {
      const final = list[list.length - 1];
      final.status = last;
      if (last === "running") final.finishedMs = null;
      if (last === "running") final.output = [];
    }
    r.progress = { ...r.progress, steps: list };
  };
  const finishTarget = (i: number, status: BuildRecord["status"], why: string | null = null) => {
    const r = records[i];
    r.status = status;
    r.finishedMs = Date.now();
    r.progress = { ...r.progress, exporting: false, error: why };
    r.error = why;
    state[i].ended = true;
  };

  return job<RunReport>(jobId, (resolve, reject) => {
    const timer = window.setInterval(() => {
      order.forEach((t, i) => {
        const s = state[i];
        if (s.ended || !ready(i)) return;
        if (s.exporting) return finishTarget(i, "succeeded");
        if (s.running) {
          const spec = t.steps[s.next];
          s.running = false;
          s.next++;
          if (spec.ends === "failed") {
            setStep(i, s.next, "failed");
            const why = `process "/bin/sh -c ${spec.instruction.replace(/^RUN /, "")}" did not complete successfully: exit code: 1`;
            error = `target ${t.name}: failed to solve: ${why}`;
            finishTarget(i, "failed", why);
            // Bake stops the rest when one fails.
            order.forEach((_, j) => {
              if (state[j].ended) return;
              const running = state[j].running;
              setStep(j, state[j].next + (running ? 1 : 0), running ? "cancelled" : null);
              finishTarget(j, "cancelled");
            });
            return;
          }
          setStep(i, s.next, null);
        }
        // Cached steps come back at once; the next one that runs starts now.
        while (s.next < t.steps.length && t.steps[s.next].ends === "cached") s.next++;
        if (s.next >= t.steps.length) {
          setStep(i, s.next, null);
          s.exporting = true;
          records[i].progress = { ...records[i].progress, exporting: true };
          return;
        }
        s.running = true;
        setStep(i, s.next + 1, "running");
      });
      const done = state.every((s) => s.ended);
      send(report(done));
      if (!done) return;
      window.clearInterval(timer);
      const failed = records.filter((r) => r.status === "failed");
      if (failed.length === 0) return resolve(report(true));
      const first = failed[0];
      reject({ code: "command", message: `${first.bake!.target} failed: ${first.error}`, detail: null });
    }, TICK);
    return () => {
      window.clearInterval(timer);
      // Cancelled: what was still going stops where it is.
      order.forEach((_, i) => {
        if (state[i].ended) return;
        setStep(i, state[i].next + (state[i].running ? 1 : 0), state[i].running ? "cancelled" : null);
        finishTarget(i, "cancelled");
      });
    };
  });
}

// ───────────── Builders ─────────────

const GB = 1e9;
const node = (n: Partial<BuilderNode> & Pick<BuilderNode, "name">): BuilderNode => ({
  endpoint: null,
  status: "running",
  buildkit: null,
  platforms: [],
  driverOpts: [],
  flags: [],
  labels: [],
  gc: [],
  error: null,
  ...n,
});

const AMD64 = ["linux/amd64", "linux/amd64/v2", "linux/amd64/v3", "linux/386"];
const MULTI = ["linux/amd64", "linux/arm64", "linux/arm/v7", "linux/riscv64", "linux/ppc64le", "linux/s390x", "linux/386", "linux/arm/v6"];
const defaultGc = [
  { all: false, filters: ["type==source.local", "type==exec.cachemount", "type==source.git.checkout"], keepSeconds: 2 * 86_400, maxUsedBytes: null, reservedBytes: 2.8 * GB, minFreeBytes: null },
  { all: true, filters: [], keepSeconds: null, maxUsedBytes: 20 * GB, reservedBytes: 2.8 * GB, minFreeBytes: 9.4 * GB },
];

function engineBuilder(): Builder {
  return {
    name: "default",
    driver: "docker",
    current: false,
    status: "running",
    buildkit: "v0.35.2",
    platforms: AMD64,
    nodes: 1,
    error: null,
    lastActivity: isoAgo(HOUR),
    details: [node({ name: "default", endpoint: "default", buildkit: "v0.35.2", platforms: AMD64, labels: [{ key: "executor", value: "containerd" }, { key: "hostname", value: "ubuntu" }, { key: "snapshotter", value: "overlayfs" }], gc: defaultGc })],
  };
}

let builderList: Builder[] = ours
  ? [
      engineBuilder(),
      ...(is("empty")
        ? []
        : [
            {
              name: "multiarch",
              driver: "docker-container",
              current: false,
              status: "running",
              buildkit: "v0.35.2",
              platforms: MULTI,
              nodes: 1,
              error: null,
              lastActivity: isoAgo(2 * DAY),
              details: [
                node({
                  name: "multiarch0",
                  endpoint: "unix:///var/run/docker.sock",
                  buildkit: "v0.35.2",
                  platforms: MULTI,
                  driverOpts: [{ key: "default-load", value: "true" }],
                  flags: ["--allow-insecure-entitlement=network.host"],
                  labels: [{ key: "executor", value: "oci" }, { key: "hostname", value: "8c1f4e2b9a07" }],
                  gc: defaultGc,
                }),
              ],
            } satisfies Builder,
            {
              name: "arm-server",
              driver: "remote",
              current: false,
              status: "inactive",
              buildkit: null,
              platforms: ["linux/arm64"],
              nodes: 1,
              error: null,
              lastActivity: null,
              details: [node({ name: "arm-server0", endpoint: "tcp://10.0.0.50:1234", status: "inactive", platforms: ["linux/arm64"] })],
            } satisfies Builder,
          ]),
    ]
  : [];
const markCurrent = () => (builderList = builderList.map((b) => ({ ...b, current: b.name === currentBuilder })));
markCurrent();

const FALLBACK_BUILDERS = (engine: EngineKind): Builder[] =>
  engine === "wslc"
    ? [{ name: "default", driver: "docker", current: true, status: "running", buildkit: "v0.12.5", platforms: ["linux/amd64", "linux/amd64/v2", "linux/amd64/v3", "linux/386"], nodes: 1, error: null }]
    : [
        { name: "default", driver: "docker", current: true, status: "running", buildkit: "v0.35.2", platforms: ["linux/amd64", "linux/amd64/v2", "linux/amd64/v3"], nodes: 1, error: null },
        { name: "multiarch", driver: "docker-container", current: false, status: "inactive", buildkit: null, platforms: ["linux/amd64", "linux/arm64", "linux/arm/v7"], nodes: 1, error: null },
      ];

const builderNamed = (name: string) => {
  const b = builderList.find((x) => x.name === name);
  if (!b) throw { code: "command", message: `ERROR: no builder "${name}" found`, detail: null } satisfies EngineErrorPayload;
  return b;
};
const patchBuilder = (name: string, patch: Partial<Builder>) => (builderList = builderList.map((b) => (b.name === name ? { ...b, ...patch, details: b.details?.map((n) => ({ ...n, status: patch.status ?? n.status })) } : b)));
const contextOwned = (b: Builder, verb: string) => {
  if (b.driver === "docker") throw { code: "invalidInput", message: `${b.name} belongs to a Docker context, so it can't be ${verb}. It runs as long as its engine does.`, detail: null } satisfies EngineErrorPayload;
};

/** Docker Engine runs in WSL on Windows, so files it reads go by their /mnt path there. */
const enginePath = (path: string) => (onMac || onLinux ? path : path.replace(/^([A-Za-z]):\\/, (_, d: string) => `/mnt/${d.toLowerCase()}/`).replaceAll("\\", "/"));
const driverName = (d: NewBuilder["driver"]) => (d.kind === "dockerContainer" ? "docker-container" : d.kind);
const shown = (args: string[]) => ["docker", ...args.map((a) => (a === "" || /[ "]/.test(a) ? `"${a.replaceAll('"', '\\"')}"` : a))].join(" ");

function createArgs(spec: NewBuilder): string[] {
  const d = spec.driver;
  const args = ["buildx", "create", "--name", spec.name, "--driver", driverName(d)];
  if (spec.platforms.length) args.push("--platform", spec.platforms.join(","));
  const opts: string[] = [];
  if (d.kind === "dockerContainer" && d.image) opts.push(`image=${d.image}`);
  if (d.kind === "remote" && d.tls) {
    opts.push(`cacert=${enginePath(d.tls.caCert)}`);
    if (d.tls.cert && d.tls.key) opts.push(`cert=${enginePath(d.tls.cert)}`, `key=${enginePath(d.tls.key)}`);
    if (d.tls.serverName) opts.push(`servername=${d.tls.serverName}`);
  }
  if (d.kind === "kubernetes") {
    if (d.namespace) opts.push(`namespace=${d.namespace}`);
    if (d.replicas) opts.push(`replicas=${d.replicas}`);
  }
  if (spec.load) opts.push("default-load=true");
  for (const o of opts) args.push("--driver-opt", o);
  if (d.kind === "remote") args.push(d.endpoint);
  return args;
}

const sshParts = (endpoint: string) => {
  const m = /^ssh:\/\/(?:([^@/]+)@)?([^:/]+)(?::(\d+))?/.exec(endpoint);
  return { user: m?.[1] ?? null, host: m?.[2] ?? endpoint, port: m?.[3] ?? null };
};
const sshCommand = (endpoint: string) => {
  const { user, host, port } = sshParts(endpoint);
  return ["ssh -o BatchMode=yes -o StrictHostKeyChecking=yes -o ConnectTimeout=10", port && `-p ${port}`, user && `-l ${user}`, `-- ${host} buildctl --version`].filter(Boolean).join(" ");
};

function plan(spec: NewBuilder): Planned[] {
  const out: Planned[] = [];
  const d = spec.driver;
  if (d.kind === "remote" && d.endpoint.startsWith("ssh://")) out.push({ command: sshCommand(d.endpoint), does: "Checks that SSH connects without a password prompt and that the host has buildctl." });
  out.push({ command: shown(createArgs(spec)), does: `Makes ${spec.name}. Nothing starts yet.` });
  const starts =
    d.kind === "dockerContainer"
      ? "Starts BuildKit in a container on this engine, pulling its image the first time."
      : d.kind === "remote"
        ? "Connects to BuildKit and waits until it answers."
        : "Creates BuildKit's deployment in the cluster and waits for its pods.";
  out.push({ command: shown(["buildx", "inspect", "--bootstrap", spec.name]), does: starts });
  if (spec.makeDefault) out.push({ command: shown(["buildx", "use", spec.name]), does: "Makes it the builder docker build and Quayside's builds use." });
  return out;
}

function createBuilder(spec: NewBuilder, jobId: string, onReport: unknown): Promise<SetupReport> {
  const send = sender<SetupReport>(onReport);
  const name = spec.name.trim();
  if (builderList.some((b) => b.name === name)) return Promise.reject({ code: "invalidInput", message: `There's already a builder called ${name}. Choose another name.`, detail: null } satisfies EngineErrorPayload);
  const d = spec.driver;
  const ssh = d.kind === "remote" && d.endpoint.startsWith("ssh://");
  const unreachable = is("unreachable") && d.kind === "remote";
  const step = (id: string, title: string): SetupStep => ({ id, title, status: "pending", summary: "", explanation: null, evidence: [], elapsedMs: null });
  const report: SetupReport = {
    name,
    steps: [...(ssh ? [step("ssh", "Check SSH")] : []), step("create", "Make the builder"), step("start", "Start BuildKit"), step("platforms", "Read what it builds"), ...(spec.makeDefault ? [step("default", "Use it for builds")] : [])],
    verdict: null,
    created: false,
    builder: null,
  };
  const at = (id: string) => report.steps.find((s) => s.id === id)!;
  const begin = (id: string) => () => {
    at(id).status = "running";
    send(structuredClone(report));
  };
  const pass = (id: string, summary: string, ms: number, evidence?: { command: string; output: string }) => () => {
    Object.assign(at(id), { status: "pass", summary, elapsedMs: ms, evidence: evidence ? [evidence] : [] });
    send(structuredClone(report));
  };
  const platforms = spec.platforms.length ? spec.platforms : d.kind === "remote" ? ["linux/arm64"] : MULTI;
  const endpoint = d.kind === "remote" ? d.endpoint : d.kind === "kubernetes" ? `kubernetes:///${name}?deployment=${name}0&kubeconfig=` : "unix:///var/run/docker.sock";
  const made = (): Builder => ({
    name,
    driver: driverName(d),
    current: false,
    status: "running",
    buildkit: "v0.35.2",
    platforms,
    nodes: 1,
    error: null,
    lastActivity: null,
    details: [node({ name: `${name}0`, endpoint, buildkit: "v0.35.2", platforms, driverOpts: spec.load ? [{ key: "default-load", value: "true" }] : [] })],
  });
  const steps: (() => void)[] = [];
  if (ssh) {
    const { host } = sshParts(d.endpoint);
    steps.push(begin("ssh"), pass("ssh", `${host} answers, without asking for a password, and has buildctl github.com/moby/buildkit v0.35.2.`, 640, { command: sshCommand(d.endpoint), output: "buildctl github.com/moby/buildkit v0.35.2 6cd0e5b5e4d2c1a1b9a1c6b5c3e1a2f0d9e8c7b6" }));
  }
  steps.push(begin("create"), () => {
    report.created = true;
    builderList = [...builderList, { ...made(), status: "inactive", buildkit: null }];
    pass("create", `Made ${name} with the ${driverName(d)} driver.`, 310, { command: shown(createArgs(spec)), output: name })();
  });
  steps.push(begin("start"));
  if (unreachable) {
    const why = `Nothing answered at ${d.endpoint} within 20 seconds. Check that buildkitd is running and listening there, as with buildkitd --addr tcp://0.0.0.0:1234, and that no firewall blocks the port.`;
    steps.push(() => {
      Object.assign(at("start"), {
        status: "fail",
        summary: why,
        elapsedMs: 20_040,
        evidence: [{ command: shown(["buildx", "inspect", "--bootstrap", name]), output: `#1 [internal] booting buildkit\n#1 ERROR: context deadline exceeded\nERROR: context deadline exceeded` }],
      });
      for (const s of report.steps) if (s.status === "pending") Object.assign(s, { status: "skipped", summary: "Not run." });
      report.verdict = { status: "fail", summary: `${name} was made, but BuildKit didn't start`, fix: `${why} Remove ${name}, or fix what's wrong and start it again from its menu.`, snippet: null };
      patchBuilder(name, { status: "inactive", error: "context deadline exceeded" });
      send(structuredClone(report));
    });
    return timeline(jobId, 600, steps, () => structuredClone(report));
  }
  steps.push(
    () => {
      at("start").summary = d.kind === "dockerContainer" ? "pulling image moby/buildkit:buildx-stable-1…" : "booting buildkit…";
      send(structuredClone(report));
    },
    pass("start", "BuildKit is running.", d.kind === "dockerContainer" ? 14_200 : 1_900, { command: shown(["buildx", "inspect", "--bootstrap", name]), output: "#1 [internal] booting buildkit\n#1 pulling image moby/buildkit:buildx-stable-1 12.8s done\n#1 creating container buildx_buildkit_" + name + "0 1.4s done\n#1 DONE 14.2s" }),
    begin("platforms"),
    () => {
      patchBuilder(name, { status: "running", buildkit: "v0.35.2" });
      report.builder = builderNamed(name);
      pass("platforms", `BuildKit v0.35.2. Builds ${platforms.length > 3 ? `${platforms.slice(0, 3).join(", ")} and ${platforms.length - 3} more` : platforms.join(", ")}.`, 220)();
    },
  );
  if (spec.makeDefault) {
    steps.push(begin("default"), () => {
      currentBuilder = name;
      markCurrent();
      pass("default", `docker build and Quayside's builds use ${name} now.`, 90, { command: shown(["buildx", "use", name]), output: "" })();
    });
  }
  steps.push(() => {
    report.verdict = { status: "pass", summary: `${name} is ready`, fix: null, snippet: null };
    send(structuredClone(report));
  });
  return timeline(jobId, 600, steps, () => structuredClone(report));
}

// ───────────── BuildKit history ─────────────

const ability = (): HistoryAbility =>
  is("old-buildx")
    ? { list: false, inspect: false, export: false, remove: false, import: false, reason: "This Buildx has no history command. Buildx 0.23 or later has it.", importReason: null }
    : { list: true, inspect: true, export: true, remove: true, import: false, reason: null, importReason: "Import loads a build into Docker Desktop's Builds view, and Docker Desktop isn't the engine here." };

const historyRecord = (name: string | null, seed: string, agoSec: number, tookMs: number, status: string, total: number, cached: number): HistoryRecord => {
  const id = recordId(seed);
  const created = msAgo(agoSec);
  return { reference: `default/default/${id}`, id, name, status, createdMs: created, completedMs: status === "running" ? null : created + tookMs, totalSteps: total, completedSteps: status === "error" ? total - 2 : total, cachedSteps: cached };
};

let history: HistoryRecord[] = ours && !is("empty")
  ? [
      ...["web", "worker", "api", "node-base"].map((target, i) => {
        const b = builds.find((r) => r.bake?.target === target && r.bake.run === "c3c1e4a7b0d94f25");
        const steps = b?.progress.steps ?? [];
        const r = historyRecord(target, `c3c1e4a7b0d94f25:${target}`, HOUR + 12 * MIN - i * 0.04, 9_800 - i * 900, "completed", steps.length + 3, steps.filter((s) => s.status === "cached").length);
        return b?.buildkitRef ? { ...r, id: b.buildkitRef.split("/").pop()!, reference: b.buildkitRef } : r;
      }),
      historyRecord("shop", "terminal-shop", 5 * HOUR, 41_200, "completed", 14, 9),
      historyRecord("api", "editor-api", DAY + 2 * HOUR, 6_400, "error", 8, 3),
      historyRecord("docs-site", "terminal-docs", 3 * DAY, 73_800, "completed", 11, 0),
    ]
  : [];

function detail(id: string): HistoryDetail {
  const r = history.find((x) => x.id === id);
  if (!r) throw { code: "command", message: `ERROR: no record found for ref "${id}"`, detail: null } satisfies EngineErrorPayload;
  const b = builds.find((x) => x.buildkitRef?.endsWith(id));
  const failed = r.status === "error";
  const name = r.name ?? id;
  const target = TARGETS.find((t) => t.name === name);
  return {
    id,
    name: r.name,
    context: b?.spec.context ?? `${SHOP_DIR}\\${name === "shop" ? "" : name}`.replace(/\\$/, ""),
    dockerfile: target?.dockerfile.split("/").pop() ?? "Dockerfile",
    target: target?.stage ?? null,
    platforms: target?.platforms.length ? target.platforms : ["linux/amd64"],
    namedContexts: target ? Object.entries(target.contexts).map(([key, value]) => ({ key, value: `target:${value}` })) : [],
    buildArgs: target ? Object.entries(target.args).map(([key, value]) => ({ key, value })) : [],
    labels: [{ key: "org.opencontainers.image.source", value: "https://github.com/contoso/shop" }],
    status: failed ? "failed" : r.status,
    startedMs: r.createdMs,
    completedMs: r.completedMs,
    durationMs: r.createdMs && r.completedMs ? r.completedMs - r.createdMs : null,
    totalSteps: r.totalSteps,
    completedSteps: r.completedSteps,
    cachedSteps: r.cachedSteps,
    imageResolveMode: "local",
    vcsRepository: "https://github.com/contoso/shop.git",
    vcsRevision: hex("rev:shop").slice(0, 40),
    materials: [
      { uri: `pkg:docker/node@22-alpine?platform=linux%2Famd64`, digests: [`sha256:${DIGEST_NODE}`] },
      ...(name === "worker" ? [{ uri: "pkg:docker/python@3.12-slim?platform=linux%2Famd64", digests: [`sha256:${DIGEST_PY}`] }] : []),
    ],
    attachments: failed
      ? []
      : [
          { digest: `sha256:${hex(`index:${id}`)}`, platform: null, kind: "application/vnd.oci.image.index.v1+json" },
          { digest: `sha256:${hex(`amd64:${id}`)}`, platform: "linux/amd64", kind: "application/vnd.oci.image.manifest.v1+json" },
          { digest: `sha256:${hex(`prov:${id}`)}`, platform: "linux/amd64", kind: "https://slsa.dev/provenance/v0.2" },
        ],
    error: failed
      ? {
          message: 'process "/bin/sh -c npm ci" did not complete successfully: exit code: 1',
          step: "[build 3/6] RUN npm ci",
          logs: ["npm error code EUSAGE", "npm error Missing: zod@4.1.12 from lock file"],
          source: "Dockerfile:5\n--------------------\n   3 |     COPY package.json package-lock.json ./\n   4 | >>> RUN npm ci\n   5 |     COPY src ./src\n--------------------",
        }
      : null,
  };
}

function historyFor(builder: string | null): HistoryList {
  const a = ability();
  if (!a.list || !ours) return { ability: a, records: [], more: false };
  const name = builder ?? currentBuilder;
  const b = builderNamed(name);
  if (b.status !== "running") {
    throw {
      code: "command",
      message: b.driver === "remote" ? `Nothing answered at ${b.details?.[0]?.endpoint ?? name} within 20 seconds. Check that buildkitd is running and listening there, and that no firewall blocks the port.` : `${name} isn't running. Start it from its menu to read its history.`,
      detail: null,
    } satisfies EngineErrorPayload;
  }
  const records = name === "default" ? history : name === "multiarch" ? history.filter((r) => r.name === "docs-site").map((r) => ({ ...r, reference: r.reference.replace(/^default\/default/, "multiarch/multiarch0") })) : [];
  return { ability: a, records: [...records].sort((x, y) => (y.createdMs ?? 0) - (x.createdMs ?? 0)), more: false };
}

// ───────────── Recent Bake files ─────────────

const RECENT_KEY = "quayside.bake.recent";
if (typeof localStorage !== "undefined") {
  if (is("empty")) localStorage.removeItem(RECENT_KEY);
  else if (ours && !localStorage.getItem(RECENT_KEY)) {
    localStorage.setItem(RECENT_KEY, JSON.stringify([{ folder: SHOP_DIR, files: [], targets: TARGETS.length, groups: GROUPS.length, openedMs: msAgo(HOUR) }]));
  }
}

// ───────────── Pickers ─────────────

export const dialogs: Record<string, () => unknown> = {
  "Choose a Bake file": () => `${SHOP_DIR}\\docker-bake.hcl`,
  "Choose a folder with a Bake file": () => SHOP_DIR,
  "Choose the cache folder": () => "C:\\Users\\dev\\.cache\\shop-buildkit",
  "Choose a folder for the cache": () => "C:\\Users\\dev\\.cache\\shop-buildkit",
  "Choose the CA certificate": () => "C:\\Users\\dev\\certs\\buildkit-ca.pem",
  "Choose the client certificate": () => "C:\\Users\\dev\\certs\\client.pem",
  "Choose the client key": () => "C:\\Users\\dev\\certs\\client-key.pem",
};

saveAnswers.push((options) => (options.title === "Export builds" ? "C:\\Users\\dev\\Downloads\\shop.dockerbuild" : undefined));

// ───────────── Commands ─────────────

const later = <T>(ms: number, value: () => T) => new Promise<T>((resolve, reject) => window.setTimeout(() => {
  try {
    resolve(value());
  } catch (e) {
    reject(e);
  }
}, ms));

export const handlers: Record<string, Handler> = {
  buildx_builders: (a) => (ours ? builderList : FALLBACK_BUILDERS(a.engine as EngineKind)),
  bake_files: (a): BakeFolder => {
    const path = String(a.path);
    const folder = /\.(hcl|json|ya?ml)$/i.test(path) ? path.replace(/[\\/][^\\/]*$/, "") : path;
    return { folder, files: [{ path: `${folder}\\docker-bake.hcl`, name: "docker-bake.hcl", kind: "hcl" }, { path: `${folder}\\compose.yaml`, name: "compose.yaml", kind: "compose" }] };
  },
  bake_read: (a) => {
    const source = a.source as { folder: string; files: string[] };
    return later(is("error") ? 500 : 650, () => {
      if (is("error")) throw readError(source.files);
      return definition(source.folder, source.files);
    });
  },
  bake_run: (a) => bakeRun(a.engine as EngineKind, a.request as BakeRequest, String(a.jobId), a.onProgress),
  builder_plan: (a) => plan(a.spec as NewBuilder),
  builder_create: (a) => createBuilder(a.spec as NewBuilder, String(a.jobId), a.onReport),
  builder_start: (a) => {
    const b = builderNamed(String(a.name));
    contextOwned(b, "started");
    const send = sender<string>(a.onOutput);
    const lines = ["#1 [internal] booting buildkit", `#1 starting container buildx_buildkit_${b.name}0`, "#1 starting container buildx_buildkit_" + b.name + "0 1.2s done", "#1 DONE 1.2s"];
    if (b.driver === "remote") {
      return timeline(String(a.jobId), 700, [() => send("#1 [internal] booting buildkit"), () => send("#1 ERROR: context deadline exceeded")], () => {
        throw { code: "command", message: `Nothing answered at ${b.details?.[0]?.endpoint ?? b.name} within 20 seconds. Check that buildkitd is running and listening there, as with buildkitd --addr tcp://0.0.0.0:1234, and that no firewall blocks the port.`, detail: null } satisfies EngineErrorPayload;
      });
    }
    return timeline(String(a.jobId), 450, lines.map((l) => () => send(l)), () => {
      patchBuilder(b.name, { status: "running", buildkit: "v0.35.2" });
      return null;
    });
  },
  builder_stop: (a) =>
    later(400, () => {
      const b = builderNamed(String(a.name));
      contextOwned(b, "stopped");
      patchBuilder(b.name, { status: "stopped" });
      return null;
    }),
  builder_use: (a) =>
    later(250, () => {
      currentBuilder = builderNamed(String(a.name)).name;
      markCurrent();
      return null;
    }),
  builder_remove: (a) =>
    later(500, () => {
      const b = builderNamed(String(a.name));
      contextOwned(b, "removed");
      builderList = builderList.filter((x) => x.name !== b.name);
      if (currentBuilder === b.name) currentBuilder = "default";
      markCurrent();
      return null;
    }),
  buildkit_history: (a) => later(300, () => historyFor((a.builder as string | null) ?? null)),
  buildkit_history_inspect: (a) => later(250, () => detail(String(a.id))),
  buildkit_history_export: () => later(700, () => null),
  buildkit_history_import: () => later(300, () => "docker-desktop://dashboard/build/default/default/" + recordId("imported")),
  buildkit_history_remove: (a) =>
    later(300, () => {
      history = history.filter((r) => r.id !== a.id);
      return null;
    }),
};
