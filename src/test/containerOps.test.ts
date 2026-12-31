import { describe, expect, it } from "vitest";
import { transferSummary } from "../lib/activity";
import { transferFraction } from "../lib/progress";
import type { Container, EngineInfo } from "../lib/api";
import { exportFileName, opSupport, type DuplicatePlan } from "../lib/containerOps";
import { containerOnScreen, paletteOps } from "../lib/containerPaletteOps";
import {
  containerNameProblem,
  duplicateDraft,
  duplicateProblems,
  duplicateRequest,
  keptFacts,
  offeredChanges,
  referenceTaken,
  suggestedReference,
  volumeNameProblem,
} from "../lib/containerOpsForm";
import { formatBytes } from "../lib/format";

const container = (name: string, id = `${name}-id`): Container => ({
  id,
  name,
  image: "nginx:1.29",
  command: null,
  state: "running",
  health: null,
  status: "Up 3 hours",
  createdAt: null,
  ports: [],
  composeProject: null,
  composeService: null,
  networks: [],
});

const apple: EngineInfo = {
  kind: "apple",
  displayName: "Apple Containers",
  state: { kind: "ready", version: "1.8.0" },
  executable: "/usr/local/bin/container",
  capabilities: [{ feature: "containers.rename", support: "unsupported", reason: "Apple containers use their name as their ID, so it can't change." }],
};

const plan: DuplicatePlan = {
  source: "web",
  image: "nginx:1.29",
  name: "web-copy",
  running: true,
  app: null,
  ports: [
    { containerPort: 80, protocol: "tcp", hostIp: "127.0.0.1", hostPort: 8080, suggested: 8081 },
    { containerPort: 53, protocol: "udp", hostIp: null, hostPort: null, suggested: null },
  ],
  mounts: [
    { kind: "volume", source: "web-data", target: "/data", readOnly: false, newName: "web-copy-data" },
    { kind: "volume", source: "web-cache", target: "/cache", readOnly: false, newName: "web-copy-cache" },
    { kind: "bind", source: "C:\\src\\web", target: "/src", readOnly: true, newName: null },
  ],
  networks: ["backend"],
  kept: [
    { key: "image", value: "nginx:1.29" },
    { key: "env", value: "3" },
    { key: "restart", value: "unless-stopped" },
    { key: "cpus", value: "1.5" },
    { key: "memory", value: "536870912" },
    { key: "terminal", value: "" },
    { key: "init", value: "" },
  ],
  leftOut: [],
};

describe("container names", () => {
  it("takes what every engine takes and nothing already used", () => {
    expect(containerNameProblem("web-2", ["web"])).toBeNull();
    expect(containerNameProblem("  ", [])).toBe("Enter a name.");
    expect(containerNameProblem("-web", [])).toMatch(/Start with a letter or number/);
    expect(containerNameProblem("web 2", [])).toMatch(/Start with a letter or number/);
    expect(containerNameProblem("w".repeat(129), [])).toMatch(/128 characters/);
    expect(containerNameProblem("web", ["web"], "web")).toBe("That's its name now.");
    expect(containerNameProblem("api", ["web", "api"], "web")).toBe("A container named api already exists.");
    expect(volumeNameProblem("data", ["data"])).toBe("A volume named data already exists.");
  });

  it("suggests an image name and a file name from the container's", () => {
    expect(suggestedReference(container("Shop_API.1"))).toBe("shop_api.1:snapshot");
    expect(suggestedReference(container("--"))).toBe("container:snapshot");
    expect(exportFileName(container("web"))).toBe("web.tar");
  });

  it("knows when a commit's name is taken, reading a bare name as latest", () => {
    const images = [
      { repository: "web", tag: "latest" },
      { repository: "ghcr.io/you/web", tag: "1.0" },
      { repository: null, tag: null },
    ];
    expect(referenceTaken(images, "web")).toBe(true);
    expect(referenceTaken(images, "docker.io/library/web:latest")).toBe(true);
    expect(referenceTaken(images, "ghcr.io/you/web:1.0")).toBe(true);
    expect(referenceTaken(images, "ghcr.io/you/web:2.0")).toBe(false);
    expect(referenceTaken(images, "localhost:5000/web")).toBe(false);
  });
});

describe("where the ops show", () => {
  it("disables what the engine can't do, with its reason", () => {
    expect(opSupport(apple, "rename")).toEqual({ ok: false, reason: "Apple containers use their name as their ID, so it can't change." });
    expect(opSupport(apple, "export")).toEqual({ ok: true });
  });

  it("offers the on-screen container's ops in the palette, and the rest once something is typed", () => {
    const list = [container("web"), container("api")];
    expect(containerOnScreen("/containers/web%20one")).toBe("web one");
    expect(containerOnScreen("/containers")).toBeNull();
    expect(paletteOps(list, null, false, undefined)).toEqual([]);
    expect(paletteOps(list, "api-id", false, undefined).map((o) => o.label)).toEqual(["Rename api…", "Duplicate api…", "Commit api to an Image…", "Export api's Filesystem…"]);
    expect(paletteOps(list, null, true, undefined)).toHaveLength(8);
    expect(paletteOps(list, "web", false, apple).map((o) => o.op)).toEqual(["duplicate", "commit", "export"]);
  });
});

