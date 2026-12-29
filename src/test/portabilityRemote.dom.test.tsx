// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AppModel, Container, EngineInfo } from "../lib/api";
import type { DuplicatePlan } from "../lib/containerOps";
import type { EnginePortability, PortabilityFinding, PortabilityReport } from "../lib/portability";
import type { RemoteView } from "../lib/remoteEngines";

const state = vi.hoisted(() => ({
  calls: [] as { cmd: string; args: Record<string, unknown> }[],
  answers: {} as Record<string, (args: Record<string, unknown>) => unknown>,
  info: null as unknown as EngineInfo,
  remotes: [] as unknown[],
  notify: vi.fn(),
  runTask: vi.fn(),
  confirm: vi.fn(),
  openAddRemote: vi.fn(),
}));

vi.mock("@tauri-apps/api/core", async (original) => ({
  ...(await original<typeof import("@tauri-apps/api/core")>()),
  Channel: class {
    onmessage: (message: unknown) => void = () => {};
  },
}));
vi.mock("../lib/api", async (original) => ({
  ...(await original<typeof import("../lib/api")>()),
  call: async (cmd: string, args: Record<string, unknown> = {}) => {
    state.calls.push({ cmd, args });
    return state.answers[cmd] ? state.answers[cmd](args) : null;
  },
}));
vi.mock("../lib/engine", () => ({
  useEngine: () => ({ engines: [], active: { kind: state.info.kind, generation: 1, remote: null }, activeInfo: state.info, remotes: state.remotes }),
  useActiveKind: () => state.info.kind,
}));
vi.mock("../lib/activity", async (original) => ({
  ...(await original<typeof import("../lib/activity")>()),
  useActivity: () => ({ notify: state.notify, runTask: state.runTask }),
}));
vi.mock("../lib/ui", () => ({ useUi: () => ({ confirm: state.confirm, setActivityOpen: vi.fn() }) }));
vi.mock("../lib/queries", () => ({ useContainers: () => ({ data: [] }), useImages: () => ({ data: [] }), useVolumes: () => ({ data: [] }) }));
vi.mock("../lib/remoteEngines", async (original) => ({
  ...(await original<typeof import("../lib/remoteEngines")>()),
  openAddRemote: (...args: unknown[]) => state.openAddRemote(...args),
}));

const { PortabilityPanel } = await import("../components/Portability");
const { default: ContainerPortability } = await import("../components/ContainerPortability");
const { default: ContainerOpsDialogs } = await import("../components/ContainerOpsDialogs");
const { closeContainerOp } = await import("../lib/containerOps");
const { useAskBeforeSwitch } = await import("../lib/portability");

const docker: EngineInfo = { kind: "docker", displayName: "Docker Engine", state: { kind: "ready", version: "28.5.1" }, executable: "docker", capabilities: [] };
const FILE = "C:\\Users\\dev\\src\\shop\\compose.yaml";
const BUILD_BOX = "3f9a0c1e";
const GPU_LAB = "b71d24a0";
const counts = (blockers: number, issues: number, unchecked: number, notes: number) => ({ blockers, issues, unchecked, notes });
const ready = (engine: EnginePortability["engine"], here = true): EnginePortability => ({ id: engine, engine, here, status: "ready", counts: counts(0, 0, 0, 0), findings: [] });

const LOCAL_BIND: PortabilityFinding = {
  key: "local-bind",
  verdict: "blocker",
  services: ["web"],
  title: "web mounts ./web/public from this computer",
  detail: "web mounts ./web/public. Files and folders on this computer don't reach build-box, so Quayside refuses to start it there.",
  fix: "Use a named volume, or a folder on build-box like /srv/app.",
};
const IMAGES: PortabilityFinding = {
  key: "image-platform",
  verdict: "unchecked",
  services: ["db"],
  title: "Whether db's image comes for arm64 isn't known",
  detail: "db runs postgres:17-alpine. build-box runs linux/arm64, and this computer amd64.",
  fix: "Check Images asks each registry which processors its image comes for.",
  images: ["postgres:17-alpine"],
};

