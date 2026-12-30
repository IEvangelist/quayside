// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Job } from "../lib/activity";
import type { MicrovmSetup } from "../lib/microvm";

const state = vi.hoisted(() => ({
  calls: [] as { cmd: string; args: Record<string, unknown> }[],
  answers: {} as Record<string, (args: Record<string, unknown>) => unknown>,
  confirm: vi.fn(async (_options: { title: string; body: unknown }) => true),
  notify: vi.fn(),
  runTask: vi.fn(),
  jobs: [] as Job[],
}));

vi.mock("@tauri-apps/api/core", async (original) => ({
  ...(await original<typeof import("@tauri-apps/api/core")>()),
  Channel: class {
    onmessage: (message: unknown) => void = () => {};
  },
}));
vi.mock("@tauri-apps/plugin-opener", () => ({ revealItemInDir: vi.fn(), openUrl: vi.fn() }));
vi.mock("../lib/api", async (original) => ({
  ...(await original<typeof import("../lib/api")>()),
  call: async (cmd: string, args: Record<string, unknown> = {}) => {
    state.calls.push({ cmd, args });
    return state.answers[cmd] ? state.answers[cmd](args) : null;
  },
}));
vi.mock("../lib/engine", () => ({ useActiveKind: () => "docker", useEngine: () => ({ active: { kind: "docker" } }) }));
vi.mock("../lib/ui", () => ({ useUi: () => ({ confirm: state.confirm }) }));
vi.mock("../lib/activity", async (original) => ({
  ...(await original<typeof import("../lib/activity")>()),
  useActivity: () => ({ notify: state.notify, runTask: state.runTask, cancel: vi.fn() }),
  useJobs: <T,>(select: (jobs: Job[]) => T) => select(state.jobs),
}));

const { MicrovmSection } = await import("../components/MicrovmSetup");
const { MICROVM_JOB_TITLE, MICROVM_SETUP_KEY } = await import("../lib/microvm");

const setup = (more: Partial<MicrovmSetup> = {}, runtime: Partial<MicrovmSetup["runtime"]> = {}): MicrovmSetup => ({
  enabled: true,
  supported: true,
  reason: null,
  hypervisor: { state: "ready", detail: null },
  runtime: {
    installed: true,
    image: "nvx/ubuntu:26.04.1@v0.1.0-dev.e5d6ef54c000",
    tag: "v0.1.0-dev.e5d6ef54c000",
    commit: "e5d6ef54c000fa886be9e696bc1ded9e38bea1f7",
    openvmm: "0cbac6f7537a10516501fd2743a2a2c6aa46b85f",
    kernel: "Linux 7.3.7",
    initramfs: "Alpine 3.24.1",
    userland: "Ubuntu 26.04.1",
    url: "https://github.com/microsoft/nvx/releases/download/v0.1.0-dev.e5d6ef54c000/nvx-0.1.0-windows-whp.zip",
    downloadBytes: 68_605_440,
    diskBytes: 118_206_772,
    folder: "C:\\Users\\dev\\AppData\\Roaming\\dev.quayside.app\\microvm\\runtime\\v0.1.0-dev.e5d6ef54c000",
    installedMs: 0,
    licenses: [
      { component: "OpenVMM", license: "MIT", source: null },
      { component: "Linux 7.3.7 with NVX's patches", license: "GPL-2.0-only", source: "The kernel and initramfs source archive next to each Quayside release" },
    ],
    ...runtime,
  },
  ready: true,
  running: 0,
  ...more,
});

function show(s: MicrovmSetup) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  client.setQueryData(MICROVM_SETUP_KEY, s);
  return render(
    <QueryClientProvider client={client}>
      <MemoryRouter>
        <MicrovmSection setup={s} />
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  state.calls = [];
  state.answers = {};
  state.jobs = [];
  state.confirm.mockReset();
  state.confirm.mockResolvedValue(true);
  state.runTask.mockReset();
  state.notify.mockReset();
});
afterEach(cleanup);

