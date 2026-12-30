// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter, useLocation } from "react-router";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Container, EngineErrorPayload, EngineInfo } from "../lib/api";
import type { DuplicatePlan } from "../lib/containerOps";

const state = vi.hoisted(() => ({
  calls: [] as { cmd: string; args: Record<string, unknown> }[],
  answers: {} as Record<string, (args: Record<string, unknown>) => unknown>,
  engine: null as unknown as EngineInfo,
  containers: [] as Container[],
  images: [] as { repository: string | null; tag: string | null }[],
  volumes: [] as { name: string }[],
  runTask: vi.fn(),
  notify: vi.fn(),
  setActivityOpen: vi.fn(),
  save: vi.fn(),
}));

vi.mock("@tauri-apps/api/core", async (original) => ({
  ...(await original<typeof import("@tauri-apps/api/core")>()),
  Channel: class {
    onmessage: (message: unknown) => void = () => {};
  },
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ save: (options: unknown) => state.save(options), open: vi.fn() }));
vi.mock("../lib/api", async (original) => ({
  ...(await original<typeof import("../lib/api")>()),
  call: async (cmd: string, args: Record<string, unknown> = {}) => {
    state.calls.push({ cmd, args });
    return state.answers[cmd] ? state.answers[cmd](args) : null;
  },
}));
vi.mock("../lib/engine", () => ({ useEngine: () => ({ active: { kind: state.engine.kind }, activeInfo: state.engine }) }));
vi.mock("../lib/activity", async (original) => ({
  ...(await original<typeof import("../lib/activity")>()),
  useActivity: () => ({ runTask: state.runTask, notify: state.notify }),
}));
vi.mock("../lib/ui", () => ({ useUi: () => ({ setActivityOpen: state.setActivityOpen }) }));
vi.mock("../lib/queries", () => ({
  useContainers: () => ({ data: state.containers }),
  useImages: () => ({ data: state.images }),
  useVolumes: () => ({ data: state.volumes }),
}));

const { default: ContainerOpsDialogs } = await import("../components/ContainerOpsDialogs");
const { ContainerOpsHost, containerOpsMenu } = await import("../components/ContainerOps");
const { TransferTrack } = await import("../components/ActivityPanel");
const { closeContainerOp, openContainerOp } = await import("../lib/containerOps");

const docker: EngineInfo = { kind: "docker", displayName: "Docker Engine", state: { kind: "ready", version: "28.5.1" }, executable: "docker", capabilities: [] };
const apple: EngineInfo = {
  kind: "apple",
  displayName: "Apple Containers",
  state: { kind: "ready", version: "1.8.0" },
  executable: "container",
  capabilities: [
    { feature: "containers.rename", support: "unsupported", reason: "Apple containers use their name as their ID, so it can't change." },
    { feature: "containers.commitDetails", support: "unsupported", reason: "Apple containers keep no message or author with a committed image." },
  ],
};

const container = (name: string, more: Partial<Container> = {}): Container => ({
  id: `${name}-id`,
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
  ...more,
});

const web = container("web");

const plan: DuplicatePlan = {
  source: "web",
  image: "nginx:1.29",
  name: "web-copy",
  running: true,
  app: null,
  ports: [{ containerPort: 80, protocol: "tcp", hostIp: "127.0.0.1", hostPort: 8080, suggested: 8081 }],
  mounts: [
    { kind: "volume", source: "web-data", target: "/data", readOnly: false, newName: "web-copy-data" },
    { kind: "tmpfs", source: "", target: "/scratch", readOnly: false, newName: null },
  ],
  networks: [],
  kept: [
    { key: "image", value: "nginx:1.29" },
    { key: "env", value: "2" },
  ],
  leftOut: ["Network aliases (www): those names stay with web, so traffic for them doesn't reach the copy."],
};

function Where() {
  return <output data-testid="where">{useLocation().pathname}</output>;
}

