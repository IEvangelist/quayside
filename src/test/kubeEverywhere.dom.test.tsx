// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { KubeClusterRuntime, KubeClusterStatus } from "../lib/api";
import type { ClusterPlan, SetupEvent, SetupRequest, VersionInfo } from "../lib/clusterSetup";
import type { ObjectDiff } from "../lib/helm";

let cluster: KubeClusterStatus;
const setup = vi.fn<(request: SetupRequest, jobId: string, onEvent: (e: SetupEvent) => void) => Promise<KubeClusterStatus>>();

vi.mock("../lib/kube", async (original) => ({
  ...(await original<typeof import("../lib/kube")>()),
  useKubeCluster: () => ({ data: cluster }),
  kubeApi: { select: vi.fn(async () => undefined) },
}));
vi.mock("../lib/activity", () => ({
  // Runs the job at once, as Activity would.
  useActivity: () => ({ runTask: (_engine: string, _title: string, start: (id: string, out: (l: string) => void) => Promise<void>) => void start("job-1", () => {}).catch(() => {}), notify: vi.fn() }),
}));
vi.mock("../lib/engine", () => ({ useActiveKind: () => "docker" }));

const VERSIONS: VersionInfo[] = [
  { version: "v1.37.4+k3s1", kubernetes: "1.37.4", status: "supported", endOfLife: "2027-10-28", released: "2026-08-26", default: true },
  { version: "v1.34.13+k3s1", kubernetes: "1.34.13", status: "endOfLife", endOfLife: "2026-10-27", released: "2025-08-27", default: false },
];

/** What the backend's plan says for a request: a port in use is a problem. */
function plan(r: SetupRequest): ClusterPlan {
  return {
    lines: [{ icon: "create", text: `Creates ${r.agents ? `1 server and ${r.agents} agents` : "1 server"} as containers on Docker Engine.` }],
    problems: r.ports.some((p) => p.host === 5432) ? ["Port 5432 is in use on this computer."] : [],
    steps: [
      { id: "tool", title: "Get k3d 5.9.0" },
      { id: "create", title: "Create 1 server on Docker Engine" },
    ],
    apiPort: 6443,
  };
}

vi.mock("../lib/clusterSetup", async (original) => {
  const real = await original<typeof import("../lib/clusterSetup")>();
  return {
    ...real,
    clusterApi: { ...real.clusterApi, plan: async (r: SetupRequest) => plan(r), setup: (...a: Parameters<typeof setup>) => setup(...a) },
    useClusterVersions: () => ({ data: VERSIONS }),
    useNewerReleases: () => ({ data: [] }),
  };
});

const { Sparkline } = await import("../components/Sparkline");
const { ObjectDiffs } = await import("../components/HelmDialogs");
const { ClusterSetupDialog } = await import("../components/KubeClusterSetup");
const { formatCpu } = await import("../lib/kubeMetrics");

afterEach(cleanup);

describe("Sparkline", () => {
  it("draws nothing to read until there are two readings", () => {
    const { container } = render(<Sparkline values={[5]} label="CPU of web" format={formatCpu} />);
    expect(container.querySelector("svg")).toBeNull();
    expect(screen.queryByRole("img")).toBeNull();
  });

  it("says in words what it draws", () => {
    render(<Sparkline values={[10, 40, 30]} label="CPU of web" format={formatCpu} />);
    expect(screen.getByRole("img", { name: "CPU of web: 10m at first, 30m now, highest 40m" })).toBeTruthy();
  });
});

describe("a Helm change's diff", () => {
  const object = (kind: string, name: string, change: ObjectDiff["change"]): ObjectDiff => {
    const lines: ObjectDiff["lines"] =
      change === "unchanged"
        ? []
        : [
            { kind: "remove", old: 3, new: null, text: "  image: redis:8.0.2" },
            { kind: "add", old: null, new: 3, text: "  image: redis:8.0.3" },
          ];
    return { kind, name, namespace: "shop", source: null, change, added: lines.filter((l) => l.kind === "add").length, removed: lines.filter((l) => l.kind === "remove").length, lines };
  };
  const objects = [object("ConfigMap", "a", "changed"), object("StatefulSet", "b", "changed"), object("NetworkPolicy", "c", "added"), object("Role", "d", "added"), object("Service", "e", "unchanged")];

  it("sums up the change, opens the first objects and folds unchanged ones away", () => {
    render(<ObjectDiffs objects={objects} label="What upgrading redis changes" />);
    expect(screen.getByRole("region", { name: "What upgrading redis changes" }).textContent).toContain("2 changed, 2 added, 1 unchanged");
    expect(screen.getByRole("figure", { name: "Change to configmap-a.yaml" })).toBeTruthy();
    expect(screen.getByRole("figure", { name: "Change to networkpolicy-c.yaml" })).toBeTruthy();
    expect(screen.getByText("1 object unchanged")).toBeTruthy();
    expect(screen.getAllByText("Changed")).toHaveLength(2);
  });

  it("draws a folded object's lines only once it's opened", () => {
    render(<ObjectDiffs objects={objects} label="What upgrading redis changes" />);
    expect(screen.queryByRole("figure", { name: "Change to role-d.yaml" })).toBeNull();
    const folded = screen.getByText("Role/d").closest("details")!;
    folded.open = true;
    fireEvent(folded, new Event("toggle"));
    expect(screen.getByRole("figure", { name: "Change to role-d.yaml" })).toBeTruthy();
  });
});

