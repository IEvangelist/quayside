// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { BuildRecord, EngineInfo, ScanReport } from "../lib/api";
import type { DockerfileCheck, DockerfileFinding } from "../lib/craft";
import { defaultPreferences } from "../lib/preferences";

type Args = Record<string, unknown>;
const ipc = vi.hoisted(() => ({ handlers: {} as Record<string, (args: Args) => unknown>, log: [] as { cmd: string; args: Args }[] }));
vi.mock("../lib/api", async (original) => {
  const real = await original<typeof import("../lib/api")>();
  const call = (cmd: string, args: Args = {}) => {
    ipc.log.push({ cmd, args });
    const handler = ipc.handlers[cmd];
    return handler ? Promise.resolve().then(() => handler(args)) : Promise.reject({ code: "io", message: `Nothing answers ${cmd}.`, detail: null });
  };
  return {
    ...real,
    call,
    api: {
      ...real.api,
      securityReport: (engine: string, image: string) => call("security_report", { engine, image }),
      securityScanners: () => call("security_scanners"),
      registryTagDetails: (reference: string) => call("registry_tag_details", { reference }),
      images: (engine: string) => call("images_list", { engine }),
    },
  };
});
const engineState = vi.hoisted(() => ({ current: { activeInfo: undefined as EngineInfo | undefined, engines: [] as EngineInfo[] } }));
vi.mock("../lib/engine", () => ({ useEngine: () => engineState.current, useActiveKind: () => "docker", useActiveKindOrNull: () => "docker" }));
const activity = vi.hoisted(() => ({
  transferTask: vi.fn(async (_engine: string, _title: string, start: (jobId: string) => Promise<unknown>) => {
    try {
      return await start("job-1");
    } catch {
      return null;
    }
  }),
  cancel: vi.fn(),
  pull: vi.fn(async () => true),
  runTask: vi.fn(),
  notify: vi.fn(),
}));
vi.mock("../lib/activity", async (original) => ({ ...(await original<typeof import("../lib/activity")>()), useActivity: () => activity, useJobs: <T,>(select: (jobs: never[]) => T) => select([]) }));
vi.mock("../lib/ui", () => ({ useUi: () => ({ confirm: vi.fn(async () => true) }) }));
vi.mock("../lib/preferences", async (original) => ({ ...(await original<typeof import("../lib/preferences")>()), usePreferences: () => ({ preferences: defaultPreferences, update: vi.fn(), managed: { locked: {}, sources: {} } }) }));
vi.mock("../components/DetailLayout", () => ({ CopyButton: () => null }));

const { OptimizePanel, SecurityPanel, ValidatePanel, insightCounts, insightFixes } = await import("../components/DockerfileInsights");

afterEach(cleanup);
beforeEach(() => {
  ipc.handlers = {};
  ipc.log = [];
  vi.clearAllMocks();
  engineState.current = { activeInfo: docker, engines: [docker] };
});

const docker: EngineInfo = {
  kind: "docker",
  displayName: "Docker Engine",
  state: { kind: "ready", version: "29.1" },
  executable: "docker",
  capabilities: [{ feature: "builds.check", support: "available" }],
};
const podman: EngineInfo = {
  ...docker,
  kind: "podman",
  displayName: "Podman",
  capabilities: [{ feature: "builds.check", support: "unsupported", reason: "Podman builds with Buildah, which has no BuildKit checks." }],
};

const finding = (rule: string, category: DockerfileFinding["category"], severity: DockerfileFinding["severity"], line: number, title: string, more: Partial<DockerfileFinding> = {}): DockerfileFinding => ({
  id: `${rule}:${line}`,
  rule,
  category,
  severity,
  line,
  endLine: line,
  title,
  detail: `${title}, because.`,
  fix: "Do this.",
  snippet: null,
  dockerCheck: null,
  fixable: false,
  ...more,
});

