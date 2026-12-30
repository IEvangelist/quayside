import { describe, expect, it } from "vitest";
import {
  applyBatch,
  applyStep,
  devcontainerSandbox,
  freeName,
  installHosts,
  laneMarks,
  limitsProblem,
  microvmProblem,
  nearestEvent,
  portProblem,
  presetSandbox,
  sampleAt,
  stepPlayhead,
  stepTitle,
  withinPick,
  type DevcontainerPlan,
  type FlightEvent,
  type FlightRecord,
  type SandboxPreset,
} from "../lib/sandboxes";

const claude: SandboxPreset = {
  id: "claude-code",
  name: "Claude Code",
  vendor: "Anthropic",
  image: "docker.io/library/node:22-bookworm",
  hosts: ["api.anthropic.com", "registry.npmjs.org", "github.com"],
  keys: ["ANTHROPIC_API_KEY"],
  install: "npm install -g @anthropic-ai/claude-code",
  command: "claude",
  limits: { memoryMb: 4096, swapMb: 0, pids: 2048 },
  saved: [{ name: "ANTHROPIC_API_KEY", saved: true }],
  microvmInstall: "set -e; busybox wget -q https://nodejs.org/dist/v22.24.0/node-v22.24.0-linux-x64.tar.xz; npm install -g @anthropic-ai/claude-code",
  microvmHosts: ["nodejs.org"],
};

const empty: FlightRecord = {
  events: [],
  summary: { commands: 0, failedCommands: 0, toolCalls: 0, requests: 0, denied: 0, bytes: 0, hosts: [], filesChanged: 0, peakCpuPct: null, peakMemoryBytes: null, firstMs: null, lastMs: null },
  recording: true,
  truncated: false,
};

const egress = (atMs: number, host: string, allowed: boolean, bytes = 0): FlightEvent => ({ kind: "egress", atMs, host, port: 443, method: "CONNECT", allowed, status: allowed ? 200 : 403, bytes, durationMs: 10 });

describe("a sandbox's start, step by step", () => {
  it("folds each message into its step: running, its lines, then how it ended", () => {
    let steps = applyStep([], { step: "pull", state: "running" }, 1_000);
    steps = applyStep(steps, { step: "pull", state: "running", text: "Pulling fs layer" }, 1_100);
    steps = applyStep(steps, { step: "pull", state: "done" }, 2_000);
    steps = applyStep(steps, { step: "install", state: "running" }, 2_100);
    steps = applyStep(steps, { step: "install", state: "failed", text: "npm error 403 Forbidden" }, 3_000);
    expect(steps.map((s) => [s.step, s.status, s.endedMs])).toEqual([
      ["pull", "pass", 2_000],
      ["install", "fail", 3_000],
    ]);
    expect(steps[0].lines).toEqual(["Pulling fs layer"]);
    expect(steps[1].error).toBe("npm error 403 Forbidden");
  });

  it("keeps only the newest 40 lines of a long build", () => {
    let steps = applyStep([], { step: "build", state: "running" }, 0);
    for (let i = 1; i <= 100; i++) steps = applyStep(steps, { step: "build", state: "running", text: `#${i}` }, i);
    expect(steps[0].lines).toHaveLength(40);
    expect(steps[0].lines.at(-1)).toBe("#100");
  });
});

