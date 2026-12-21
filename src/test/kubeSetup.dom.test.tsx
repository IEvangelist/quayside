// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { KubeClusterStatus, KubeStatus } from "../lib/api";

let cluster: KubeClusterStatus;
vi.mock("../lib/kube", async (original) => ({ ...(await original<typeof import("../lib/kube")>()), useKubeCluster: () => ({ data: cluster }) }));
vi.mock("../lib/activity", () => ({ useActivity: () => ({ runTask: vi.fn(), notify: vi.fn() }) }));
vi.mock("../lib/ui", () => ({ useUi: () => ({ confirm: vi.fn() }) }));
vi.mock("../lib/engine", () => ({ useActiveKind: () => "wslc" }));

const { KubeSetup } = await import("../components/KubeCluster");

afterEach(cleanup);

const base: KubeClusterStatus = {
  support: "available",
  state: "notInstalled",
  version: "v1.37.4+k3s1",
  location: null,
  defaultLocation: "C:\\data\\k3s",
  diskBytes: null,
  port: 6443,
  context: "quayside",
  inKubeconfig: false,
  addContext: true,
  startWithQuayside: false,
  kubectl: null,
  kubectlDownloaded: false,
  kubectlVersion: "v1.37.4",
  error: null,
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
  it("offers kubectl and Quayside's cluster on a fresh Windows PC", () => {
    show(nothing, base);
    expect(screen.getByRole("button", { name: "Get kubectl" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Set Up Cluster" })).toBeTruthy();
    expect(screen.getByText(/C:\\data\\k3s/)).toBeTruthy();
  });

  it("offers Start for a stopped cluster", () => {
    show({ ...nothing, kubectl: "kubectl" }, { ...base, state: "stopped", kubectl: "kubectl" });
    expect(screen.queryByRole("button", { name: "Get kubectl" })).toBeNull();
    expect(screen.getByRole("button", { name: "Start Cluster" })).toBeTruthy();
  });

  it("gives other platforms commands to copy instead", () => {
    show(nothing, { ...base, support: "unsupported", reason: "Windows only for now." });
    expect(screen.queryByRole("button", { name: "Set Up Cluster" })).toBeNull();
    expect(screen.getByText("kind create cluster")).toBeTruthy();
    expect(screen.getByText("minikube start")).toBeTruthy();
  });
});