const buildBox = (findings: PortabilityFinding[]): EnginePortability => ({
  id: `remote:${BUILD_BOX}`,
  engine: "docker",
  here: false,
  remote: { id: BUILD_BOX, name: "build-box", label: "dev@build-box", summary: "linux/arm64, cgroup v2" },
  status: findings.some((f) => f.verdict === "blocker") ? "blockers" : findings.length ? "unchecked" : "ready",
  counts: counts(findings.filter((f) => f.verdict === "blocker").length, 0, findings.filter((f) => f.verdict === "unchecked").length, 0),
  findings,
  caveat: "From build-box's docker info: linux/arm64, cgroup v2.",
});
const gpuLab: EnginePortability = {
  id: `remote:${GPU_LAB}`,
  engine: "podman",
  here: false,
  remote: { id: GPU_LAB, name: "gpu-lab", label: "ops@gpu-lab:2222" },
  status: "unchecked",
  counts: counts(0, 0, 1, 0),
  findings: [{ key: "limits", verdict: "unchecked", services: ["api"], title: "api has memory or CPU limits", detail: "Quayside hasn't read gpu-lab's details since it was added.", fix: "Test Connection reads whether gpu-lab applies them." }],
  caveat: "Quayside hasn't read gpu-lab's details since it was added, so what depends on its processor, limits or GPUs says Not checked. Test Connection reads them.",
};

function report(remoteFindings: PortabilityFinding[] = [LOCAL_BIND, IMAGES]): PortabilityReport {
  return {
    kind: "app",
    name: "shop",
    file: FILE,
    engines: [ready("wslc"), ready("docker"), ready("podman"), ready("apple", false), buildBox(remoteFindings), gpuLab],
    columns: ["wslc", "docker", "podman", "apple", `remote:${BUILD_BOX}`, `remote:${GPU_LAB}`],
    rows: [
      { key: "local-bind", setting: "A bind of a folder on this computer, like ./data", services: ["web"], verdicts: ["works", "works", "works", "works", remoteFindings.includes(LOCAL_BIND) ? "blocker" : "works", "blocker"] },
      { key: "limits", setting: "Memory and CPU limits", services: ["api"], verdicts: ["works", "works", "works", "works", "works", "unchecked"] },
    ],
    checked: 33,
    tookUs: 420,
  };
}

const view = (id: string, name: string, kind: "docker" | "podman"): RemoteView =>
  ({ id, name, kind, host: name, user: null, port: null, identity: { kind: "agent" }, socket: null, terminal: null, addedMs: 0, label: name, info: docker, latency: null, checkedMs: null }) as RemoteView;

function wrap(children: ReactNode, route = "/apps/shop?tab=portability", client = new QueryClient({ defaultOptions: { queries: { retry: false } } })) {
  return (
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={[route]}>{children}</MemoryRouter>
    </QueryClientProvider>
  );
}

beforeEach(() => {
  state.calls.length = 0;
  state.answers = { app_portability: () => report() };
  state.info = docker;
  state.remotes = [view(BUILD_BOX, "build-box", "docker"), view(GPU_LAB, "gpu-lab", "podman")];
  for (const fn of [state.notify, state.runTask, state.confirm, state.openAddRemote]) fn.mockReset();
});

afterEach(() => {
  act(() => closeContainerOp());
  cleanup();
});
Element.prototype.scrollIntoView = vi.fn();