const TEXT = "FROM node:16-bullseye AS build\nRUN npm ci\nFROM node:16-bullseye-slim\nWORKDIR app\nRUN apt-get install -y curl\nCOPY .npmrc ./\nCMD npm start\n";
function check(path: string, findings: DockerfileFinding[]): DockerfileCheck {
  return {
    path,
    context: "C:\\src\\legacy\\api",
    text: TEXT,
    fingerprint: "f",
    ignoreFile: "C:\\src\\legacy\\api\\.dockerignore",
    ignoreExists: true,
    findings,
    instructions: [],
    stages: [
      { index: 0, name: "build", base: "node:16-bullseye", line: 1, fromStage: null, copiesFrom: [], image: "node:16-bullseye", isFinal: false },
      { index: 1, name: null, base: "node:16-bullseye-slim", line: 3, fromStage: null, copiesFrom: [0], image: "node:16-bullseye-slim", isFinal: true },
    ],
    info: { stages: ["build"], args: [], from_count: 2 },
    contextTruncated: false,
  };
}

const FINDINGS = [
  finding("cache-mount", "cache", "note", 2, "npm downloads everything again on each rebuild"),
  finding("apt-install-recommends", "size", "warning", 5, "apt-get installs recommended packages too", { fixable: true }),
  finding("apt-lists-left", "size", "warning", 5, "apt's package lists stay in the image", { fixable: true }),
  finding("key-in-image", "security", "problem", 6, "COPY puts .npmrc in the image"),
  finding("base-end-of-life", "security", "warning", 3, "Node.js 16 is past its end of life", { fixable: true, fix: "Move to node:26-slim: Node.js 26, with the same variant." }),
  finding("shell-form-cmd", "correctness", "warning", 7, "CMD uses shell form", { dockerCheck: "JSONArgsRecommended", fixable: true }),
  finding("relative-workdir", "correctness", "warning", 4, "WORKDIR is a relative path", { dockerCheck: "WorkdirRelativePath", fixable: true }),
];

function show(ui: React.ReactElement) {
  return render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>{ui}</QueryClientProvider>);
}

const props = (path: string, findings = FINDINGS) => ({ check: check(path, findings), text: TEXT, engine: "docker" as const, onJump: vi.fn(), onFix: vi.fn() });

const build = (path: string): BuildRecord => ({
  id: "b1",
  engine: "docker",
  spec: { context: "C:\\src\\legacy\\api", dockerfile: path, tags: ["legacy"], buildArgs: [], noCache: false, pull: false },
  status: "succeeded",
  startedMs: Date.now() - 3_600_000,
  finishedMs: Date.now() - 3_570_000,
  progress: {
    steps: [
      { index: 1, total: 3, instruction: "FROM docker.io/library/node:16-bullseye@sha256:0123", status: "done", output: [], startedMs: 0, finishedMs: 300, stage: "build" },
      { index: 2, total: 3, instruction: "RUN npm ci", status: "done", output: [], startedMs: 300, finishedMs: 18_700, stage: "build" },
      { index: 3, total: 3, instruction: "RUN apt-get install -y curl", status: "cached", output: [], startedMs: 18_700, finishedMs: 18_700, stage: "stage-1" },
    ],
    exporting: false,
    error: null,
  },
  error: null,
  logBytes: 0,
});

describe("Optimize", () => {
  it("lists cache and size findings, fixes them together and jumps to their lines", async () => {
    const p = props("C:\\src\\legacy\\api\\Dockerfile");
    ipc.handlers.builds_list = () => [build(p.check.path)];
    ipc.handlers.craft_base_advice = () => ({ image: "node:16-bullseye-slim", size: 80_000_000, platform: "linux/amd64", candidates: [], note: null });
    show(<OptimizePanel {...p} />);
    expect(screen.getByRole("region", { name: "Build cache" })).toBeTruthy();
    expect(within(screen.getByRole("region", { name: "Image size" })).getAllByRole("listitem")).toHaveLength(2);
    // Review Fixes… for the tab is on the workbench's panel bar (insightFixes); each row has its own Fix.
    expect(insightFixes(p.check).optimize).toEqual(["apt-install-recommends:5", "apt-lists-left:5"]);
    fireEvent.click(screen.getByRole("button", { name: "Line 2: npm downloads everything again on each rebuild" }));
    expect(p.onJump).toHaveBeenCalledWith(2);
    const steps = await screen.findByRole("list", { name: "Slowest steps" });
    expect(within(steps).getByText("RUN npm ci")).toBeTruthy();
    expect(within(steps).getByText("18.4 s")).toBeTruthy();
    fireEvent.click(within(steps).getByRole("button", { name: "Line 2: RUN npm ci" }));
    expect(p.onJump).toHaveBeenLastCalledWith(2);
    expect(ipc.log.filter((c) => c.cmd === "builds_list")).toHaveLength(1);
  });

  it("says when there's nothing to optimize and no build yet", async () => {
    const p = props("C:\\src\\clean\\Dockerfile", []);
    ipc.handlers.builds_list = () => [];
    ipc.handlers.craft_base_advice = () => ({ image: "node:16-bullseye-slim", size: null, platform: null, candidates: [], note: null });
    show(<OptimizePanel {...p} />);
    expect(screen.getByText("No cache or size findings")).toBeTruthy();
    expect(await screen.findByText(/No build of this Dockerfile yet/)).toBeTruthy();
    expect(insightCounts(check("x", FINDINGS))).toEqual({ optimize: 3, security: 2 });
  });
});

