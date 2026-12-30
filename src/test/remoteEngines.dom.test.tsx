// @vitest-environment jsdom
import { emit } from "@tauri-apps/api/event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers, type Handler } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import { EngineSwitcher } from "../components/EngineSwitcher";
import { RemoteEngineDialogHost, RemoteStatus } from "../components/RemoteEngines";
import { ActivityProvider } from "../lib/activity";
import { EngineProvider, useEngine } from "../lib/engine";
import { PreferencesProvider } from "../lib/preferences";
import { closeAddRemote, openAddRemote, type RemoteOverview, type RemoteView } from "../lib/remoteEngines";
import { UiProvider } from "../lib/ui";
import { UpdatesProvider } from "../lib/updates";

beforeAll(() => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
  HTMLCanvasElement.prototype.getContext = (() => null) as typeof HTMLCanvasElement.prototype.getContext;
  Element.prototype.scrollIntoView = () => {};
  installMocks();
});

const original = { ...handlers };
// The demo's connection test takes about 1.6 s of timers and draws the dialog after each step, which
// a busy CI runner can stretch past 5 s.
const TESTED = { timeout: 15_000 };
afterEach(() => {
  act(() => closeAddRemote());
  cleanup();
  Object.assign(handlers, original);
});

function answer(command: string, handler: Handler) {
  const spy = vi.fn(handler);
  handlers[command] = spy;
  return spy;
}

function Providers({ children }: { children: ReactNode }) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return (
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={["/containers"]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <UpdatesProvider>
                <UiProvider>
                  <main id="main">{children}</main>
                </UiProvider>
              </UpdatesProvider>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>
  );
}

function Ready({ children }: { children: ReactNode }) {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <>{children}</> : null;
}

async function renderApp() {
  render(
    <Providers>
      <Ready>
        <EngineSwitcher />
        <footer className="statusbar">
          <RemoteStatus />
        </footer>
        <RemoteEngineDialogHost />
      </Ready>
    </Providers>,
  );
  await screen.findByRole("button", { name: /^Engine/ }, { timeout: 10_000 });
  return userEvent.setup({ delay: null });
}

async function openDialog(edit: RemoteView | null = null) {
  const user = await renderApp();
  act(() => openAddRemote(edit));
  const dialog = await screen.findByRole("dialog", { name: edit ? `Edit ${edit.name}` : "Add a Remote Engine" }, { timeout: 10_000 });
  return { user, dialog };
}

const engine = (patch: Partial<RemoteView> = {}): RemoteView => ({
  id: "3f9a0c1e",
  name: "build-box",
  kind: "docker",
  host: "build-box",
  user: "dev",
  port: null,
  identity: { kind: "agent" },
  socket: null,
  terminal: "quayside-build-box",
  addedMs: 0,
  label: "dev@build-box",
  info: { kind: "docker", displayName: "Docker Engine", state: { kind: "ready", version: "27.3.1" }, executable: "ssh://dev@build-box", capabilities: [] },
  latency: null,
  checkedMs: 1,
  ...patch,
});

const overview = (engines: RemoteView[]): RemoteOverview => ({ engines, active: null, ssh: { path: "C:\\Windows\\System32\\OpenSSH\\ssh.exe", version: "OpenSSH_for_Windows_9.5p2" }, dockerCli: "docker.exe" });