describe("setting up Quayside's cluster", () => {
  const k3d: KubeClusterRuntime = { support: "available", kind: "k3d", engine: "docker" };
  const wsl: KubeClusterRuntime = { support: "available", kind: "wsl", engine: null };
  const status = (over: Partial<KubeClusterStatus> = {}): KubeClusterStatus => ({
    support: "available",
    state: "notInstalled",
    kind: null,
    runtimes: [wsl, k3d],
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
    kubectl: "kubectl",
    kubectlDownloaded: false,
    kubectlVersion: "v1.37.4",
    error: null,
    ...over,
  } as KubeClusterStatus);

  function show() {
    render(
      <QueryClientProvider client={new QueryClient()}>
        <MemoryRouter>
          <ClusterSetupDialog onClose={() => {}} />
        </MemoryRouter>
      </QueryClientProvider>,
    );
  }

  it("says why a way of running it isn't available here", async () => {
    cluster = status({ runtimes: [wsl, { support: "unsupported", reason: "WSL Containers can't run the privileged containers k3s needs.", kind: "k3d", engine: "wslc" }] });
    show();
    expect((await screen.findByRole("radio", { name: /In a WSL distro of its own/ })).matches(":checked")).toBe(true);
    expect((screen.getByRole("radio", { name: /In containers on WSL Containers/ }) as HTMLInputElement).disabled).toBe(true);
    expect(screen.getByText("WSL Containers can't run the privileged containers k3s needs.")).toBeTruthy();
    expect(screen.getByRole("textbox", { name: "Disk folder" })).toBeTruthy();
  });

  it("holds Set Up back while the plan has a problem, and shows what would change", async () => {
    cluster = status();
    const user = userEvent.setup();
    show();
    await screen.findByText("Creates 1 server as containers on Docker Engine.");
    await user.click(screen.getByRole("button", { name: "Add Port" }));
    const port = screen.getByRole("textbox", { name: "Port 1 on this computer" });
    await user.clear(port);
    await user.type(port, "5432");
    expect(await screen.findByText("Port 5432 is in use on this computer.")).toBeTruthy();
    expect((screen.getByRole("button", { name: "Set Up" }) as HTMLButtonElement).disabled).toBe(true);
    await user.click(screen.getByRole("button", { name: "Remove port 1" }));
    await waitFor(() => expect((screen.getByRole("button", { name: "Set Up" }) as HTMLButtonElement).disabled).toBe(false));
  });

  it("sends what the form says, then shows each step and how the run ended", async () => {
    cluster = status();
    let finish: (s: KubeClusterStatus) => void = () => {};
    let emit: (e: SetupEvent) => void = () => {};
    setup.mockImplementation((_r, _id, onEvent) => {
      emit = onEvent;
      return new Promise((resolve) => (finish = resolve));
    });
    const user = userEvent.setup();
    show();
    await screen.findByText("Creates 1 server as containers on Docker Engine.");
    await user.click(screen.getByRole("radio", { name: "2" }));
    await screen.findByText("Creates 1 server and 2 agents as containers on Docker Engine.");
    await user.click(screen.getByRole("button", { name: "Set Up" }));
    expect(setup).toHaveBeenCalledWith(expect.objectContaining({ kind: "k3d", agents: 2, version: "v1.37.4+k3s1", metrics: true, addContext: true, ports: [] }), "job-1", expect.any(Function));

    act(() => {
      emit({ kind: "steps", steps: plan({ kind: "k3d", agents: 0, ports: [] } as unknown as SetupRequest).steps });
      emit({ kind: "step", id: "tool", status: "done", summary: "Verified against its pinned checksum", elapsedMs: 2_100 });
      emit({ kind: "step", id: "create", status: "running", summary: null, elapsedMs: null });
      emit({ kind: "log", line: "Creating node 'k3d-quayside-server-0'" });
    });
    expect(screen.getByRole("heading", { name: "Setting up Quayside's cluster" })).toBeTruthy();
    expect(screen.getByText("Verified against its pinned checksum")).toBeTruthy();
    expect(screen.getByText("Creating node 'k3d-quayside-server-0'")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Run in Background" })).toBeTruthy();

    cluster = status({ state: "running", kind: "k3d", engine: "docker", agents: 2, inKubeconfig: true });
    await act(async () => {
      emit({ kind: "step", id: "create", status: "done", summary: "1 server and 2 agents on Docker Engine", elapsedMs: 24_800 });
      finish(cluster);
    });
    expect(await screen.findByText("Quayside's cluster is running")).toBeTruthy();
    expect(screen.getByText("kubectl reaches it as quayside on https://127.0.0.1:6443.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Open Cluster Browser" })).toBeTruthy();
  });
});