describe("microVM setup", () => {
  it("turns on Windows Hypervisor Platform only after saying it takes administrator rights and a restart", async () => {
    const off = setup({ hypervisor: { state: "off", detail: null }, ready: false });
    state.answers.microvm_enable_hypervisor = () => setup({ hypervisor: { state: "restart", detail: null }, ready: false });
    state.confirm.mockResolvedValueOnce(false);
    show(off);
    expect(screen.getByText("Off")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Turn On…" }));
    const asked = state.confirm.mock.calls[0][0];
    expect(asked.title).toBe("Turn on Windows Hypervisor Platform?");
    expect(String(asked.body)).toMatch(/administrator rights.*restarts/);
    expect(state.calls.some((c) => c.cmd === "microvm_enable_hypervisor")).toBe(false);

    await userEvent.click(screen.getByRole("button", { name: "Turn On…" }));
    await waitFor(() => expect(state.calls.some((c) => c.cmd === "microvm_enable_hypervisor")).toBe(true));
    await waitFor(() => expect(state.notify).toHaveBeenCalledWith(expect.objectContaining({ title: "Windows Hypervisor Platform is on" }), "success"));
  });

  it("offers a restart, asked first, once the feature waits for one", async () => {
    show(setup({ hypervisor: { state: "restart", detail: "WHvCreatePartition failed" }, ready: false }));
    expect(screen.getByText("Needs a restart")).toBeTruthy();
    expect(screen.getByText(/Windows said: WHvCreatePartition failed/)).toBeTruthy();
    state.confirm.mockResolvedValueOnce(false);
    await userEvent.click(screen.getByRole("button", { name: "Restart Windows…" }));
    expect(state.confirm.mock.calls[0][0].title).toBe("Restart Windows now?");
    expect(state.calls.some((c) => c.cmd === "host_restart")).toBe(false);
  });

  it("downloads the runtime in Activity after saying what it is and how big", async () => {
    show(setup({ ready: false }, { installed: false, folder: null }));
    expect(screen.getByText("Not downloaded")).toBeTruthy();
    expect(screen.getByText(/A 69 MB download from GitHub/)).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Download" }));
    const asked = state.confirm.mock.calls[0][0];
    expect(String(asked.body)).toMatch(/69 MB download of NVX v0\.1\.0-dev\.e5d6ef54c000.*SHA-256/);
    await waitFor(() => expect(state.runTask).toHaveBeenCalledWith("docker", MICROVM_JOB_TITLE, expect.any(Function), expect.objectContaining({ title: "The microVM runtime is ready" })));
  });

  it("shows a download's progress, and both hashes when a file didn't match its pin", () => {
    const running: Job = { id: "1", kind: "task", title: MICROVM_JOB_TITLE, engine: "docker", status: "running", output: ["Downloaded 41 of 69 MB"], startedAt: 2 };
    state.jobs = [running];
    const { unmount } = show(setup({ ready: false }, { installed: false }));
    expect(screen.getByRole("progressbar", { name: "Downloading the microVM runtime" }).getAttribute("aria-valuenow")).toBe("59");
    expect(screen.getByText("41 of 69 MB")).toBeTruthy();
    unmount();

    const detail = "expected 2d1f0b70b594ed1132d010c4af19cecc0aaff31c5ad2c169ba2f65154b9b10e2\ngot      0000000000000000000000000000000000000000000000000000000000000000";
    state.jobs = [{ ...running, status: "failed", error: { code: "command", message: "guest/ubuntu-distro.erofs didn't match its pinned SHA-256, so Quayside stopped and kept none of it.", detail } }];
    show(setup({ ready: false }, { installed: false }));
    expect(screen.getByText("The microVM runtime didn't download")).toBeTruthy();
    expect(screen.getByText(/expected 2d1f0b70/).textContent).toContain("got      0000");
    expect(screen.getByText("Didn't download")).toBeTruthy();
  });

  it("says it's ready, keeps Remove from a running VM, and lists the licenses of what it runs", async () => {
    show(setup({ running: 1 }));
    expect(screen.getByText(/Ready\. In New Sandbox, choose OpenVMM microVM/)).toBeTruthy();
    expect(screen.getByText(/One is running now/)).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Licenses of what it runs" }));
    expect(screen.getByText("GPL-2.0-only. Source: The kernel and initramfs source archive next to each Quayside release.")).toBeTruthy();
  });
});