describe("Add Remote Engine", () => {
  it("shows a new host's key before trusting it, then adds the engine and switches to it", async () => {
    const trust = answer("remote_engine_trust", original.remote_engine_trust);
    const add = answer("remote_engine_add", original.remote_engine_add);
    const select = answer("remote_engine_select", original.remote_engine_select);
    const { user, dialog } = await openDialog();
    await user.type(within(dialog).getByRole("combobox", { name: "Host" }), "staging");
    // Typing a host from the SSH config lists it; Tab leaves the list, as a person would.
    await user.tab();
    await user.click(within(dialog).getByRole("button", { name: "Test Connection" }));
    await within(dialog).findByText("staging offered a host key nothing on this computer trusts yet", undefined, TESTED);
    expect(within(dialog).getByRole("button", { name: "Add and Use" })).toHaveProperty("disabled", true);
    expect(trust).not.toHaveBeenCalled();
    await user.click(within(dialog).getByRole("button", { name: "Trust and Test Again" }));
    expect(trust).toHaveBeenCalledWith(expect.objectContaining({ fingerprint: "SHA256:Zk3P9mWq7Lr2Vb8Nc4Xs1Ht6Jd0Fg5Ya9Ue2Oi7Ty3A" }));
    await within(dialog).findByText("Docker Engine 27.3.1 on staging is ready, 2 ms away.", undefined, TESTED);
    await user.click(within(dialog).getByRole("button", { name: "Add and Use" }));
    await waitFor(() => expect(select).toHaveBeenCalled(), TESTED);
    expect(add).toHaveBeenCalledWith(expect.objectContaining({ draft: expect.objectContaining({ name: "staging", host: "staging" }), useNow: false, id: null }));
    const status = await screen.findByText("staging", { selector: ".remote-status .truncate" }, TESTED);
    expect(status.closest(".remote-status")?.querySelector(".remote-chip")?.textContent).toBe("Remote");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  }, 30_000);

  it("tests again after Trust and Test Again, even while the first test is still finishing", async () => {
    // The first test streams every step, host key included, but doesn't finish until released.
    let release = () => {};
    const finishing = new Promise<void>((resolve) => (release = resolve));
    let calls = 0;
    const test = answer("remote_engine_test", async (args) => {
      calls += 1;
      const done = await original.remote_engine_test(args);
      if (calls === 1) await finishing;
      return done;
    });
    try {
      const { user, dialog } = await openDialog();
      // A host no earlier test trusted or added.
      await user.type(within(dialog).getByRole("combobox", { name: "Host" }), "qa-box");
      await user.tab();
      await user.click(within(dialog).getByRole("button", { name: "Test Connection" }));
      await within(dialog).findByRole("button", { name: "Trust and Test Again" }, TESTED);
      await user.click(within(dialog).getByRole("button", { name: "Trust and Test Again" }));
      await within(dialog).findByText("Docker Engine 27.3.1 on qa-box is ready, 2 ms away.", undefined, TESTED);
      expect(test).toHaveBeenCalledTimes(2);
    } finally {
      release();
    }
  }, 30_000);

  it("stops a test without starting another", async () => {
    const test = answer("remote_engine_test", original.remote_engine_test);
    const { user, dialog } = await openDialog();
    await user.type(within(dialog).getByRole("combobox", { name: "Host" }), "build-box");
    await user.tab();
    await user.click(within(dialog).getByRole("button", { name: "Test Connection" }));
    await user.click(await within(dialog).findByRole("button", { name: "Stop Test" }));
    await within(dialog).findByText("The test was stopped.");
    // The browser's click sequence that once restarted it is covered by the remote-problems flow.
    await new Promise((resolve) => setTimeout(resolve, 100));
    expect(test).toHaveBeenCalledTimes(1);
    expect(within(dialog).getByRole("button", { name: "Add and Use" })).toHaveProperty("disabled", true);
  }, 20_000);

  it("points at the first problem rather than testing", async () => {
    const test = answer("remote_engine_test", original.remote_engine_test);
    const { user, dialog } = await openDialog();
    await user.type(within(dialog).getByRole("textbox", { name: "Port" }), "70000");
    await user.click(within(dialog).getByRole("button", { name: "Test Connection" }));
    expect(within(dialog).getByText("Enter the host's name or address.")).toBeTruthy();
    expect(within(dialog).getByText("Ports run from 1 to 65535.")).toBeTruthy();
    expect(document.activeElement).toBe(within(dialog).getByRole("combobox", { name: "Host" }));
    expect(test).not.toHaveBeenCalled();
  }, 20_000);

  it("saves a new name without a test, and asks for one once the connection changes", async () => {
    const add = answer("remote_engine_add", () => overview([engine({ name: "build-server" })]));
    const { user, dialog } = await openDialog(engine());
    const save = within(dialog).getByRole("button", { name: "Save" });
    expect(save).toHaveProperty("disabled", false);
    const host = within(dialog).getByRole("combobox", { name: "Host" });
    await user.type(host, "2");
    expect(within(dialog).getByRole("button", { name: "Save" })).toHaveProperty("disabled", true);
    await user.clear(host);
    await user.type(host, "build-box");
    await user.tab();
    const name = within(dialog).getByRole("textbox", { name: "Name" });
    await user.clear(name);
    await user.type(name, "build-server");
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(add).toHaveBeenCalledWith(expect.objectContaining({ id: "3f9a0c1e", draft: expect.objectContaining({ name: "build-server", host: "build-box", user: "dev" }) })));
  }, 20_000);
});

