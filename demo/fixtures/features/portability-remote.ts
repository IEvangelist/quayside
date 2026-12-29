/**
 * Portability for remote engines and single containers (docs/specs/portability-remote.md): the
 * remote engines' columns in each report, a container's Portability tab, Check Images, and the
 * volume sizes a move over SSH shows first. `portability-remote.json` is written by the Rust test
 * `portability::tests::the_demo_shows_what_the_check_finds` from the demo's compose files and
 * containers, so the demo shows the check's real verdicts: build-box runs Docker Engine on an
 * arm64 host, and gpu-lab rootless Podman on an x64 one.
 *
 * The remote engines' columns show in this file's scenarios only, which add w2-remote-engines'
 * two engines: other flows switch to them without the question this asks first.
 */
import type { MovePlan } from "../../../src/lib/api";
import type { EnginePortability, PortabilityReport, PortabilityRow, Verdict } from "../../../src/lib/portability";
import type { ImagePlatforms, VolumeSize } from "../../../src/lib/portabilityRemote";
import type { Draft, HostFacts, RemoteOverview, RemoteReport } from "../../../src/lib/remoteEngines";
import { internals, type Args, type Handler } from "../plumbing";
import { BLOG_FILE, defOf, nameOf, scenario, SHOP_FILE, volumes } from "../world";
import raw from "./portability-remote.json";
import { STOREFRONT_FILE } from "./w2-portability";

const id = "portability-remote";
export const scenarios = {
  [`${id}-switch`]: "build-box and gpu-lab are added and tested. The shop mounts folders from this computer, so switching to either asks first and names them.",
  [`${id}-untested`]: "gpu-lab was added but never tested, so its column says Not checked until Test Connection reads its host.",
  [`${id}-clean`]: "The shop keeps its web content in a named volume, so nothing stops it on build-box and switching there asks nothing.",
};
const is = (name: string) => scenario === `${id}-${name}`;
/** Whether one of this file's scenarios is on: the remote columns and what tests read are theirs. */
export const on = scenario.startsWith(`${id}-`);

/** A report's remote engines' columns: each one's findings, its verdict on each row the report has without them, and the rows only they bring. */
interface Parts {
  columns: string[];
  engines: EnginePortability[];
  rows: Record<string, Verdict[]>;
  extra: PortabilityRow[];
  checked: number;
}

interface Data {
  /** By what's been read (gpu-lab's host, the images' platforms), then subject: `shop`, `shopClean`, `blog`, `container:<name>`, `moving:<name>`. */
  read: Record<string, Parts>;
  readLooked: Record<string, Parts>;
  unread: Record<string, Parts>;
  unreadLooked: Record<string, Parts>;
  /** Each container's report against this computer's engines, by the name it was defined with. */
  local: Record<string, PortabilityReport>;
}
const data = raw as unknown as Data;

const BUILD_BOX = "3f9a0c1e";
const GPU_LAB = "b71d24a0";
const LOCAL_COLUMNS = ["wslc", "docker", "podman", "apple"];

const hostFacts = (arch: string, rootless: boolean, system: string, runtimes: string[], listsGpus: boolean): HostFacts => ({
  os: "linux",
  arch,
  rootless,
  cgroup: 2,
  limits: true,
  runtimes,
  cdiDevices: [],
  listsGpus,
  system,
  readMs: Date.now() - 3_600_000,
});
/** What a test reads of each host, as the Rust test that wrote the data has them. */
const BUILD_BOX_FACTS = hostFacts("arm64", false, "Ubuntu 24.04.1 LTS", ["io.containerd.runc.v2", "runc"], true);
const GPU_LAB_FACTS = hostFacts("amd64", true, "Fedora Linux 41 (Server Edition)", ["crun", "runc"], false);

/** What connection tests read, kept with each engine as `remote-engines.json` keeps it. */
const facts = new Map<string, HostFacts>();
if (on) {
  facts.set(BUILD_BOX, BUILD_BOX_FACTS);
  if (!is("untested")) facts.set(GPU_LAB, GPU_LAB_FACTS);
}
/** Whether Check Images has asked the registries yet. */
let looked = false;

const clone = <T>(value: T): T => structuredClone(value);

function variant(): Record<string, Parts> {
  if (facts.has(GPU_LAB)) return looked ? data.readLooked : data.read;
  return looked ? data.unreadLooked : data.unread;
}

/** The remote engines the demo has now, by id: one removed in the demo loses its column. */
async function remotesNow(): Promise<Set<string>> {
  const overview = (await internals().invoke("remote_engines")) as RemoteOverview;
  return new Set(overview.engines.map((e) => e.id));
}

