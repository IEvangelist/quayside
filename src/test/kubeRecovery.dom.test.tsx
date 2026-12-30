// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers, type Handler } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import { sender } from "../../demo/fixtures/plumbing";
import type { EngineErrorPayload, KubeClusterStatus, KubeStatus } from "../lib/api";
import type { SetupEvent } from "../lib/clusterSetup";

const confirm = vi.fn(async (_options: { title: string; body: unknown; confirmLabel: string }) => true);
vi.mock("../lib/ui", () => ({ useUi: () => ({ confirm }) }));
vi.mock("../lib/activity", () => ({
  // Runs the job at once, as Activity would.
  useActivity: () => ({ runTask: (_engine: string, _title: string, start: (id: string, out: (l: string) => void) => Promise<void>) => void start("job-1", () => {}).catch(() => {}), notify: vi.fn() }),
}));
vi.mock("../lib/engine", () => ({ useActiveKind: () => "docker" }));

const { KubeUnreachable } = await import("../components/KubeUnreachable");
const { clusterRuns } = await import("../lib/clusterSetup");

beforeAll(() => {
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  Element.prototype.scrollIntoView = () => {};
  installMocks();
});

const original = { ...handlers };
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  confirm.mockClear();
  clusterRuns.dismiss("recover");
  Object.assign(handlers, original);
});

function answer(command: string, handler: Handler) {
  const spy = vi.fn(handler);
  handlers[command] = spy;
  return spy;
}

const refusedHere: EngineErrorPayload = {
  code: "unreachable",
  message: "Nothing answers at 127.0.0.1:6443. The cluster may be stopped, or this context points at an old address.",
  detail: "Unable to connect to the server: dial tcp 127.0.0.1:6443: connectex: No connection could be made because the target machine actively refused it.",
  reach: { kind: "refused", address: "127.0.0.1:6443", host: null },
};

const kubeStatus = (context: string): KubeStatus => ({
  kubectl: "kubectl",
  version: "v1.37.4",
  contexts: [
    { name: "kind-quayside", cluster: "kind-quayside", server: "https://127.0.0.1:43521", namespace: null },
    { name: "prod-admin", cluster: "prod", server: "https://prod.k8s.example.com", namespace: "payments" },
    { name: "quayside", cluster: "quayside", server: "https://127.0.0.1:6443", namespace: null },
  ],
  current: context,
  context,
  namespace: null,
  problem: null,
});

const stopped: KubeClusterStatus = {
  support: "available",
  state: "stopped",
  kind: "wsl",
  runtimes: [{ support: "available", kind: "wsl", engine: null }],
  version: "v1.37.4+k3s1",
  versionStatus: "supported",
  upgrades: [],
  metrics: false,
  engine: null,
  agents: 0,
  ports: [],
  location: "D:\\Quayside\\kubernetes",
  defaultLocation: "C:\\data\\k3s",
  diskBytes: null,
  port: 6443,
  context: "quayside",
  inKubeconfig: true,
  addContext: true,
  startWithQuayside: false,
  startOnOpen: false,
  kubectl: "kubectl",
  kubectlDownloaded: false,
  kubectlVersion: "v1.37.4",
  error: null,
  damage: null,
};
const inContainers: Pick<KubeClusterStatus, "kind" | "engine" | "location"> = { kind: "k3d", engine: "docker", location: null };

/** A recovery that reports its steps at once, then ends as `end` says. */
function quickRecovery(end: () => KubeClusterStatus | EngineErrorPayload) {
  return (a: Record<string, unknown>) => {
    const send = sender<SetupEvent>(a.onEvent);
    send({ kind: "steps", steps: [{ id: "start", title: "Start k3s in the quayside-k3s WSL distro" }] });
    send({ kind: "step", id: "start", status: "running", summary: null, elapsedMs: null });
    const out = end();
    if ("code" in out) {
      send({ kind: "step", id: "start", status: "failed", summary: out.message, elapsedMs: 900 });
      return Promise.reject(out);
    }
    send({ kind: "step", id: "start", status: "done", summary: "Ready on https://127.0.0.1:6443", elapsedMs: 18_600 });
    return Promise.resolve(out);
  };
}

function show(context: string, error: unknown, cluster: KubeClusterStatus = stopped) {
  answer("kube_status", () => kubeStatus(context));
  const status = answer("kube_cluster_status", () => cluster);
  const onRetry = vi.fn();
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <MemoryRouter>
        <KubeUnreachable context={context} error={error} onRetry={onRetry} retrying={false} />
      </MemoryRouter>
    </QueryClientProvider>,
  );
  return { status, onRetry };
}

