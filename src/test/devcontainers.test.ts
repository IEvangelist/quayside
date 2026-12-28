import { describe, expect, it } from "vitest";
import { nodeTooOld } from "../components/DevContainerParts";
import type { AppModel } from "../lib/api";
import {
  applyEvent,
  busyLamp,
  devLamp,
  featureName,
  isDevContainer,
  relativeTo,
  shortImage,
  shownStatus,
  sourceSummary,
  stepLine,
  vsCodeCommand,
  type DevConfig,
  type DevContainerApp,
  type DevRun,
} from "../lib/devcontainers";

const config = (over: Partial<DevConfig> = {}): DevConfig => ({
  name: null,
  source: { kind: "image", image: "mcr.microsoft.com/devcontainers/typescript-node:1-22-bookworm" },
  features: [],
  forwardPorts: [],
  appPorts: [],
  lifecycle: [],
  remoteUser: null,
  containerUser: null,
  workspaceFolder: null,
  extensions: [],
  shutdownAction: null,
  runArgs: [],
  mounts: [],
  env: [],
  hostRequirements: [],
  ...over,
});

function dev(over: Partial<DevContainerApp["devcontainer"]> = {}, created = true): DevContainerApp {
  const container = {
    name: "vigorous_hopper",
    role: "main" as const,
    sidecarOf: null,
    containerId: created ? "abc123" : null,
    containerName: created ? "vigorous_hopper" : null,
    image: "vsc-storefront-features",
    build: true,
    state: created ? ("running" as const) : null,
    health: null,
    healthcheck: false,
    exitCode: null,
    ports: [],
    networks: [],
    mounts: [],
  };
  const app: AppModel = {
    name: "storefront",
    provider: "devcontainer",
    file: null,
    dir: "C:\\src\\storefront",
    workloads: [{ name: "vigorous_hopper", replicas: 1, containers: [container] }],
    networks: [],
    volumes: [],
    endpoints: [],
    edges: [],
    status: { phase: created ? "up" : "notStarted", longRunning: 1, longRunningUp: created ? 1 : 0, inits: 0, initsDone: 0, detail: null },
    running: created ? 1 : 0,
    openedMs: null,
    missing: false,
    watch: { workloads: [], issues: [] },
  };
  return {
    ...app,
    provider: "devcontainer",
    devcontainer: {
      key: "98d2827c1e55",
      folder: "C:\\src\\storefront",
      configFile: "C:\\src\\storefront\\.devcontainer\\devcontainer.json",
      config: config(),
      problem: null,
      configMissing: false,
      unreadable: null,
      variant: null,
      composeProject: null,
      service: null,
      workspaceFolder: "/workspaces/storefront",
      timelineApp: "dev-container-98d2827c1e55",
      uri: "vscode-remote://dev-container+433a5c7372635c73746f726566726f6e74/workspaces/storefront",
      openedMs: null,
      labeled: true,
      ...over,
    },
  };
}

describe("reading a dev container", () => {
  it("names features and images the short way", () => {
    expect(featureName("ghcr.io/devcontainers/features/docker-outside-of-docker:1")).toBe("docker-outside-of-docker");
    expect(featureName("ghcr.io/devcontainers/features/node@sha256:abc")).toBe("node");
    expect(featureName("./local-feature")).toBe("local-feature");
    expect(shortImage("mcr.microsoft.com/devcontainers/python:3")).toBe("devcontainers/python:3");
    expect(shortImage("docker.io/library/alpine:3.21@sha256:bc21487101ae47172509130ee1092cc273a831968d64b617776d1f69c81e42ab")).toBe("alpine:3.21");
    expect(shortImage("ghcr.io/contoso/dev:1")).toBe("ghcr.io/contoso/dev:1");
  });

  it("shows paths inside the folder from it, whatever the case of a Windows drive", () => {
    expect(relativeTo("C:\\src\\shop", "c:\\src\\shop\\.devcontainer\\Dockerfile")).toBe(".devcontainer\\Dockerfile");
    expect(relativeTo("/home/dev/shop/", "/home/dev/shop/.devcontainer/compose.yaml")).toBe(".devcontainer/compose.yaml");
    expect(relativeTo("/home/dev/shop", "/home/dev/shopping/compose.yaml")).toBe("/home/dev/shopping/compose.yaml");
    expect(relativeTo("/home/dev/Shop", "/home/dev/shop/x")).toBe("/home/dev/shop/x");
  });

  it("says what it's built from in a few words", () => {
    expect(sourceSummary(dev())).toBe("devcontainers/typescript-node:1-22-bookworm");
    const features = [{ id: "ghcr.io/devcontainers/features/github-cli:1", options: [] }];
    expect(sourceSummary(dev({ config: config({ features }) }))).toBe("devcontainers/typescript-node:1-22-bookworm + 1 feature");
    const dockerfile = config({ source: { kind: "dockerfile", dockerfile: "C:\\src\\storefront\\.devcontainer\\Dockerfile", context: "C:\\src\\storefront", target: null, args: [] } });
    expect(sourceSummary(dev({ config: dockerfile }))).toBe(".devcontainer\\Dockerfile");
    expect(sourceSummary(dev({ config: config({ source: { kind: "compose", files: [], service: "app", runServices: [] } }) }))).toBe("Compose · app");
    expect(sourceSummary(dev({ config: null, problem: { message: "A comma is missing at the end of this line.", line: 8, column: 38, excerpt: [] } }))).toBe("devcontainer.json has an error");
    expect(sourceSummary(dev({ config: null, configMissing: true }))).toBe("devcontainer.json is missing");
  });

  it("lamps a dev container that can't be built, and otherwise reads like any app", () => {
    const broken = dev({ config: null, problem: { message: "x", line: 1, column: 1, excerpt: [] } }, false);
    expect(devLamp(broken)).toMatchObject({ tone: "danger", label: "Config error" });
    expect(devLamp(dev({ config: null, unreadable: "Access is denied." }, false))).toMatchObject({ tone: "warn", label: "Can't read config" });
    // A broken file doesn't change what a running container is.
    expect(devLamp(dev({ config: null, problem: { message: "x", line: 1, column: 1, excerpt: [] } }))).toMatchObject({ label: "Running" });
    expect(devLamp(dev({}, false))).toMatchObject({ label: "Not started" });
  });

  it("tells dev containers from other apps", () => {
    const d = dev();
    expect(isDevContainer(d)).toBe(true);
    const { devcontainer: _, ...compose } = d;
    expect(isDevContainer({ ...compose, provider: "compose" } as AppModel)).toBe(false);
  });

  it("builds the command that opens it from a terminal", () => {
    expect(vsCodeCommand(dev())).toBe('code --folder-uri "vscode-remote://dev-container+433a5c7372635c73746f726566726f6e74/workspaces/storefront"');
  });

  it("knows which Node.js is too old to install the CLI with", () => {
    expect(nodeTooOld("22.21.1")).toBe(false);
    expect(nodeTooOld("22.12.0")).toBe(false);
    expect(nodeTooOld("24.0.0")).toBe(false);
    expect(nodeTooOld("22.11.0")).toBe(true);
    expect(nodeTooOld("v20.18.1")).toBe(true);
    // A version Quayside can't read doesn't block anything.
    expect(nodeTooOld(null)).toBe(false);
    expect(nodeTooOld("unknown")).toBe(false);
  });
});

