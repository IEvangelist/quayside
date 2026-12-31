import { describe, expect, it } from "vitest";
import type { BuildRecord, BuildStep } from "../lib/api";
import type { DockerfileFinding } from "../lib/craft";
import { agreeing, dockerfileOf, formatStepTime, instructionsOf, lastBuildOf, lineNotes, mapSteps, type BuildCheck } from "../lib/dockerfileInsights";

const TEXT = [
  "# syntax=docker/dockerfile:1",
  "FROM node:22-alpine AS build",
  "WORKDIR /src",
  "COPY package.json package-lock.json ./",
  "RUN npm ci",
  "COPY . .",
  "RUN npm run build && \\",
  "    # a comment inside the continuation",
  "    npm prune --omit=dev",
  "RUN <<EOF",
  "echo heredoc",
  "EOF",
  "",
  "FROM node:22-alpine",
  "WORKDIR /app",
  "COPY package.json package-lock.json ./",
  "COPY --from=build /src/dist ./dist",
  'CMD ["node", "dist/server.js"]',
  "",
].join("\n");

let clock = 1_000;
const step = (index: number, instruction: string, status: BuildStep["status"], ms: number, stage: string | null = null): BuildStep => {
  const startedMs = clock;
  clock += ms;
  return { index, total: 9, instruction, status, output: [], startedMs, finishedMs: status === "running" ? null : clock, stage };
};

const record = (id: string, dockerfile: string | undefined, startedMs: number, status: BuildRecord["status"] = "succeeded", steps: BuildStep[] = []): BuildRecord => ({
  id,
  engine: "docker",
  spec: { context: "C:\\src\\shop\\api", dockerfile, tags: ["shop-api"], buildArgs: [], noCache: false, pull: false },
  status,
  startedMs,
  finishedMs: startedMs + 30_000,
  progress: { steps, exporting: false, error: null },
  error: null,
  logBytes: 0,
});

describe("Dockerfile instructions", () => {
  it("joins continuations, skips comments inside them and heredoc bodies, and numbers stages", () => {
    const ins = instructionsOf(TEXT);
    expect(ins.map((i) => [i.line, i.keyword, i.stage])).toEqual([
      [2, "FROM", 0],
      [3, "WORKDIR", 0],
      [4, "COPY", 0],
      [5, "RUN", 0],
      [6, "COPY", 0],
      [7, "RUN", 0],
      [10, "RUN", 0],
      [14, "FROM", 1],
      [15, "WORKDIR", 1],
      [16, "COPY", 1],
      [17, "COPY", 1],
      [18, "CMD", 1],
    ]);
    expect(ins[5].text).toBe("RUN npm run build && npm prune --omit=dev");
    expect(ins[0].stageName).toBe("build");
  });

  it("follows the escape directive", () => {
    const ins = instructionsOf("# escape=`\nFROM mcr.microsoft.com/windows/nanoserver:ltsc2022\nRUN dir `\n  C:\\\nUSER app\n");
    expect(ins.map((i) => i.line)).toEqual([2, 3, 5]);
  });
});