describe("Quayside's cluster when kubectl can't reach it", () => {
  it("says it's stopped, offers Start Cluster with the setting under it, and keeps kubectl's words under Details", async () => {
    const { status } = show("quayside", refusedHere);
    expect(await screen.findByRole("heading", { name: "Quayside's cluster is stopped" })).toBeTruthy();
    expect(screen.getByText("Start Cluster starts k3s in its WSL distro, and this page loads when its API server answers.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Start Cluster" })).toBeTruthy();
    expect(screen.getByRole("checkbox", { name: "Start it when I open Kubernetes" })).toHaveProperty("checked", false);
    expect(screen.getByText("Details")).toBeTruthy();
    expect(screen.getByText(/actively refused it/)).toBeTruthy();
    expect(status).toHaveBeenCalledTimes(1);
  });

  it("asks for the cluster's status once and polls nothing while it waits", async () => {
    const { status } = show("quayside", refusedHere);
    await screen.findByRole("heading", { name: "Quayside's cluster is stopped" });
    vi.useFakeTimers();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(5 * 60_000);
    });
    expect(status).toHaveBeenCalledTimes(1);
  });

  it("starts it with each step shown, then says it's running", async () => {
    const recover = answer("kube_cluster_recover", quickRecovery(() => ({ ...stopped, state: "running" })));
    show("quayside", refusedHere);
    await userEvent.click(await screen.findByRole("button", { name: "Start Cluster" }));
    expect(recover.mock.calls[0][0]).toMatchObject({ recovery: "start" });
    expect(await screen.findByRole("list", { name: "Start Quayside's cluster" })).toBeTruthy();
    expect(screen.getByText("Start k3s in the quayside-k3s WSL distro")).toBeTruthy();
    expect(await screen.findByText("Ready on https://127.0.0.1:6443")).toBeTruthy();
    expect(screen.getAllByText("Quayside's cluster is running").length).toBeGreaterThan(0);
  });

  it("says why a start failed and offers to try again", async () => {
    answer("kube_cluster_recover", quickRecovery(() => ({ code: "command", message: "k3s stopped while starting (exit status: 1).", detail: "bind: address already in use" })));
    show("quayside", refusedHere);
    await userEvent.click(await screen.findByRole("button", { name: "Start Cluster" }));
    expect(await screen.findByRole("heading", { name: "Quayside's cluster didn't start" })).toBeTruthy();
    expect(screen.getByRole("alert").textContent).toContain("bind: address already in use");
    expect(screen.getByRole("button", { name: "Try Again" })).toBeTruthy();
  });

  it("offers to start again after a start is cancelled", async () => {
    const recover = answer("kube_cluster_recover", quickRecovery(() => ({ code: "cancelled", message: "Cancelled", detail: null })));
    show("quayside", refusedHere);
    await userEvent.click(await screen.findByRole("button", { name: "Start Cluster" }));
    expect(await screen.findByRole("heading", { name: "Quayside's cluster didn't start" })).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Try Again" }));
    await waitFor(() => expect(recover).toHaveBeenCalledTimes(2));
  });

  it("starts it on its own when it's set to start as Kubernetes opens", async () => {
    const recover = answer("kube_cluster_recover", quickRecovery(() => ({ ...stopped, state: "running" })));
    show("quayside", refusedHere, { ...stopped, startOnOpen: true });
    await waitFor(() => expect(recover).toHaveBeenCalledTimes(1));
  });

  it("saves the setting when its box is ticked, without starting the cluster there and then", async () => {
    const set = answer("kube_cluster_set", (a) => ({ ...stopped, startOnOpen: !!a.startOnOpen }));
    const recover = answer("kube_cluster_recover", quickRecovery(() => ({ ...stopped, state: "running" })));
    show("quayside", refusedHere);
    await userEvent.click(await screen.findByRole("checkbox", { name: "Start it when I open Kubernetes" }));
    expect(set.mock.calls[0][0]).toMatchObject({ startOnOpen: true });
    await waitFor(() => expect(screen.getByRole("checkbox", { name: "Start it when I open Kubernetes" })).toHaveProperty("checked", true));
    expect(recover).not.toHaveBeenCalled();
  });

  it("offers Repair for a cluster in containers whose network was removed", async () => {
    const recover = answer("kube_cluster_recover", quickRecovery(() => ({ ...stopped, ...inContainers, state: "running" })));
    show("quayside", refusedHere, { ...stopped, ...inContainers, damage: { kind: "network", network: "k3d-quayside" } });
    expect(await screen.findByRole("heading", { name: "Its network was removed, so it can't start" })).toBeTruthy();
    expect(screen.getByText(/a network named k3d-quayside/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Start Cluster" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Repair" }));
    expect(recover.mock.calls[0][0]).toMatchObject({ recovery: "start" });
  });

  it("names what's gone and confirms what's lost before Reset Cluster makes it again, empty", async () => {
    const recover = answer("kube_cluster_recover", quickRecovery(() => ({ ...stopped, ...inContainers, state: "running" })));
    show("quayside", refusedHere, {
      ...stopped,
      ...inContainers,
      state: "failed",
      agents: 1,
      damage: { kind: "parts", containers: ["k3d-quayside-server-0"], volumes: ["k3d-quayside-server-0-data"] },
    });
    expect(await screen.findByRole("heading", { name: "Part of Quayside's cluster is gone, so it can't start" })).toBeTruthy();
    const gone = within(screen.getByRole("list", { name: "What's gone" }));
    expect(gone.getByText("k3d-quayside-server-0")).toBeTruthy();
    expect(gone.getByText("k3d-quayside-server-0-data")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Reset Cluster…" }));
    expect(confirm).toHaveBeenCalledTimes(1);
    const asked = confirm.mock.calls[0][0];
    expect([asked.title, asked.confirmLabel]).toEqual(["Make Quayside's cluster again, empty?", "Reset Cluster"]);
    render(<>{asked.body as never}</>);
    expect(screen.getByText(/What the cluster stored is lost/)).toBeTruthy();
    expect(screen.getByText("k3d-quayside-server-0, k3d-quayside-server-0-data")).toBeTruthy();
    expect(screen.getByText("Quayside deletes what's left of it on Docker Engine, then makes 1 server and 1 agent again on k3s v1.37.4+k3s1.")).toBeTruthy();
    await waitFor(() => expect(recover.mock.calls[0][0]).toMatchObject({ recovery: "reset" }));
  });

  it("offers Set Up Again when its WSL distro was unregistered", async () => {
    show("quayside", refusedHere, { ...stopped, state: "notInstalled", kind: null, damage: { kind: "unregistered", distro: "quayside-k3s" } });
    expect(await screen.findByRole("heading", { name: "Quayside's cluster was removed from WSL" })).toBeTruthy();
    expect(screen.getByText(/Its distro, quayside-k3s, isn't registered in WSL anymore/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Set Up Again…" })).toBeTruthy();
  });
});

describe("a cluster Quayside didn't make", () => {
  const refused: EngineErrorPayload = {
    code: "unreachable",
    message: "Nothing answers at 127.0.0.1:43521.",
    detail: "Unable to connect to the server: dial tcp 127.0.0.1:43521: connectex: No connection could be made because the target machine actively refused it.",
    reach: { kind: "refused", address: "127.0.0.1:43521", host: null },
  };

  it("says what refused means, with Try Again and Switch Context, and never asks about Quayside's cluster", async () => {
    const { status, onRetry } = show("kind-quayside", refused);
    expect(await screen.findByRole("heading", { name: "Nothing answers at 127.0.0.1:43521" })).toBeTruthy();
    expect(screen.getByText("The cluster may be stopped, or this context points at an old address.")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Try Again" }));
    expect(onRetry).toHaveBeenCalledTimes(1);
    const select = answer("kube_select", () => null);
    await userEvent.click(await screen.findByRole("button", { name: "Switch Context" }));
    expect(screen.getAllByRole("menuitem").map((m) => m.textContent)).toEqual(["prod-adminhttps://prod.k8s.example.com", "quaysidehttps://127.0.0.1:6443"]);
    await userEvent.click(screen.getByRole("menuitem", { name: /prod-admin/ }));
    await waitFor(() => expect(select).toHaveBeenCalledWith({ context: "prod-admin", namespace: "payments" }));
    expect(status).not.toHaveBeenCalled();
  });

  it("names where it points when kubectl's error doesn't", async () => {
    show("prod-admin", { code: "unreachable", message: "", detail: "x509: certificate signed by unknown authority", reach: { kind: "certificate", address: null, host: null } });
    expect(await screen.findByRole("heading", { name: "prod.k8s.example.com:443 has a certificate this context doesn't trust" })).toBeTruthy();
  });

  it("keeps kubectl's words when it can't tell what they mean", async () => {
    show("prod-admin", { code: "command", message: "Context \"prod-admin\" does not exist", detail: null });
    expect(await screen.findByRole("heading", { name: "kubectl couldn't read this cluster" })).toBeTruthy();
    expect(screen.getByText('Context "prod-admin" does not exist')).toBeTruthy();
  });
});