describe("Security", () => {
  const report: ScanReport = {
    image: "node:16-bullseye-slim",
    imageId: null,
    engine: "docker",
    scanner: "trivy",
    scannerVersion: "0.67.2",
    scannedMs: Date.UTC(2026, 11, 31),
    summary: { critical: 2, high: 3, medium: 1, low: 0, unknown: 0, fixable: 1 },
    vulnerabilities: [],
    scanners: [{ kind: "trivy", version: "0.67.2", found: 6 }],
  };
  const lifecycle = { image: "node:16-bullseye-slim", taken: "2026-12-31", parts: [{ release: "Node.js 16", until: "2023-09-11", ended: true, regularUntil: null, underneath: false }, { release: "Debian 11 (bullseye)", until: "2026-08-31", ended: true, regularUntil: "2024-08-14", underneath: true }] };

  it("puts the problems first, then the base image's end of life, its digest and its last scan", async () => {
    const p = props("C:\\src\\legacy\\api\\Dockerfile");
    ipc.handlers.craft_base_lifecycle = () => lifecycle;
    ipc.handlers.security_scanners = () => [{ kind: "trivy", path: "trivy", version: "0.67.2", managed: true }];
    ipc.handlers.security_report = () => report;
    ipc.handlers.registry_tag_details = () => ({ digest: "sha256:abc", platform: "linux/amd64", platformDigest: "sha256:def", size: 1, created: null, reproducible: false, platforms: [] });
    show(<SecurityPanel {...p} />);
    const cards = within(screen.getByRole("region", { name: "Security" })).getAllByRole("listitem");
    expect(cards[0].textContent).toContain("COPY puts .npmrc in the image");
    expect(await screen.findByText("Node.js 16: security fixes ended on Sep 11, 2023")).toBeTruthy();
    expect(screen.getByText("Debian 11 (bullseye): security fixes ended on Aug 31, 2026")).toBeTruthy();
    expect(screen.getByText("End-of-life dates from endoflife.date, as of Dec 31, 2026.")).toBeTruthy();
    fireEvent.click(screen.getAllByRole("button", { name: "Fix: Node.js 16 is past its end of life" })[0]);
    expect(p.onFix).toHaveBeenCalledWith(["base-end-of-life:3"]);
    fireEvent.click(screen.getByRole("button", { name: "Pin to Digest" }));
    await waitFor(() => expect(p.onFix).toHaveBeenLastCalledWith(["base:3:node:16-bullseye-slim@sha256:abc"]));
    expect(await screen.findByRole("link", { name: "Open Report" })).toBeTruthy();
    expect(screen.getByRole("img", { name: /2 critical, 3 high/ })).toBeTruthy();
  });

  it("pulls the base image before its first scan when the engine doesn't have it", async () => {
    const p = props("C:\\src\\legacy\\api\\Dockerfile");
    ipc.handlers.craft_base_lifecycle = () => lifecycle;
    ipc.handlers.security_scanners = () => [{ kind: "trivy", path: "trivy", version: "0.67.2", managed: true }];
    ipc.handlers.security_report = () => null;
    ipc.handlers.images_list = () => [{ id: "sha256:1", repository: "node", tag: "22-alpine", sizeBytes: 1, createdAt: 0, containers: 0 }];
    show(<SecurityPanel {...p} />);
    fireEvent.click(await screen.findByRole("button", { name: "Scan Base Image" }));
    await waitFor(() => expect(activity.runTask).toHaveBeenCalled());
    expect(activity.pull).toHaveBeenCalledWith("docker", "node:16-bullseye-slim");
  });

  it("offers a scanner when there's none", async () => {
    const p = props("C:\\src\\legacy\\api\\Dockerfile");
    ipc.handlers.craft_base_lifecycle = () => ({ image: "node:16-bullseye-slim", taken: "2026-12-31", parts: [] });
    ipc.handlers.security_scanners = () => [];
    ipc.handlers.security_report = () => null;
    show(<SecurityPanel {...p} />);
    expect(await screen.findByText(/needs Trivy or Grype/)).toBeTruthy();
    expect(screen.getByRole("button", { name: /Trivy/ })).toBeTruthy();
    expect(screen.getByText("Quayside's end-of-life table doesn't cover this image.")).toBeTruthy();
  });
});