describe("a remote engine's column", () => {
  it("comes after this computer's engines, by the remote engine's name and host", async () => {
    render(wrap(<PortabilityPanel name="shop" file={FILE} />, `/apps/shop?tab=portability&engine=remote:${BUILD_BOX}`));
    await screen.findByRole("heading", { name: "shop on build-box" });
    const card = screen.getByRole("radio", { name: /build-box/ });
    expect(within(card).getByText("Remote")).toBeTruthy();
    expect(within(card).getByText("dev@build-box")).toBeTruthy();
    expect(screen.getByText("web mounts ./web/public from this computer")).toBeTruthy();
    expect(screen.getByText("From build-box's docker info: linux/arm64, cgroup v2.")).toBeTruthy();
    const header = within(screen.getByRole("table")).getAllByRole("columnheader");
    expect(header.map((h) => h.textContent)).toEqual(["Setting", "WSL Containers", "Docker", "Podman", "Apple", "build-boxRemote", "gpu-labRemote"]);
    expect(header[5].getAttribute("title")).toBe("build-box, Docker Engine on dev@build-box");
    const bind = within(screen.getByRole("table")).getAllByRole("row")[1];
    expect(within(bind).getAllByRole("cell").map((c) => c.textContent)).toEqual(["Works", "Works", "Works", "Works", "Blocker", "Blocker"]);
  });

  it("offers Test Connection for a host Quayside hasn't read, which opens the engine's dialog already testing", async () => {
    render(wrap(<PortabilityPanel name="shop" file={FILE} />, `/apps/shop?tab=portability&engine=remote:${GPU_LAB}`));
    await screen.findByRole("heading", { name: "shop on gpu-lab" });
    expect(screen.getByText(/Quayside hasn't read gpu-lab's details since it was added, so what depends on/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Test Connection…" }));
    expect(state.openAddRemote).toHaveBeenCalledWith(expect.objectContaining({ id: GPU_LAB, name: "gpu-lab" }), { test: true });
    // A host it has read needs no test.
    fireEvent.click(screen.getByRole("radio", { name: /build-box/ }));
    expect(screen.queryByRole("button", { name: "Test Connection…" })).toBeNull();
  });

  it("asks the registries with Check Images, then checks the app again", async () => {
    state.answers.portability_image_platforms = () => [{ image: "postgres:17-alpine", platforms: ["linux/amd64", "linux/arm64/v8"] }];
    render(wrap(<PortabilityPanel name="shop" file={FILE} />, `/apps/shop?tab=portability&engine=remote:${BUILD_BOX}`));
    await screen.findByRole("heading", { name: "shop on build-box" });
    expect(state.calls.filter((c) => c.cmd === "app_portability")).toHaveLength(1);
    state.answers.app_portability = () => report([LOCAL_BIND]);
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Check Images" })));
    expect(state.calls).toContainEqual({ cmd: "portability_image_platforms", args: { images: ["postgres:17-alpine"] } });
    await waitFor(() => expect(state.calls.filter((c) => c.cmd === "app_portability")).toHaveLength(2));
    await waitFor(() => expect(screen.queryByText("Whether db's image comes for arm64 isn't known")).toBeNull());
    expect(state.notify).not.toHaveBeenCalled();
  });

  it("says which images it couldn't read", async () => {
    state.answers.portability_image_platforms = () => [{ image: "postgres:17-alpine", platforms: [], error: "The registry didn't answer." }];
    render(wrap(<PortabilityPanel name="shop" file={FILE} />, `/apps/shop?tab=portability&engine=remote:${BUILD_BOX}`));
    await act(async () => fireEvent.click(await screen.findByRole("button", { name: "Check Images" })));
    await waitFor(() =>
      expect(state.notify).toHaveBeenCalledWith({ tone: "warn", title: "Couldn't read 1 image's platforms", description: "postgres:17-alpine: The registry didn't answer." }, "failure"),
    );
  });
});

describe("switching to a remote engine", () => {
  function Guard({ onReady }: { onReady: (ask: ReturnType<typeof useAskBeforeSwitch>) => void }) {
    onReady(useAskBeforeSwitch());
    return null;
  }

  async function guard(apps: Partial<AppModel>[]) {
    const client = new QueryClient();
    client.setQueryData(["docker", "apps"], apps);
    let ask: ReturnType<typeof useAskBeforeSwitch> = async () => false;
    render(wrap(<Guard onReady={(a) => (ask = a)} />, "/", client));
    return ask;
  }

  it("asks first when an app binds a folder on this computer, and names the folder", async () => {
    const ask = await guard([{ name: "shop", file: FILE, missing: false }]);
    state.confirm.mockResolvedValueOnce(false);
    expect(await ask({ remote: BUILD_BOX, name: "build-box" })).toBe(false);
    const asked = state.confirm.mock.calls[0][0] as { title: string; confirmLabel: string; body: ReactNode };
    expect(asked).toMatchObject({ title: "Switch to build-box?", confirmLabel: "Switch Anyway" });
    render(<>{asked.body}</>);
    expect(screen.getByText(/shop won't start on build-box as it's written/)).toBeTruthy();
    expect(screen.getByText("shop: web mounts ./web/public from this computer")).toBeTruthy();
    expect(screen.getByText(/Use a named volume, or a folder on build-box/)).toBeTruthy();
  });

  it("switches at once when nothing stops the apps there", async () => {
    state.answers.app_portability = () => report([IMAGES]);
    const ask = await guard([{ name: "shop", file: FILE, missing: false }]);
    expect(await ask({ remote: BUILD_BOX, name: "build-box" })).toBe(true);
    expect(state.confirm).not.toHaveBeenCalled();
  });
});

describe("a container's Portability tab", () => {
  const web: Container = {
    id: "web-id",
    name: "web",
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
  };
  const CONTAINER: PortabilityReport = {
    kind: "container",
    name: "web",
    engines: [
      {
        id: "docker",
        engine: "docker",
        here: true,
        status: "ready",
        counts: counts(0, 0, 0, 1),
        findings: [
          {
            key: "port-default",
            verdict: "note",
            services: ["web"],
            title: "web publishes ports without an address",
            detail: "web publishes 8080. Docker Engine opens the port on every address it has (0.0.0.0).",
            fix: "Publish port 8080 on 127.0.0.1, so it opens on this computer only, on every engine.",
            duplicate: ["loopback"],
          },
        ],
      },
      ready("podman"),
    ],
    columns: ["docker", "podman"],
    rows: [{ key: "port-default", setting: "ports without an address", services: ["web"], verdicts: ["note", "works"] }],
    checked: 33,
    tookUs: 90,
  };
  const plan: DuplicatePlan = {
    source: "web",
    image: "nginx:1.29",
    name: "web-copy",
    running: true,
    app: null,
    ports: [{ containerPort: 80, protocol: "tcp", hostIp: null, hostPort: 8080, suggested: 8081 }],
    mounts: [],
    networks: [],
    kept: [{ key: "image", value: "nginx:1.29" }],
    leftOut: [],
  };

  /** Runs the work a runTask call started, as Activity would, and returns the command it sent. */
  async function sent() {
    const start = state.runTask.mock.calls[0][2] as (id: string, onOutput: (line: string) => void, onTransfer: (t: unknown) => void) => Promise<unknown>;
    await start("job-1", () => {}, () => {});
    return state.calls.at(-1)!;
  }

  beforeEach(() => {
    state.answers.container_portability = () => CONTAINER;
    state.answers.container_duplicate_plan = () => plan;
  });

  it("checks the container from its inspect when the tab opens, against every engine", async () => {
    render(wrap(<ContainerPortability container={web} />, "/containers/web?tab=portability"));
    await screen.findByRole("heading", { name: "web on Docker Engine" });
    expect(state.calls.filter((c) => c.cmd === "container_portability")).toEqual([{ cmd: "container_portability", args: { engine: "docker", id: "web-id", detected: [] } }]);
    expect(screen.getByText(/Quayside read how web was made and checked the 33 settings/)).toBeTruthy();
    fireEvent.click(screen.getByRole("radio", { name: /Podman/ }));
    expect(screen.getByText("Podman runs web as it is.")).toBeTruthy();
  });

  it("fixes a finding with Duplicate with This Changed, which fills in the change and can leave it out", async () => {
    const user = userEvent.setup();
    render(
      wrap(
        <>
          <ContainerPortability container={web} />
          <ContainerOpsDialogs />
        </>,
        "/containers/web?tab=portability",
      ),
    );
    await user.click(await screen.findByRole("button", { name: "Duplicate with This Changed…" }));
    const changed = await screen.findByRole("group", { name: "Changed for Docker Engine" });
    const loopback = within(changed).getByRole("checkbox", { name: "Publish its ports on 127.0.0.1 only" });
    expect((loopback as HTMLInputElement).checked).toBe(true);
    expect(screen.getByText("127.0.0.1:")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Duplicate" }));
    expect((await sent()).args.request).toMatchObject({ name: "web-copy", changes: { loopback: true, drop: [], restart: null } });

    // Cleared, the copy is the original's.
    state.runTask.mockReset();
    await user.click(await screen.findByRole("button", { name: "Duplicate with This Changed…" }));
    await user.click(within(await screen.findByRole("group", { name: "Changed for Docker Engine" })).getByRole("checkbox", { name: "Publish its ports on 127.0.0.1 only" }));
    expect(screen.queryByText("127.0.0.1:")).toBeNull();
    await user.click(screen.getByRole("button", { name: "Duplicate" }));
    expect((await sent()).args.request).not.toHaveProperty("changes");
  });

  it("leaves Duplicate out on an engine that can't copy a container", async () => {
    state.info = { ...docker, capabilities: [{ feature: "containers.duplicate", support: "unsupported", reason: "Not here." }] };
    render(wrap(<ContainerPortability container={web} />, "/containers/web?tab=portability"));
    await screen.findByText("web publishes ports without an address");
    expect(screen.queryByRole("button", { name: "Duplicate with This Changed…" })).toBeNull();
  });

  it("says why it couldn't check, and tries again", async () => {
    state.answers.container_portability = () => Promise.reject({ code: "notFound", message: "No such container: web-id", detail: null });
    render(wrap(<ContainerPortability container={web} />, "/containers/web?tab=portability"));
    expect(await screen.findByText("Couldn't check web")).toBeTruthy();
    state.answers.container_portability = () => CONTAINER;
    fireEvent.click(screen.getByRole("button", { name: "Try Again" }));
    await screen.findByRole("heading", { name: "web on Docker Engine" });
  });
});