describe("a Rebuild as it happens", () => {
  const run = (over: Partial<DevRun> = {}): DevRun => ({ key: "k", name: "storefront", action: "rebuild", engine: "docker", jobId: "j", steps: [], log: [], status: "running", error: null, startedAt: 0, ...over });

  it("follows the CLI's steps and keeps the latest output", () => {
    let r = run();
    r = { ...r, ...applyEvent(r, { kind: "steps", steps: [{ id: "image", title: "Pull alpine" }, { id: "hook:postCreateCommand", title: "Run postCreateCommand" }] }) };
    expect(r.steps.map((s) => s.status)).toEqual(["waiting", "waiting"]);
    r = { ...r, ...applyEvent(r, { kind: "step", id: "hook:postCreateCommand", status: "running", summary: "npm ci", elapsedMs: null }) };
    expect(r.steps[1]).toMatchObject({ status: "running", summary: "npm ci" });
    r = { ...r, ...applyEvent(r, { kind: "step", id: "hook:postCreateCommand", status: "done", summary: null, elapsedMs: 18_700 }) };
    expect(r.steps[1]).toMatchObject({ status: "done", summary: null, elapsedMs: 18_700 });
    r = { ...r, ...applyEvent(r, { kind: "log", lines: Array.from({ length: 450 }, (_, i) => `line ${i}`) }) };
    expect(r.log).toHaveLength(400);
    expect(r.log[0]).toBe("line 50");
  });

  it("shows a step cut short by a failure or Cancel for what it was", () => {
    expect(shownStatus({ status: "running" }, { status: "failed" })).toBe("failed");
    expect(shownStatus({ status: "running" }, { status: "cancelled" })).toBe("cancelled");
    expect(shownStatus({ status: "waiting" }, { status: "failed" })).toBe("skipped");
    expect(shownStatus({ status: "waiting" }, { status: "running" })).toBe("waiting");
    expect(shownStatus({ status: "done" }, { status: "succeeded" })).toBe("done");
  });

  it("writes finished steps into Activity, with their time", () => {
    expect(stepLine({ id: "image", title: "Build the image", status: "done", summary: null, elapsedMs: 21_400 })).toBe("Build the image (21.4 s)");
    expect(stepLine({ id: "image", title: "Build the image", status: "done", summary: null, elapsedMs: 40 })).toBe("Build the image");
    expect(stepLine({ id: "h", title: "Run postCreateCommand", status: "failed", summary: "npm ci failed.", elapsedMs: 1 })).toBe("Run postCreateCommand failed: npm ci failed.");
    expect(stepLine({ id: "x", title: "Remove the old container", status: "skipped", summary: "Not needed", elapsedMs: null })).toBeNull();
  });

  it("lamps the step it's on", () => {
    expect(busyLamp(undefined)).toBeNull();
    expect(busyLamp(run({ status: "succeeded" }))).toBeNull();
    expect(busyLamp(run({ steps: [{ id: "image", title: "Pull alpine", status: "running", summary: null, elapsedMs: null }] }))).toMatchObject({ label: "Pull alpine…", spin: true });
    expect(busyLamp(run({ action: "stop" }))).toMatchObject({ label: "Stopping…" });
  });
});