describe("The last build's steps on lines", () => {
  const steps = [
    step(1, "FROM docker.io/library/node:22-alpine@sha256:0123", "done", 300, "build"),
    step(2, "WORKDIR /src", "cached", 0, "build"),
    step(3, "COPY package.json package-lock.json ./", "cached", 0, "build"),
    step(4, "RUN npm ci", "done", 18_400, "build"),
    step(5, "COPY . .", "done", 140, "build"),
    step(6, "RUN npm run build &&     npm prune --omit=dev", "done", 6_820, "build"),
    step(7, "FROM docker.io/library/node:22-alpine@sha256:0123", "done", 0, "stage-1"),
    step(8, "COPY package.json package-lock.json ./", "cached", 0, "stage-1"),
    step(9, "COPY --from=build /src/dist ./dist", "done", 210, "stage-1"),
  ];

  it("matches each step to the instruction that ran it, the same text in two stages included", () => {
    const mapped = mapSteps(TEXT, { progress: { steps, exporting: false, error: null } });
    expect(mapped.map((m) => m.line)).toEqual([2, 3, 4, 5, 6, 7, 14, 16, 17]);
  });

  it("notes times, cache hits and the slow steps", () => {
    const notes = lineNotes(TEXT, { progress: { steps, exporting: false, error: null }, startedMs: 0, finishedMs: 3_600_000 }, 3_600_000 + 60_000);
    const at = (line: number) => notes.find((n) => n.line === line);
    expect(at(5)).toMatchObject({ text: "18.4 s", tone: "warn" });
    expect(at(7)).toMatchObject({ text: "6.8 s", tone: "warn" });
    expect(at(6)).toMatchObject({ text: "0.1 s", tone: "neutral" });
    expect(at(4)).toMatchObject({ text: "cached", tone: "good" });
    expect(at(4)?.title).toMatch(/^This step came from the build cache in the last build, 1 minute ago\.$/);
    expect(at(17)).toMatchObject({ text: "0.2 s" });
    expect(notes.map((n) => n.line)).toEqual([...notes.map((n) => n.line)].sort((a, b) => a - b));
  });

  it("leaves a line that changed since the build without a note", () => {
    const edited = TEXT.replace("RUN npm ci", "RUN npm ci --omit=dev");
    expect(lineNotes(edited, { progress: { steps, exporting: false, error: null }, startedMs: 0, finishedMs: 1 }).some((n) => n.line === 5)).toBe(false);
  });

  it("finds a heredoc's step by its first line", () => {
    const heredoc = [step(1, "FROM node:22", "done", 100), step(2, "RUN <<EOF echo heredoc EOF", "done", 2_000)];
    expect(mapSteps("FROM node:22\nRUN <<EOF\necho heredoc\nEOF\n", { progress: { steps: heredoc, exporting: false, error: null } }).map((m) => m.line)).toEqual([1, 2]);
  });

  it("says when a step failed", () => {
    const failed = [step(1, "FROM node:22", "done", 100), step(2, "RUN npm ci", "failed", 4_900)];
    expect(lineNotes("FROM node:22\nRUN npm ci\n", { progress: { steps: failed, exporting: false, error: null }, startedMs: 0, finishedMs: 5_000 })).toMatchObject([
      { line: 1, text: "0.1 s" },
      { line: 2, text: "failed", tone: "warn" },
    ]);
  });
});

describe("Which build is a Dockerfile's last", () => {
  it("takes the newest finished build of the same file, however its path is written", () => {
    const records = [
      record("old", undefined, 1_000),
      record("newer", "C:/SRC/shop/api/Dockerfile", 5_000),
      record("running", undefined, 9_000, "running"),
      record("other", "C:\\src\\shop\\api\\Dockerfile.dev", 7_000),
    ];
    expect(lastBuildOf(records, "C:\\src\\shop\\api\\Dockerfile")?.id).toBe("newer");
    expect(lastBuildOf(records, "C:\\src\\elsewhere\\Dockerfile")).toBeNull();
    expect(dockerfileOf(record("rel", "build/Dockerfile", 0))).toBe("C:/src/shop/api/build/Dockerfile");
  });
});

describe("BuildKit and Quayside agreeing", () => {
  const finding = (dockerCheck: string | null, line: number): DockerfileFinding => ({
    id: `x:${line}`,
    rule: "shell-form-cmd",
    category: "correctness",
    severity: "warning",
    line,
    endLine: line,
    title: "",
    detail: "",
    fix: "",
    snippet: null,
    dockerCheck,
    fixable: false,
  });
  const warning = (rule: string, line: number | null): BuildCheck => ({ rule, description: "", detail: "", url: null, line, endLine: line });

  it("matches the same Docker check on the same line", () => {
    expect(agreeing(warning("JSONArgsRecommended", 10), [finding("JSONArgsRecommended", 10)])).not.toBeNull();
    expect(agreeing(warning("JSONArgsRecommended", 10), [finding("JSONArgsRecommended", 4)])).toBeNull();
    expect(agreeing(warning("FromAsCasing", 1), [finding("JSONArgsRecommended", 1)])).toBeNull();
    expect(agreeing(warning("jsonargsrecommended", null), [finding("JSONArgsRecommended", 4)])).not.toBeNull();
  });
});

describe("Step times", () => {
  it("reads as seconds, then minutes", () => {
    expect([formatStepTime(10), formatStepTime(300), formatStepTime(12_440), formatStepTime(65_000)]).toEqual(["<0.1 s", "0.3 s", "12.4 s", "1 min 5 s"]);
  });
});
