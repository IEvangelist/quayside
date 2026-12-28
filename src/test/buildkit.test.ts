import { beforeEach, describe, expect, it, vi } from "vitest";
import { advancedProblems, advancedSpec, advancedSummary, emptyAdvanced, type Advanced } from "../components/BuildAdvanced";
import { builderFormProblems, builderSpec, emptyBuilderForm } from "../components/BuilderCreateDialog";
import { dockerfileWords } from "../components/BakeGraph";
import { targetLamp, trackWords } from "../components/BakeParts";
import { attachmentWords } from "../components/BuildkitHistory";
import type { BuildStep, EngineInfo, EngineKind } from "../lib/api";
import {
  bakeHref,
  builderNameProblem,
  cacheProblem,
  endpointProblem,
  forgetBake,
  isBakeFile,
  layoutBake,
  NODE_W,
  recentBakes,
  rememberBake,
  runLine,
  runTargets,
  type BakeDefinition,
  type BakeTarget,
  type RunReport,
} from "../lib/buildkit";
import { askedFor } from "../pages/Bake";
import recent from "./fixtures/v0.12.0/bake-recent.json";

const store = new Map<string, string>();
vi.stubGlobal("localStorage", { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v), removeItem: (k: string) => void store.delete(k) });
beforeEach(() => store.clear());

const target = (name: string, dependsOn: string[] = [], patch: Partial<BakeTarget> = {}): BakeTarget => ({
  name,
  description: null,
  context: name,
  contextPath: `C:\\src\\shop\\${name}`,
  dockerfile: "Dockerfile",
  dockerfilePath: `C:\\src\\shop\\${name}\\Dockerfile`,
  dockerfileInline: null,
  tags: [`${name}:dev`],
  args: [],
  stage: null,
  platforms: [],
  contexts: dependsOn.map((d) => ({ name: d, source: `target:${d}`, target: d })),
  dependsOn,
  cacheFrom: [],
  cacheTo: [],
  outputs: [],
  secrets: [],
  network: null,
  noCache: false,
  pull: false,
  groups: [],
  ...patch,
});

/** The shop's definition: node-base feeds api, web and api-test; worker stands alone. */
const shop: BakeDefinition = {
  folder: "C:\\src\\shop",
  files: ["C:\\src\\shop\\docker-bake.hcl"],
  targets: [target("node-base"), target("api", ["node-base"]), target("worker"), target("web", ["node-base"]), target("api-test", ["node-base"])],
  groups: [
    { name: "default", description: null, members: ["api", "worker", "web"], targets: ["api", "worker", "web"] },
    { name: "ci", description: null, members: ["release", "api-test"], targets: ["api", "worker", "web", "api-test"] },
  ],
  variables: [],
  defaultTargets: ["api", "worker", "web"],
  notes: [],
  tookMs: 800,
};

function engine(kind: EngineKind, unsupported: Record<string, string> = {}): EngineInfo {
  const features = ["builds.builders", "builds.cache.local", "builds.cache.registry", "builds.cache.inline"];
  return {
    kind,
    displayName: kind,
    state: { kind: "ready", version: "1" },
    executable: null,
    capabilities: features.map((feature) => (unsupported[feature] ? { feature, support: "unsupported" as const, reason: unsupported[feature] } : { feature, support: "available" as const })),
  };
}

describe("what a Bake run builds", () => {
  it("builds the default group, with what its targets build on first", () => {
    expect(runTargets(shop, [])).toEqual(["node-base", "api", "worker", "web"]);
  });

  it("expands groups and keeps each target once, in Bake's order", () => {
    expect(runTargets(shop, ["ci", "web"])).toEqual(["node-base", "api", "worker", "web", "api-test"]);
    expect(runTargets(shop, ["api-test"])).toEqual(["node-base", "api-test"]);
  });

  it("asks for a group by name when the choice is exactly that group, and for nothing when it's the default", () => {
    expect(askedFor(shop, null)).toEqual([]);
    expect(askedFor(shop, ["web", "worker", "api"])).toEqual([]);
    expect(askedFor(shop, ["api-test", "web", "worker", "api"])).toEqual(["ci"]);
    expect(askedFor(shop, ["web", "api"])).toEqual(["api", "web"]);
  });
});

