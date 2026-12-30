// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { KubeClusterRuntime, KubeClusterStatus, KubeStatus } from "../lib/api";

let cluster: KubeClusterStatus;
vi.mock("../lib/kube", async (original) => ({ ...(await original<typeof import("../lib/kube")>()), useKubeCluster: () => ({ data: cluster }) }));
vi.mock("../lib/activity", () => ({ useActivity: () => ({ runTask: vi.fn(), notify: vi.fn() }) }));
vi.mock("../lib/ui", () => ({ useUi: () => ({ confirm: vi.fn() }) }));
vi.mock("../lib/engine", () => ({ useActiveKind: () => "wslc" }));

const { KubeSetup, clusterHint, clusterLine } = await import("../components/KubeCluster");

afterEach(cleanup);

const wsl: KubeClusterRuntime = { support: "available", kind: "wsl", engine: null };
const k3dOnDocker: KubeClusterRuntime = { support: "available", kind: "k3d", engine: "docker" };
const k3dOnWslc: KubeClusterRuntime = { support: "unsupported", reason: "WSL Containers can't run privileged containers, which k3s needs.", kind: "k3d", engine: "wslc" };

const base: KubeClusterStatus = {
  support: "available",
  state: "notInstalled",
  kind: null,
  runtimes: [k3dOnDocker, wsl],
  version: "v1.37.4+k3s1",
  versionStatus: "supported",
  upgrades: [],
  metrics: false,
  engine: null,
  agents: 0,
  ports: [],
  location: null,
  defaultLocation: "C:\\data\\k3s",
  diskBytes: null,
  port: 6443,
  context: "quayside",
  inKubeconfig: false,
  addContext: true,
  startWithQuayside: false,
  startOnOpen: false,
  kubectl: null,
  kubectlDownloaded: false,
  kubectlVersion: "v1.37.4",
  error: null,
  damage: null,
};
const nothing: KubeStatus = { kubectl: null, version: null, contexts: [], current: null, context: null, namespace: null, problem: "kubectl isn't on PATH." };

function show(status: KubeStatus, c: KubeClusterStatus) {
  cluster = c;
  render(
    <QueryClientProvider client={new QueryClient()}>
      <KubeSetup status={status} checking={false} onRecheck={() => {}} />
    </QueryClientProvider>,
  );
}

describe("Kubernetes set-up checklist", () => {
  it("offers kubectl and both ways to run the cluster on a Windows PC with Docker", () => {
    show(nothing, base);
    expect(screen.getByRole("button", { name: "Get kubectl" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Set Up Cluster…" })).toBeTruthy();
    expect(screen.getByText("A k3s cluster in containers on Docker Engine, or in a WSL distro of its own.")).toBeTruthy();
  });

  it("offers containers alone on a Mac or Linux PC with Docker or Podman", () => {
    show(nothing, { ...base, runtimes: [{ ...k3dOnDocker, engine: "podman" }] });
    expect(screen.getByText("A k3s cluster in containers on Podman.")).toBeTruthy();
  });

  it("offers Start for a stopped cluster", () => {
    show({ ...nothing, kubectl: "kubectl" }, { ...base, state: "stopped", kind: "k3d", engine: "docker", kubectl: "kubectl" });
    expect(screen.queryByRole("button", { name: "Get kubectl" })).toBeNull();
    expect(screen.getByRole("button", { name: "Start Cluster" })).toBeTruthy();
  });

  it("says why it can't run here and gives commands to copy instead", () => {
    show(nothing, { ...base, support: "unsupported", reason: k3dOnWslc.support === "unsupported" ? k3dOnWslc.reason : "", runtimes: [k3dOnWslc] });
    expect(screen.queryByRole("button", { name: "Set Up Cluster…" })).toBeNull();
    expect(screen.getByText(/can't run privileged containers/)).toBeTruthy();
    expect(screen.getByText("kind create cluster")).toBeTruthy();
    expect(screen.getByText("minikube start")).toBeTruthy();
  });
});

describe("Quayside's cluster in Settings", () => {
  it("says where a running cluster runs, with its nodes", () => {
    const running: KubeClusterStatus = { ...base, state: "running", kind: "k3d", engine: "podman", agents: 2, inKubeconfig: true };
    expect(clusterLine(running)).toEqual({ tone: "ok", text: "Running in containers on Podman on https://127.0.0.1:6443, 1 server and 2 agents." });
    expect(clusterHint(running)).toContain("k3d-quayside-* on Podman, which keep running after Quayside quits");
  });

  it("names the WSL distro's disk for the distro cluster", () => {
    const running: KubeClusterStatus = { ...base, state: "running", kind: "wsl", location: "D:\\k3s", diskBytes: 600_000_000 };
    expect(clusterLine(running)?.text).toBe("Running in its WSL distro on https://127.0.0.1:6443, 600 MB on disk.");
    expect(clusterHint(running)).toContain("Its disk is in D:\\k3s.");
  });
});