describe("The engine switcher", () => {
  it("lists remote engines under the local ones, read once when it opens, and switches to one", async () => {
    const list = overview([engine(), engine({ id: "b71d24a0", name: "gpu-lab", kind: "podman", label: "ops@gpu-lab:2222", checkedMs: null, info: { ...engine().info, kind: "podman", state: { kind: "unreachable", version: null, reason: "Not checked yet." } } })]);
    answer("remote_engines", () => list);
    const check = answer("remote_engines_check", () => list);
    const select = answer("remote_engine_select", () => ({ kind: "docker", generation: 2, remote: { id: "3f9a0c1e", name: "build-box", host: "build-box.lan" } }));
    const user = await renderApp();
    await user.click(screen.getByRole("button", { name: /^Engine/ }));
    const popover = (await screen.findByRole("heading", { name: "Remote engines" })).closest(".engine-list") as HTMLElement;
    await waitFor(() => expect(check).toHaveBeenCalledTimes(1));
    expect(check).toHaveBeenCalledWith(expect.objectContaining({ force: false }));
    expect(popover.querySelectorAll(".remote-chip")).toHaveLength(2);
    expect(within(popover).getByText("Not checked")).toBeTruthy();
    await user.click(within(popover).getByRole("button", { name: /^build-box/ }));
    await waitFor(() => expect(select).toHaveBeenCalledWith(expect.objectContaining({ id: "3f9a0c1e" })));
    const plate = await screen.findByRole("button", { name: /^Engine build-box Remote, Docker Engine on build-box\.lan/ });
    expect(plate.querySelector(".remote-chip")).toBeTruthy();
  }, 20_000);

  it("shows each engine's state as its own check ends, so a host that doesn't answer holds back no other", async () => {
    const notChecked = { ...engine().info, state: { kind: "unreachable" as const, version: null, reason: "Not checked yet." } };
    const gpuLab = engine({ id: "b71d24a0", name: "gpu-lab", kind: "podman", label: "ops@gpu-lab:2222", checkedMs: null, info: { ...notChecked, kind: "podman" } });
    const offline = engine({ id: "0ff11e00", name: "offline-box", label: "dev@offline-box", checkedMs: null, info: notChecked });
    answer("remote_engines", () => overview([gpuLab, offline]));
    const check = answer("remote_engines_check", () => overview([{ ...gpuLab, checking: true }, { ...offline, checking: true }]));
    const user = await renderApp();
    await user.click(screen.getByRole("button", { name: /^Engine/ }));
    const popover = (await screen.findByRole("heading", { name: "Remote engines" })).closest(".engine-list") as HTMLElement;
    await waitFor(() => expect(check).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(within(popover).getAllByText("Checking")).toHaveLength(2));

    await act(() => emit<RemoteView>("remote://state", { ...gpuLab, checkedMs: Date.now(), info: { ...gpuLab.info, state: { kind: "ready", version: "5.4.1" } } }));
    await within(popover).findByText("ops@gpu-lab:2222 · Podman 5.4.1");
    expect(within(popover).getAllByText("Checking")).toHaveLength(1);

    await act(() => emit<RemoteView>("remote://state", { ...offline, checkedMs: Date.now(), info: { ...offline.info, state: { kind: "unreachable", version: null, reason: "offline-box didn't answer within 20 seconds." } } }));
    await within(popover).findByText("dev@offline-box · offline-box didn't answer within 20 seconds.");
    expect(within(popover).queryByText("Checking")).toBeNull();
  }, 20_000);
});

describe("The remote engine in use", () => {
  it("renders only the lamps that show a latency reading, not everything that reads the engine", async () => {
    const select = answer("remote_engine_select", () => ({ kind: "docker", generation: 2, remote: { id: "3f9a0c1e", name: "build-box", host: "build-box.lan" } }));
    answer("remote_engines", () => ({ ...overview([engine()]), active: select.mock.calls.length ? "3f9a0c1e" : null }));
    let renders = 0;
    let engineApi: ReturnType<typeof useEngine> | null = null;
    function Workspace() {
      engineApi = useEngine();
      renders += 1;
      return null;
    }
    render(
      <Providers>
        <Ready>
          <Workspace />
          <footer className="statusbar">
            <RemoteStatus />
          </footer>
        </Ready>
      </Providers>,
    );
    await waitFor(() => expect(engineApi).not.toBeNull(), { timeout: 10_000 });
    await act(() => engineApi!.selectRemote("3f9a0c1e"));
    const chip = (await screen.findByText("dev@build-box", { selector: ".remote-status .truncate" })).closest(".remote-status") as HTMLElement;
    // Let the switch's own reads settle, then count from there.
    await act(() => new Promise((resolve) => setTimeout(resolve, 300)));
    const before = renders;

    await act(() => emit("remote://latency", { id: "3f9a0c1e", ms: 87, reach: "near", atMs: Date.now(), reason: null }));
    await waitFor(() => expect(chip.textContent).toContain("87 ms"));
    await act(() => emit("remote://latency", { id: "3f9a0c1e", ms: 190, reach: "slow", atMs: Date.now() + 1, reason: null }));
    await waitFor(() => expect(chip.textContent).toContain("Slow, 190 ms"));
    expect(renders, "a reading every 30 seconds re-rendered everything that reads the engine").toBe(before);
  }, 20_000);
});