describe("Validate", () => {
  it("says why an engine can't run BuildKit's checks", () => {
    engineState.current = { activeInfo: podman, engines: [podman] };
    show(<ValidatePanel {...props("C:\\src\\podman\\Dockerfile")} engine="podman" />);
    expect(screen.getByText("Podman can't run BuildKit's checks")).toBeTruthy();
    expect(screen.getByText("Podman builds with Buildah, which has no BuildKit checks.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Validate" })).toBeNull();
  });

  it("runs BuildKit's checks as a job and marks the ones Quayside's checks agree with", async () => {
    const p = props("C:\\src\\validate\\Dockerfile");
    ipc.handlers.craft_dockerfile_validate = () => ({
      warnings: [
        { rule: "WorkdirRelativePath", description: "d", detail: 'Relative workdir "app" can have unexpected results if the base image changes', url: "https://docs.docker.com/go/dockerfile/rule/workdir-relative-path/", line: 4, endLine: 4 },
        { rule: "FromAsCasing", description: "d", detail: "'as' and 'FROM' keywords' casing do not match", url: null, line: 1, endLine: 1 },
      ],
      error: null,
      tookMs: 1040,
    });
    show(<ValidatePanel {...p} />);
    fireEvent.click(screen.getByRole("button", { name: "Validate" }));
    const list = await screen.findByRole("list", { name: "BuildKit's warnings" });
    expect(activity.transferTask).toHaveBeenCalled();
    expect(ipc.log.find((c) => c.cmd === "craft_dockerfile_validate")?.args).toMatchObject({ engine: "docker", text: TEXT, path: "C:\\src\\validate\\Dockerfile", jobId: "job-1" });
    const [workdir, casing] = within(list).getAllByRole("listitem");
    expect(within(workdir).getByText("Quayside agrees")).toBeTruthy();
    expect(within(casing).queryByText("Quayside agrees")).toBeNull();
    expect(screen.getByText(/BuildKit found 2 warnings in 1 s\. Quayside's checks found 1 of them too\./)).toBeTruthy();
    fireEvent.click(within(workdir).getByRole("button", { name: "Line 4: WorkdirRelativePath" }));
    expect(p.onJump).toHaveBeenCalledWith(4);
    expect(screen.getByRole("button", { name: "Validate Again" })).toBeTruthy();
  });

  it("shows the line BuildKit can't read, and why a check couldn't run", async () => {
    const p = props("C:\\src\\broken\\Dockerfile");
    ipc.handlers.craft_dockerfile_validate = () => ({ warnings: [], error: { message: "dockerfile parse error on line 4: unknown instruction: RUNN (did you mean RUN?)", line: 4, endLine: 4 }, tookMs: 400 });
    show(<ValidatePanel {...p} />);
    fireEvent.click(screen.getByRole("button", { name: "Validate" }));
    expect(await screen.findByText("BuildKit can't read this Dockerfile")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /^Line 4: dockerfile parse error/ }));
    expect(p.onJump).toHaveBeenCalledWith(4);

    cleanup();
    const old = props("C:\\src\\old\\Dockerfile");
    ipc.handlers.craft_dockerfile_validate = () => Promise.reject({ code: "unsupported", message: "This Docker's Buildx can't run BuildKit's checks: they need Buildx 0.15 or later.", detail: null });
    show(<ValidatePanel {...old} />);
    fireEvent.click(screen.getByRole("button", { name: "Validate" }));
    expect(await screen.findByText(/they need Buildx 0\.15 or later/)).toBeTruthy();
  });
});