describe("Duplicate's form", () => {
  it("lists what comes along, with limits and networks in words", () => {
    expect(keptFacts(plan)).toEqual([
      { key: "image", label: "Image", value: "nginx:1.29" },
      { key: "env", label: "Environment", value: "3 variables" },
      { key: "restart", label: "Restart policy", value: "Restart unless stopped" },
      { key: "terminal", label: "Terminal", value: "Interactive" },
      { key: "init", label: "Init process", value: "On" },
      { key: "limits", label: "Limits", value: `1.5 CPUs · ${formatBytes(536870912)}` },
      { key: "networks", label: "Networks", value: "backend" },
    ]);
    const gpus = (value: string) => keptFacts({ kept: [{ key: "gpus", value }], networks: [] })[0];
    expect([gpus("all"), gpus("2"), gpus("0,nvidia.com/gpu=1")].map((f) => f.value)).toEqual(["Every GPU", "2 GPUs", "GPUs 0 and 1"]);
    expect(gpus("all").label).toBe("GPUs");
  });

  it("starts from the plan: its name and free ports, every volume shared", () => {
    expect(duplicateDraft(plan)).toEqual({
      name: "web-copy",
      ports: { "80/tcp": "8081", "53/udp": "" },
      volumes: { "/data": { mode: "share", name: "web-copy-data" }, "/cache": { mode: "share", name: "web-copy-cache" } },
      start: true,
      changes: [],
    });
  });

  it("sends the changes Duplicate with This Changed asks for, and only those Duplicate can make", () => {
    const ids = offeredChanges(["drop:init", "restart:always", "drop:bogus", "loopback", "drop:init", "restart:sometimes"]);
    expect(ids).toEqual(["loopback", "drop:init", "restart:always"]);
    expect(duplicateRequest(plan, duplicateDraft(plan, ids)).changes).toEqual({ loopback: true, drop: ["init"], restart: "always" });
    // Clearing every change sends the copy as it was.
    expect(duplicateRequest(plan, { ...duplicateDraft(plan, ids), changes: [] })).not.toHaveProperty("changes");
  });

  it("finds a bad port, one the original uses, one used twice, and volume names that clash", () => {
    const draft = duplicateDraft(plan);
    expect(duplicateProblems(plan, draft, ["web"], ["web-data"])).toEqual({});
    expect(duplicateProblems(plan, { ...draft, ports: { "80/tcp": "70000", "53/udp": "" } }, [], [])["80/tcp"]).toMatch(/1 to 65535/);
    expect(duplicateProblems(plan, { ...draft, ports: { "80/tcp": "8080", "53/udp": "" } }, [], [])["80/tcp"]).toBe("web uses 8080. Choose another.");
    // A different address, or another protocol, is a different port.
    expect(duplicateProblems(plan, { ...draft, ports: { "80/tcp": "9000", "53/udp": "9000" } }, [], [])).toEqual({});
    expect(duplicateProblems(plan, { ...draft, name: "web" }, ["web"], []).name).toBe("A container named web already exists.");
    const clash = { ...draft, volumes: { "/data": { mode: "copy" as const, name: "same" }, "/cache": { mode: "empty" as const, name: "same" } } };
    expect(duplicateProblems(plan, clash, [], [])).toEqual({ "volume:/cache": "Another volume here has this name. Give each its own." });
    expect(duplicateProblems(plan, { ...draft, volumes: { ...draft.volumes, "/data": { mode: "copy", name: "web-data" } } }, [], ["web-data"])).toEqual({
      "volume:/data": "A volume named web-data already exists.",
    });
  });

  it("sends empty ports for the engine to pick and names only the volumes the copy gets", () => {
    const draft = { ...duplicateDraft(plan), ports: { "80/tcp": " 8090 ", "53/udp": "" }, start: false };
    draft.volumes["/data"] = { mode: "copy", name: " web-copy-data " };
    expect(duplicateRequest(plan, draft)).toEqual({
      name: "web-copy",
      ports: [
        { containerPort: 80, protocol: "tcp", hostPort: 8090 },
        { containerPort: 53, protocol: "udp", hostPort: null },
      ],
      volumes: [
        { target: "/data", mode: "copy", name: "web-copy-data" },
        { target: "/cache", mode: "share", name: null },
      ],
      start: false,
    });
  });
});

describe("export progress", () => {
  it("fills by bytes against an estimate it never claims to have reached", () => {
    expect(transferFraction(undefined)).toBeNull();
    expect(transferFraction({ bytes: 10, total: null })).toBeNull();
    expect(transferFraction({ bytes: 50, total: 200 })).toBe(0.25);
    expect(transferFraction({ bytes: 210, total: 200 })).toBe(0.99);
    expect(transferSummary({ bytes: 0, total: null }, formatBytes)).toBe("Starting…");
    expect(transferSummary({ bytes: 45_000_000, total: null }, formatBytes)).toBe(`${formatBytes(45_000_000)} written`);
    expect(transferSummary({ bytes: 45_000_000, total: 168_000_000 }, formatBytes)).toBe(`${formatBytes(45_000_000)} of about ${formatBytes(168_000_000)}`);
  });
});