describe("the Bake graph's layout", () => {
  it("puts each target one column right of what it builds on, rows ordered by what feeds them", () => {
    const { nodes, edges, width } = layoutBake(shop);
    const at = (name: string) => nodes.find((n) => n.name === name)!;
    expect(at("node-base").x).toBe(at("worker").x);
    expect(new Set(["api", "web", "api-test"].map((n) => at(n).x))).toEqual(new Set([at("node-base").x + NODE_W + 96]));
    expect(edges).toEqual([
      { from: "node-base", to: "api" },
      { from: "node-base", to: "web" },
      { from: "node-base", to: "api-test" },
    ]);
    expect(width).toBe(24 * 2 + 2 * NODE_W + 96);
  });

  it("centres a short column against the tallest", () => {
    const { nodes } = layoutBake(shop);
    const column = (x: number) => nodes.filter((n) => n.x === x).map((n) => n.y + n.h / 2);
    const middle = (ys: number[]) => (Math.min(...ys) + Math.max(...ys)) / 2;
    expect(middle(column(24))).toBeCloseTo(middle(column(24 + NODE_W + 96)));
  });
});

describe("checking a new builder", () => {
  it("names builders as Buildx allows", () => {
    expect(builderNameProblem("", [])).toBe("Name the builder.");
    expect(builderNameProblem("-x", [])).toMatch(/isn't a builder name/);
    expect(builderNameProblem("multiarch", ["multiarch"])).toBe("There's already a builder called multiarch. Choose another name.");
    expect(builderNameProblem("arm.pi_2", ["multiarch"])).toBeNull();
  });

  it("reads TCP and SSH endpoints as the backend does", () => {
    expect(endpointProblem("tcp://buildkit.example.com:1234")).toBeNull();
    expect(endpointProblem("tcp://[fd00::5]:1234")).toBeNull();
    expect(endpointProblem("ssh://me@pi:2222")).toBeNull();
    expect(endpointProblem("ssh://pi")).toBeNull();
    expect(endpointProblem("tcp://buildkit.example.com")).toMatch(/Add the port/);
    expect(endpointProblem("tcp://host:70000")).toMatch(/isn't a port/);
    expect(endpointProblem("ssh://bad user@pi")).toMatch(/isn't a user name/);
    expect(endpointProblem("https://buildkit.example.com")).toMatch(/^Use tcp:\/\//);
  });

  it("asks for TLS files over TCP only, and for a key with its certificate", () => {
    const remote = { ...emptyBuilderForm(), name: "far", driver: "remote" as const, endpoint: "tcp://10.0.0.5:1234", tls: true };
    expect(builderFormProblems(remote, [])).toEqual({ caCert: "Choose the CA certificate that signed BuildKit's certificate." });
    expect(builderFormProblems({ ...remote, caCert: "C:\\ca.pem", cert: "C:\\c.pem" }, [])).toEqual({ pair: "A client certificate needs its key, and a key needs its certificate." });
    const ssh = { ...remote, endpoint: "ssh://me@pi" };
    expect(builderFormProblems(ssh, [])).toEqual({});
    expect(builderSpec(ssh).driver).toEqual({ kind: "remote", endpoint: "ssh://me@pi", tls: null });
  });

  it("holds Kubernetes replicas to 1 to 20 and sends what the form says", () => {
    const k8s = { ...emptyBuilderForm(), name: "cluster", driver: "kubernetes" as const, namespace: " builds ", replicas: "21" };
    expect(builderFormProblems(k8s, [])).toEqual({ replicas: "Choose from 1 to 20 replicas." });
    expect(builderSpec({ ...k8s, replicas: "2", platforms: ["linux/arm64"], makeDefault: true })).toEqual({
      name: "cluster",
      driver: { kind: "kubernetes", namespace: "builds", replicas: 2 },
      platforms: ["linux/arm64"],
      load: true,
      makeDefault: true,
    });
  });
});

describe("build cache options", () => {
  it("checks a cache's location", () => {
    expect(cacheProblem({ kind: "inline", location: "" })).toBeNull();
    expect(cacheProblem({ kind: "local", location: "C:\\cache\\app" })).toBeNull();
    expect(cacheProblem({ kind: "local", location: "cache" })).toMatch(/full path/);
    expect(cacheProblem({ kind: "local", location: "C:\\a,b" })).toMatch(/without commas/);
    expect(cacheProblem({ kind: "registry", location: "ghcr.io/me/app-cache:latest" })).toBeNull();
    expect(cacheProblem({ kind: "registry", location: "ghcr.io/me/app cache" })).toMatch(/isn't an image reference/);
    expect(cacheProblem({ kind: "registry", location: "" })).toBe("Enter the image reference the cache lives at.");
  });

  const advanced = (patch: Partial<Advanced>): Advanced => ({ ...emptyAdvanced(), ...patch });

  it("blocks a build on a cache the engine can't use, saying why", () => {
    const wslc = engine("wslc", { "builds.cache.local": "WSL Containers' build has no cache options.", "builds.cache.registry": "WSL Containers' build has no cache options." });
    const problems = advancedProblems(advanced({ from: [{ id: 1, kind: "registry", location: "ghcr.io/me/cache" }] }), wslc);
    expect(problems).toEqual({ from: { 1: "WSL Containers' build has no cache options." }, to: null, any: true });
  });

  it("gives Podman a repository without a tag", () => {
    const podman = engine("podman", { "builds.cache.local": "Podman keeps a build cache in a registry repository." });
    const tagged = advanced({ to: { kind: "registry", location: "quay.io/me/app-cache:latest", allStages: true } });
    expect(advancedProblems(tagged, podman).to).toBe("Podman takes a repository without a tag, such as quay.io/you/app-cache.");
    const repository = advanced({ to: { kind: "registry", location: "quay.io/me/app-cache", allStages: true } });
    expect(advancedProblems(repository, podman).any).toBe(false);
    expect(advancedSpec(repository, podman).cacheTo).toEqual({ kind: "registry", location: "quay.io/me/app-cache", allStages: false });
  });

  it("sends the builder only where builders can be chosen", () => {
    const choice = advanced({ builder: "multiarch", to: { kind: "inline", location: "ignored", allStages: true } });
    expect(advancedSpec(choice, engine("docker"))).toEqual({ builder: "multiarch", cacheFrom: undefined, cacheTo: { kind: "inline", location: "", allStages: false } });
    expect(advancedSpec(choice, engine("wslc", { "builds.builders": "No builders here." })).builder).toBeUndefined();
  });

  it("sums Advanced up while it's folded", () => {
    expect(advancedSummary(emptyAdvanced())).toBe("Builder and build cache");
    expect(advancedSummary(advanced({ builder: "multiarch", from: [{ id: 1, kind: "local", location: "C:\\c" }], to: { kind: "inline", location: "", allStages: false } }))).toBe(
      "Builder multiarch, reads a cache from 1 place and saves its cache inside the image",
    );
  });
});

describe("Bake files opened before", () => {
  it("reads what 0.12.0 saved", () => {
    store.set("quayside.bake.recent", JSON.stringify(recent));
    expect(recentBakes()).toEqual(recent);
  });

  it("skips entries it can't read, and garbage", () => {
    store.set("quayside.bake.recent", JSON.stringify([{ folder: 3 }, recent[0], { folder: "C:\\x", files: [4] }]));
    expect(recentBakes()).toEqual([recent[0]]);
    store.set("quayside.bake.recent", "{not json");
    expect(recentBakes()).toEqual([]);
  });

  it("keeps the newest six, each definition once", () => {
    for (let i = 0; i < 8; i++) rememberBake({ ...shop, folder: `C:\\src\\app${i}` }, []);
    rememberBake({ ...shop, folder: "C:\\src\\app3" }, []);
    const list = recentBakes();
    expect(list.map((r) => r.folder)).toEqual(["C:\\src\\app3", "C:\\src\\app7", "C:\\src\\app6", "C:\\src\\app5", "C:\\src\\app4", "C:\\src\\app2"]);
    forgetBake({ folder: "C:\\SRC\\APP3", files: [] });
    expect(recentBakes().map((r) => r.folder)).not.toContain("C:\\src\\app3");
  });

  it("knows Bake's files by name and links to them", () => {
    expect(["docker-bake.hcl", "docker-bake.override.json", "compose.yaml", "docker-compose.yml"].every((f) => isBakeFile(`C:\\src\\${f}`))).toBe(true);
    expect(isBakeFile("C:\\src\\Dockerfile")).toBe(false);
    expect(bakeHref({ folder: "C:\\src\\shop", files: ["C:\\src\\shop\\docker-bake.hcl"] }, ["api", "web"])).toBe(
      "/builds/bake?folder=C%3A%5Csrc%5Cshop&file=C%3A%5Csrc%5Cshop%5Cdocker-bake.hcl&targets=api%2Cweb",
    );
  });
});

describe("a target's progress", () => {
  const step = (index: number, status: BuildStep["status"], total = 3): BuildStep => ({ index, total, instruction: `RUN step ${index}`, status, output: [] });
  const run = (status: "running" | "succeeded" | "failed", steps: BuildStep[], exporting = false) => ({ name: "api", build: "b1", status, progress: { steps, exporting, error: null } });

  it("says where a target is, and that a fully cached one came from the cache", () => {
    expect(targetLamp(undefined)).toBeNull();
    expect(targetLamp(run("running", []))?.label).toBe("Waiting");
    expect(targetLamp(run("running", [step(1, "done"), step(2, "running")]))?.label).toBe("Step 2 of 3");
    expect(targetLamp(run("running", [step(1, "done")], true))?.label).toBe("Saving the image");
    expect(targetLamp(run("succeeded", [step(1, "cached"), step(2, "cached")]))?.label).toBe("Cached");
    expect(targetLamp(run("succeeded", [step(1, "cached"), step(2, "done")]))?.label).toBe("Built");
  });

  it("counts steps the engine hasn't reached from its totals", () => {
    expect(trackWords({ steps: [step(1, "cached", 5), step(2, "running", 5)], exporting: false, error: null }).text).toBe("1 of 5 steps, 1 cached");
  });

  it("writes Activity a line when a target moves on or ends", () => {
    const report = (targets: ReturnType<typeof run>[]): RunReport => ({ run: "r", targets, error: null, finished: false });
    const first = report([run("running", [step(1, "running")])]);
    expect(runLine(null, first)).toEqual(["api: step 1 of 3, RUN step 1"]);
    expect(runLine(first, first)).toEqual([]);
    expect(runLine(first, report([run("succeeded", [step(1, "done")])]))).toEqual(["api: built"]);
  });
});

describe("words for Bake and BuildKit", () => {
  it("says where a target's Dockerfile is, relative to the definition", () => {
    expect(dockerfileWords(target("api"), "C:\\src\\shop")).toBe("api/Dockerfile");
    expect(dockerfileWords(target("api", [], { dockerfilePath: "D:\\elsewhere\\api.Dockerfile" }), "C:\\src\\shop")).toBe("api.Dockerfile");
    expect(dockerfileWords(target("api", [], { dockerfileInline: "FROM alpine" }), "C:\\src\\shop")).toBe("Inline Dockerfile");
  });

  it("names what a build made", () => {
    expect(attachmentWords("application/vnd.oci.image.index.v1+json")).toBe("Image index");
    expect(attachmentWords("https://slsa.dev/provenance/v0.2")).toBe("Provenance");
    expect(attachmentWords("https://spdx.dev/Document")).toBe("SBOM");
  });
});