function show(ui: ReactNode, at = "/containers") {
  return render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <MemoryRouter initialEntries={[at]}>
        {ui}
        <Where />
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

/** Runs the work a runTask call started, as Activity would, and returns the command it sent. */
async function runStarted(index = 0) {
  const start = state.runTask.mock.calls[index][2] as (id: string, onOutput: (line: string) => void, onTransfer: (t: unknown) => void) => Promise<unknown>;
  await start("job-1", () => {}, () => {});
  return state.calls.at(-1)!;
}

beforeEach(() => {
  state.calls.length = 0;
  state.answers = {};
  state.engine = docker;
  state.containers = [web, container("api")];
  state.images = [];
  state.volumes = [{ name: "web-data" }];
  for (const fn of [state.runTask, state.notify, state.setActivityOpen, state.save]) fn.mockReset();
});

afterEach(() => {
  act(() => closeContainerOp());
  cleanup();
});

describe("Rename", () => {
  it("refuses a name in use, then renames and keeps a page opened by name on the container", async () => {
    const user = userEvent.setup();
    show(<ContainerOpsDialogs />, "/containers/web");
    act(() => openContainerOp("rename", web));
    const field = await screen.findByRole("textbox", { name: "New name" });
    expect(field).toHaveProperty("value", "web");

    await user.clear(field);
    await user.type(field, "api");
    await user.click(screen.getByRole("button", { name: "Rename" }));
    expect(await screen.findByText("A container named api already exists.")).toBeTruthy();
    expect(state.calls.filter((c) => c.cmd === "container_rename")).toEqual([]);

    await user.clear(field);
    await user.type(field, "web-old");
    await user.click(screen.getByRole("button", { name: "Rename" }));
    await waitFor(() => expect(state.calls).toContainEqual({ cmd: "container_rename", args: { engine: "docker", id: "web-id", name: "web-old" } }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(state.notify).toHaveBeenCalledWith({ tone: "ok", title: "Renamed web to web-old" }, "success");
    expect(screen.getByTestId("where").textContent).toBe("/containers/web-id");
  });

  it("keeps the dialog open with the engine's reason when it refuses", async () => {
    const user = userEvent.setup();
    state.answers.container_rename = () => Promise.reject({ code: "command", message: "Conflict. The name is in use.", detail: null } satisfies EngineErrorPayload);
    show(<ContainerOpsDialogs />);
    act(() => openContainerOp("rename", web));
    const field = await screen.findByRole("textbox", { name: "New name" });
    await user.clear(field);
    await user.type(field, "web-2");
    await user.click(screen.getByRole("button", { name: "Rename" }));
    expect(await screen.findByText("Conflict. The name is in use.")).toBeTruthy();
    expect(screen.getByRole("dialog", { name: "Rename web" })).toBeTruthy();
  });

  it("says an app's container comes back under its old name", async () => {
    show(<ContainerOpsDialogs />);
    act(() => openContainerOp("rename", container("shop-web-1", { composeProject: "shop", composeService: "web" })));
    expect(await screen.findByText("shop finds it by name, so starting shop again makes another shop-web-1.")).toBeTruthy();
  });
});

describe("Duplicate", () => {
  it("shows the plan, catches a port the original uses, and sends the copy's ports and volumes", async () => {
    const user = userEvent.setup();
    state.answers.container_duplicate_plan = () => plan;
    show(<ContainerOpsDialogs />);
    act(() => openContainerOp("duplicate", web));

    expect((await screen.findByRole("textbox", { name: "Name" })).getAttribute("value") ?? "").toBe("web-copy");
    expect(state.calls).toContainEqual({ cmd: "container_duplicate_plan", args: { engine: "docker", id: "web-id" } });
    const port = screen.getByRole("textbox", { name: "Host port for 80/tcp" }) as HTMLInputElement;
    expect(port.value).toBe("8081");
    expect(screen.getByText("127.0.0.1:")).toBeTruthy();
    expect(screen.getByText("Memory, starts empty")).toBeTruthy();
    expect(screen.getByText("Both containers write to it. For a database, choose Copy or Empty.")).toBeTruthy();
    expect(within(screen.getByRole("region", { name: "Comes along" })).getByText("2 variables")).toBeTruthy();
    expect(screen.getByText(/Network aliases \(www\)/)).toBeTruthy();

    await user.clear(port);
    await user.type(port, "8080");
    expect(await screen.findByText("web uses 8080. Choose another.")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Duplicate" }));
    expect(state.runTask).not.toHaveBeenCalled();

    await user.clear(port);
    await user.type(port, "8090");
    await user.click(within(screen.getByRole("radiogroup", { name: "How web-copy gets web-data" })).getByRole("radio", { name: "Copy" }));
    expect((screen.getByRole("textbox", { name: "New volume, a copy of web-data" }) as HTMLInputElement).value).toBe("web-copy-data");
    await user.click(screen.getByRole("checkbox", { name: /Start it after creating it/ }));
    await user.click(screen.getByRole("button", { name: "Duplicate" }));

    expect(state.runTask).toHaveBeenCalledWith("docker", "Duplicate web", expect.any(Function), {
      title: "Duplicated web as web-copy",
      action: { label: "View Container", href: "/containers/web-copy" },
      invalidate: ["containers", "volumes"],
    });
    expect(screen.queryByRole("dialog")).toBeNull();
    const sent = await runStarted();
    expect(sent).toMatchObject({
      cmd: "container_duplicate",
      args: { engine: "docker", id: "web-id", jobId: "job-1", request: { name: "web-copy", ports: [{ containerPort: 80, protocol: "tcp", hostPort: 8090 }], volumes: [{ target: "/data", mode: "copy", name: "web-copy-data" }], start: false } },
    });
  });

  it("says why it can't copy a container, and offers nothing to submit", async () => {
    state.answers.container_duplicate_plan = () =>
      Promise.reject({ code: "unsupported", message: "This container is a sandbox. Quayside keeps a sandbox to what you reviewed, so it doesn't copy one.", detail: null } satisfies EngineErrorPayload);
    show(<ContainerOpsDialogs />);
    act(() => openContainerOp("duplicate", web));
    expect(await screen.findByText(/This container is a sandbox/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Duplicate" }).hasAttribute("disabled") || screen.getByRole("button", { name: "Duplicate" }).getAttribute("aria-disabled") === "true").toBe(true);
  });
});

describe("Commit", () => {
  it("names the image, warns when the name moves, and pauses a running container by default", async () => {
    const user = userEvent.setup();
    state.images = [{ repository: "web", tag: "snapshot" }];
    show(<ContainerOpsDialogs />);
    act(() => openContainerOp("commit", web));
    expect(((await screen.findByRole("textbox", { name: "Image name" })) as HTMLInputElement).value).toBe("web:snapshot");
    expect(screen.getByText(/An image already has this name/)).toBeTruthy();
    expect((screen.getByRole("checkbox", { name: /Pause web while saving/ }) as HTMLInputElement).checked).toBe(true);

    await user.type(screen.getByRole("textbox", { name: "Message" }), "Added curl");
    await user.click(screen.getByRole("button", { name: "Commit" }));
    expect(state.runTask).toHaveBeenCalledWith("docker", "Commit web to web:snapshot", expect.any(Function), {
      title: "Committed web to web:snapshot",
      action: { label: "View Image", href: "/images/web%3Asnapshot" },
      invalidate: ["images"],
    });
    expect(await runStarted()).toMatchObject({ cmd: "container_commit", args: { id: "web-id", spec: { reference: "web:snapshot", message: "Added curl", author: null, pause: true } } });
  });

  it("refuses a name no engine takes", async () => {
    const user = userEvent.setup();
    show(<ContainerOpsDialogs />);
    act(() => openContainerOp("commit", web));
    const field = await screen.findByRole("textbox", { name: "Image name" });
    await user.clear(field);
    await user.type(field, "Web:1");
    await user.click(screen.getByRole("button", { name: "Commit" }));
    expect(await screen.findByText("Repository names are lowercase.")).toBeTruthy();
    expect(state.runTask).not.toHaveBeenCalled();
  });

  it("on Apple's containers, takes only a name and says why", async () => {
    state.engine = apple;
    show(<ContainerOpsDialogs />);
    act(() => openContainerOp("commit", web));
    expect((await screen.findByRole("textbox", { name: "Message" })).hasAttribute("disabled")).toBe(true);
    expect(screen.getByRole("textbox", { name: "Author" }).hasAttribute("disabled")).toBe(true);
    expect(screen.getByText("Apple containers keep no message or author with a committed image.")).toBeTruthy();
    expect(screen.queryByRole("checkbox")).toBeNull();
  });
});

describe("Export", () => {
  it("asks where to save, adds .tar, and streams into Activity", async () => {
    state.save.mockResolvedValue("C:\\Users\\me\\web-files");
    show(<ContainerOpsHost />);
    act(() => openContainerOp("export", web));
    await waitFor(() => expect(state.runTask).toHaveBeenCalledOnce());
    expect(state.save).toHaveBeenCalledWith({ title: "Export web's Files", defaultPath: "web.tar", filters: [{ name: "Tar archive", extensions: ["tar"] }] });
    expect(state.runTask.mock.calls[0].slice(0, 2)).toEqual(["docker", "Export web"]);
    expect(state.runTask.mock.calls[0][3]).toMatchObject({ title: "Exported web", action: { label: "Show in Folder" }, invalidate: [] });
    expect(state.setActivityOpen).toHaveBeenCalledWith(true);
    expect(await runStarted()).toMatchObject({ cmd: "container_export", args: { engine: "docker", id: "web-id", path: "C:\\Users\\me\\web-files.tar", jobId: "job-1" } });
  });

  it("does nothing when the save dialog is cancelled", async () => {
    state.save.mockResolvedValue(null);
    show(<ContainerOpsHost />);
    act(() => openContainerOp("export", web));
    await waitFor(() => expect(state.save).toHaveBeenCalledOnce());
    await new Promise((r) => setTimeout(r, 20));
    expect(state.runTask).not.toHaveBeenCalled();
    expect(state.setActivityOpen).not.toHaveBeenCalled();
  });

  it("fills its track by bytes, or slides while the engine doesn't say the size", () => {
    const job = { id: "j", kind: "task" as const, title: "Export web", engine: "docker" as const, status: "running" as const, output: [], startedAt: 0 };
    const { rerender } = render(<TransferTrack job={{ ...job, transfer: { bytes: 50_000_000, total: 200_000_000 } }} />);
    const bar = screen.getByRole("progressbar", { name: "Export web progress" });
    expect(bar.getAttribute("aria-valuenow")).toBe("25");
    expect(screen.getByText("25%")).toBeTruthy();
    rerender(<TransferTrack job={{ ...job, transfer: { bytes: 50_000_000, total: null } }} />);
    expect(screen.getByRole("progressbar", { name: "Export web progress" }).getAttribute("aria-valuenow")).toBeNull();
  });
});

describe("menus", () => {
  it("keeps an op the engine can't do, disabled, naming the engine", () => {
    const items = containerOpsMenu(apple);
    expect(items.map((i) => i.id)).toEqual(["rename", "duplicate", "commit", "export"]);
    expect(items[0]).toMatchObject({ label: "Rename…", disabled: true, hint: "Not on Apple Containers", separatorBefore: true });
    expect(items.slice(1).every((i) => !i.disabled)).toBe(true);
    expect(containerOpsMenu(docker, false)[0]).toMatchObject({ disabled: false, separatorBefore: false });
  });
});