/** A report with the remote engines' columns after this computer's, for those the demo still has. */
function withRemotes(report: PortabilityReport, parts: Parts | undefined, present: Set<string>): PortabilityReport {
  if (!parts) return report;
  const keep = parts.columns.map((c) => present.has(c.slice("remote:".length)));
  const pick = <T>(list: T[]) => list.filter((_, i) => keep[i]);
  const local = report.columns ?? LOCAL_COLUMNS;
  const known = new Set(report.rows.map((r) => r.key));
  const rows: PortabilityRow[] = report.rows.map((r) => ({ ...r, verdicts: [...r.verdicts, ...pick(parts.rows[r.key] ?? parts.columns.map((): Verdict => "works"))] }));
  for (const row of parts.extra.filter((r) => !known.has(r.key))) {
    const verdicts = [...row.verdicts.slice(0, local.length), ...pick(row.verdicts.slice(local.length))];
    if (verdicts.some((v) => v !== "works")) rows.push({ ...row, verdicts });
  }
  return {
    ...report,
    engines: [...report.engines.map((e) => ({ ...e, id: e.id ?? e.engine })), ...pick(parts.engines)],
    columns: [...local, ...pick(parts.columns)],
    rows,
    checked: parts.checked,
  };
}

/** The data's subject for a compose file. */
function subjectOf(file: string): string | null {
  if (file === SHOP_FILE || file === STOREFRONT_FILE) return is("clean") ? "shopClean" : "shop";
  if (file === BLOG_FILE) return "blog";
  return null;
}

/** A report for a container the data doesn't have: nothing in it that engines treat differently. */
function plain(name: string): PortabilityReport {
  const template = Object.values(data.local)[0];
  return {
    ...clone(template),
    name,
    engines: template.engines.map((e) => ({ ...clone(e), status: "ready" as const, counts: { blockers: 0, issues: 0, unchecked: 0, notes: 0 }, findings: [] })),
    rows: [],
  };
}

const withFacts: (base: Handler) => Handler = (base) => async (args) => {
  const overview = (await base(args)) as RemoteOverview;
  return { ...overview, engines: overview.engines.map((e) => ({ ...e, facts: facts.get(e.id) ?? null })) };
};

/** The saved engines a test of `draft` reaches: the same kind, host, user and port, as `same_connection` has it. */
async function testedBy(draft: Draft): Promise<string[]> {
  const overview = (await internals().invoke("remote_engines")) as RemoteOverview;
  return overview.engines.filter((e) => e.kind === draft.kind && e.host === draft.host && e.user === draft.user && e.port === draft.port).map((e) => e.id);
}

/** The platforms each demo image comes for, as its registry lists them. */
const ALPINE_PLATFORMS = ["linux/386", "linux/amd64", "linux/arm/v6", "linux/arm/v7", "linux/arm64/v8", "linux/ppc64le", "linux/riscv64", "linux/s390x"];
const PLATFORMS: Record<string, string[]> = {
  "nginx:1.29-alpine": ALPINE_PLATFORMS,
  "postgres:17-alpine": ALPINE_PLATFORMS,
  "redis:8-alpine": ALPINE_PLATFORMS,
  "ghost:6-alpine": ["linux/amd64", "linux/arm64/v8"],
  "mysql:8.4": ["linux/amd64", "linux/arm64/v8"],
  "mcr.microsoft.com/aspire/nightly/dashboard:latest": ["linux/amd64", "linux/arm64"],
  "ubuntu:24.04": ["linux/amd64", "linux/arm/v7", "linux/arm64/v8", "linux/ppc64le", "linux/riscv64", "linux/s390x"],
};

/** What each of Move's demo volumes holds. */
const VOLUME_BYTES: Record<string, number> = {
  "storefront_db-data": 1_340_000_000,
  scratch: 18_400_000,
  ci_pgdata: 842_000_000,
  "registry-data": 3_210_000_000,
  "jupyter-work": 2_400_000_000,
  "ollama-models": 18_600_000_000,
};

/** The compose file build-box's CI app was started from, on build-box. */
const CI_FILE = "/srv/ci/compose.yaml";

/**
 * What Move finds on each remote engine, as the Engines page's tiles show them
 * (`./w3-engine-overview.ts`): build-box's CI app, started from a folder on build-box, and two
 * containers outside apps; gpu-lab's two containers.
 */