describe("the flight record, live", () => {
  it("counts a batch the way the recorder summarizes it", () => {
    const batch: FlightEvent[] = [
      { kind: "command", atMs: 10, by: "You", command: "npm test", exitCode: 1, durationMs: 900 },
      egress(20, "pypi.org", false),
      egress(30, "api.anthropic.com", true, 2_048),
      egress(40, "api.anthropic.com", true, 1_024),
      { kind: "files", atMs: 50, folder: "/workspace", created: 1, changed: 2, removed: 0, paths: ["src/a.ts"] },
      { kind: "sample", atMs: 60, cpuPct: 42.5, memoryBytes: 900, netInBytes: 0, netOutBytes: 0 },
    ];
    const { summary } = applyBatch(empty, batch);
    expect(summary).toMatchObject({ commands: 1, failedCommands: 1, requests: 3, denied: 1, bytes: 3_072, filesChanged: 3, peakCpuPct: 42.5, peakMemoryBytes: 900, firstMs: 10, lastMs: 60 });
    expect(summary.hosts).toEqual([
      { host: "api.anthropic.com", requests: 2, denied: 0, bytes: 3_072 },
      { host: "pypi.org", requests: 1, denied: 1, bytes: 0 },
    ]);
  });

  it("keeps the newest 2,000 events on screen and says the rest were left out", () => {
    const many = Array.from({ length: 2_100 }, (_, i) => egress(i, "github.com", true));
    const record = applyBatch(empty, many);
    expect(record.events).toHaveLength(2_000);
    expect(record.events[0].atMs).toBe(100);
    expect(record.truncated).toBe(true);
    expect(applyBatch(empty, many, 500).events).toHaveLength(500);
  });

  it("finds the event nearest a time, taking the earlier one on a tie", () => {
    const events = [egress(100, "a", true), egress(200, "b", true), egress(400, "c", true)];
    expect([0, 140, 150, 160, 299, 300, 301, 900].map((at) => nearestEvent(events, at))).toEqual([0, 0, 0, 1, 1, 1, 2, 2]);
    expect(nearestEvent([], 5)).toBe(-1);
  });

  it("moves the playhead by event, by a step with Shift, and to either end, within the record", () => {
    const events = [egress(1_000, "a", true), egress(2_000, "b", true), egress(60_000, "c", true)];
    const step = (at: number, key: string, shift = false) => stepPlayhead(events, at, key, shift, 30_000);
    expect(step(2_000, "ArrowRight")).toBe(60_000);
    expect(step(2_000, "ArrowLeft")).toBe(1_000);
    expect(step(1_500, "ArrowRight"), "from between two events").toBe(2_000);
    expect(step(1_000, "ArrowLeft"), "stays on the first").toBe(1_000);
    expect(step(60_000, "ArrowRight"), "stays on the newest").toBe(60_000);
    expect(step(2_000, "ArrowRight", true)).toBe(32_000);
    expect(step(50_000, "ArrowRight", true), "no further than the newest").toBe(60_000);
    expect(step(2_000, "ArrowLeft", true)).toBe(1_000);
    expect([step(30_000, "Home"), step(30_000, "End")]).toEqual([1_000, 60_000]);
    expect(step(30_000, "PageUp")).toBeNull();
    expect(stepPlayhead([], 0, "End", false, 1)).toBeNull();
  });

  it("keeps the events in a picked stretch, ends included, and all of them for a moment", () => {
    const events = [egress(100, "a", true), egress(200, "b", true), egress(300, "c", true)];
    expect(withinPick(events, { from: 200, to: 300 }).map((e) => e.atMs)).toEqual([200, 300]);
    expect(withinPick(events, { at: 200 })).toBe(events);
    expect(withinPick(events, null)).toBe(events);
  });

  it("reads the CPU and memory nearest a time", () => {
    const sample = (atMs: number, cpuPct: number): FlightEvent => ({ kind: "sample", atMs, cpuPct, memoryBytes: 1, netInBytes: 0, netOutBytes: 0 });
    expect(sampleAt([sample(0, 5), egress(10, "a", true), sample(30, 40)], 20)).toMatchObject({ cpuPct: 40 });
    expect(sampleAt([egress(10, "a", true)], 20)).toBeNull();
  });

  it("places marks by time on their lanes, flagging refused requests and failed commands", () => {
    const marks = laneMarks([egress(0, "github.com", true), egress(50, "pypi.org", false), { kind: "command", atMs: 100, by: "You", command: "make", exitCode: 2, durationMs: 1 }], 0, 100);
    expect(marks.map((m) => [m.lane, m.at, m.flag])).toEqual([
      ["network", 0, false],
      ["network", 0.5, true],
      ["commands", 1, true],
    ]);
  });
});

describe("new sandboxes", () => {
  it("shares the project folder read-write at /workspace for an agent, and nothing without one", () => {
    const made = presetSandbox(claude, "claude-shop", "runsc", "  C:\\src\\shop ");
    expect(made).toMatchObject({ preset: "claude-code", workdir: "/workspace", keys: ["ANTHROPIC_API_KEY"], install: claude.install, network: { mode: "allow", hosts: claude.hosts } });
    expect(made.shares).toEqual([{ host: "C:\\src\\shop", target: "/workspace", writable: true }]);
    expect(presetSandbox(claude, "x", "runsc", " ").shares).toEqual([]);
    // Editing the new sandbox's lists leaves the preset as it was.
    if (made.network.mode === "allow") made.network.hosts.push("pypi.org");
    made.limits!.memoryMb = 1;
    expect(claude.hosts).toHaveLength(3);
    expect(claude.limits.memoryMb).toBe(4096);
  });

  it("starts a devcontainer.json's sandbox with no network unless hosts are given", () => {
    const plan: DevcontainerPlan = {
      file: "C:\\src\\api\\.devcontainer\\devcontainer.json",
      folder: "C:\\src\\api",
      name: "api",
      image: "mcr.microsoft.com/devcontainers/dotnet:10.0",
      dockerfile: null,
      context: null,
      dockerfileSha256: null,
      buildArgs: [],
      ports: [8080],
      env: [{ key: "ASPNETCORE_ENVIRONMENT", value: "Development" }],
      workspace: "/workspaces/api",
      install: "dotnet restore",
      features: [],
      skipped: [],
    };
    expect(devcontainerSandbox(plan, "api", "runsc", []).network).toEqual({ mode: "off" });
    expect(devcontainerSandbox(plan, "api", "runsc", ["api.nuget.org"])).toMatchObject({
      network: { mode: "allow", hosts: ["api.nuget.org"] },
      shares: [{ host: "C:\\src\\api", target: "/workspaces/api", writable: true }],
      ports: [{ port: 8080 }],
      devcontainer: { file: plan.file },
    });
  });

  it("names the registries an install command downloads from", () => {
    expect(installHosts("npm ci && npm run build")).toEqual(["registry.npmjs.org"]);
    expect(installHosts("pip install -r requirements.txt")).toEqual(["pypi.org", "files.pythonhosted.org"]);
    expect(installHosts("dotnet restore")).toEqual(["api.nuget.org"]);
    expect(installHosts("cargo fetch; npm install")).toEqual(["registry.npmjs.org", "index.crates.io", "static.crates.io"]);
    expect(installHosts("make setup")).toEqual([]);
    expect(installHosts(null)).toEqual([]);
  });

  it("finds a free name, numbering after one that's taken", () => {
    expect(freeName("Claude Code", [])).toBe("claude-code");
    expect(freeName("claude-code", ["Claude-Code", "claude-code-2"])).toBe("claude-code-3");
  });

  it("checks limits and ports as Quayside does before saving", () => {
    expect(limitsProblem({ memoryMb: 4096, swapMb: 0, pids: 2048 })).toBeNull();
    expect(limitsProblem({ swapMb: 512 })).toBe("Set memory before swap: swap is counted on top of it.");
    expect(limitsProblem({ cpus: 0.05 })).toBe("CPUs run from 0.1 to 256.");
    expect(limitsProblem({ pids: 8 })).toBe("Allow from 16 to 4,194,304 processes.");
    expect(portProblem(5173, 5173, [])).toBeNull();
    expect(portProblem(70_000, 70_000, [])).toBe("Port numbers run from 1 to 65535.");
    expect(portProblem(3000, 8080, [{ port: 8080, hostPort: 8080 }])).toBe("Another port already answers at 127.0.0.1:8080.");
    expect(portProblem(8080, 8080, [{ port: 8080, hostPort: 8080 }])).toBeNull();
  });

  it("puts a preset in a microVM with Node.js installed first, nodejs.org allowed and only its memory", () => {
    const made = presetSandbox(claude, "claude-vm", "runsc", "C:\\src\\shop", { diskGb: 32 });
    expect(made).toMatchObject({ image: "", runtime: null, install: claude.microvmInstall, limits: { memoryMb: 4096 }, microvm: { diskGb: 32 } });
    expect(made.network).toEqual({ mode: "allow", hosts: [...claude.hosts, "nodejs.org"] });
    expect(presetSandbox({ ...claude, microvmHosts: ["github.com"] }, "x", null, "", { diskGb: null }).network).toEqual({ mode: "allow", hosts: claude.hosts });
    expect(presetSandbox(claude, "engine", "runsc", "").microvm).toBeUndefined();
  });

  it("checks a microVM's CPUs, memory and disk as Quayside does", () => {
    expect(microvmProblem({ cpus: 4, memoryMb: 4096 }, 32)).toBeNull();
    expect(microvmProblem({}, null)).toBeNull();
    expect(microvmProblem({ cpus: 3 }, null)).toBe("A microVM takes 1, 2, 4 or 8 CPUs.");
    expect(microvmProblem({ cpus: 0.5 }, null)).toBe("A microVM takes 1, 2, 4 or 8 CPUs.");
    expect(microvmProblem({ memoryMb: 128 }, null)).toBe("A microVM's memory runs from 256 MB to 64 GB.");
    expect(microvmProblem({}, 0)).toBe("A microVM's disk runs from 1 to 256 GB.");
    expect(microvmProblem({}, 12.5)).toBe("A microVM's disk runs from 1 to 256 GB.");
  });

  it("names a microVM's start stages for what they do", () => {
    const vm = { image: "nvx/ubuntu:26.04.1@v0.1.0-dev.e5d6ef54c000", preset: null, install: null, isolation: "microVm" as const };
    expect(stepTitle("disk", vm, null)).toBe("Make its disk");
    expect(stepTitle("gateway", vm, null)).toBe("Start its egress proxy");
    expect(stepTitle("container", vm, null)).toBe("Boot its microVM");
    expect(stepTitle("container", { ...vm, isolation: "gvisor" }, null)).toBe("Start the sandbox on its own kernel");
  });
});