const REMOTE_PLANS: Record<string, MovePlan> = {
  [BUILD_BOX]: {
    source: "docker",
    apps: [
      {
        name: "ci",
        file: CI_FILE,
        services: ["db", "runner"],
        running: true,
        volumes: ["ci_pgdata"],
        images: ["ghcr.io/actions/actions-runner:2.330.0", "postgres:17-alpine"],
        skip: `Its compose file, ${CI_FILE}, isn't on this computer, so Quayside can't start it on another engine.`,
      },
    ],
    containers: [
      { name: "nightly-build", image: "storefront-api:dev", running: false, volumes: [], skip: null },
      { name: "registry", image: "registry:2", running: true, volumes: ["registry-data"], skip: null },
    ],
    volumes: [
      { name: "ci_pgdata", usedBy: ["ci-db-1"] },
      { name: "registry-data", usedBy: ["registry"] },
    ],
    images: [
      { reference: "ghcr.io/actions/actions-runner:2.330.0", sizeBytes: 1_480_000_000, usedBy: ["ci-runner-1", "ci-runner-2"] },
      { reference: "postgres:17-alpine", sizeBytes: 278_000_000, usedBy: ["ci-db-1"] },
      { reference: "registry:2", sizeBytes: 25_400_000, usedBy: ["registry"] },
      { reference: "storefront-api:dev", sizeBytes: 412_000_000, usedBy: ["nightly-build"] },
    ],
  },
  [GPU_LAB]: {
    source: "podman",
    apps: [],
    containers: [
      { name: "jupyter", image: "quay.io/jupyter/pytorch-notebook:cuda12-latest", running: true, volumes: ["jupyter-work"], skip: null },
      { name: "ollama", image: "docker.io/ollama/ollama:0.13.1", running: true, volumes: ["ollama-models"], skip: null },
    ],
    volumes: [
      { name: "jupyter-work", usedBy: ["jupyter"] },
      { name: "ollama-models", usedBy: ["ollama"] },
    ],
    images: [
      { reference: "docker.io/ollama/ollama:0.13.1", sizeBytes: 3_900_000_000, usedBy: ["ollama"] },
      { reference: "quay.io/jupyter/pytorch-notebook:cuda12-latest", sizeBytes: 9_800_000_000, usedBy: ["jupyter"] },
    ],
  },
};

export const handlers: Record<string, Handler> = {
  container_portability: async (a: Args) => {
    const def = defOf(String(a.id));
    if (!def) return Promise.reject({ code: "notFound", message: "No such container.", detail: null });
    const local = data.local[def.name];
    const report = local ? { ...clone(local), name: nameOf(def) } : plain(nameOf(def));
    if (!on) return report;
    return withRemotes(report, clone(variant()[`container:${def.name}`]), await remotesNow());
  },
  portability_image_platforms: (a: Args) => {
    const images = (a.images as string[]) ?? [];
    if (images.length > 64) return Promise.reject({ code: "invalidInput", message: "Quayside checks at most 64 images at once.", detail: null });
    return new Promise<ImagePlatforms[]>((resolve) =>
      window.setTimeout(() => {
        looked = true;
        resolve(images.map((image) => (PLATFORMS[image] ? { image, platforms: PLATFORMS[image] } : { image, platforms: [], error: `${image} isn't in a registry Quayside can reach.` })));
      }, 600),
    );
  },
  move_volume_sizes: (a: Args) =>
    new Promise<VolumeSize[]>((resolve) =>
      window.setTimeout(() => resolve(((a.volumes as string[]) ?? []).map((name) => ({ name, sizeBytes: VOLUME_BYTES[name] ?? (volumes.some((v) => v.name === name) ? 24_800_000 : null) }))), 900),
    ),
};

/**
 * Outside this file's scenarios nothing is wrapped, so every other page, flow and test gets the
 * answers it had before, at the same pace: an async wrapper alone moves when a reply lands.
 */
export const wraps: Record<string, (base: Handler) => Handler> = on
  ? {
      app_portability: (base) => async (args) => {
        const report = (await base(args)) as PortabilityReport;
        const subject = subjectOf(String(args.file));
        return withRemotes(report, subject ? clone(variant()[subject]) : undefined, await remotesNow());
      },
      move_plan: (base) => async (args) => {
        // A remote engine's own plan, each container checked as it is.
        const far = typeof args.remote === "string" ? REMOTE_PLANS[args.remote] : undefined;
        if (far) return { ...clone(far), containers: far.containers.map((c) => ({ ...clone(c), portability: plain(c.name) })) };
        const plan = (await base(args)) as MovePlan;
        const present = await remotesNow();
        return { ...plan, containers: plan.containers.map((c) => (c.portability ? { ...c, portability: withRemotes(c.portability, clone(variant()[`moving:${c.name}`]), present) } : c)) };
      },
      remote_engines: withFacts,
      remote_engines_check: withFacts,
      remote_engine_add: withFacts,
      remote_engine_remove: withFacts,
      remote_engine_test: (base) => async (args) => {
        const report = (await base(args)) as RemoteReport;
        if (report.verdict?.status !== "pass" && report.verdict?.status !== "warn") return report;
        const draft = args.draft as Draft;
        const read = { ...(draft.kind === "docker" ? BUILD_BOX_FACTS : GPU_LAB_FACTS), readMs: Date.now() };
        for (const engine of await testedBy(draft)) facts.set(engine, read);
        return { ...report, facts: read };
      },
    }
  : {};
