// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers, type Handler } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import { job, sender } from "../../demo/fixtures/plumbing";
import { GpuStats } from "../components/GpuStats";
import { RunDialog, type EditTarget } from "../components/RunDialog";
import { ActivityProvider } from "../lib/activity";
import type { Container } from "../lib/api";
import { EngineProvider, useEngine } from "../lib/engine";
import { resetGpuChecks } from "../lib/gpuCheck";
import { type EngineGpus, type GpuHost } from "../lib/gpus";
import { resetGpuHistory } from "../lib/gpuDetails";
import { PreferencesProvider } from "../lib/preferences";
import { UiProvider } from "../lib/ui";
import { UpdatesProvider } from "../lib/updates";
import { SettingsPage } from "../pages/Settings";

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
afterEach(() => {
  cleanup();
  Object.assign(handlers, original);
  resetGpuChecks();
  resetGpuHistory();
});

function answer(command: string, handler: Handler) {
  const spy = vi.fn(handler);
  handlers[command] = spy;
  return spy;
}

function Providers({ children }: { children: React.ReactNode }) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return (
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={["/settings?group=engines"]}>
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

function Connected({ children }: { children: React.ReactNode }) {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <>{children}</> : null;
}

const row = (more: Partial<EngineGpus>): EngineGpus => ({
  engine: "wslc",
  name: "WSL Containers",
  state: "ready",
  summary: "",
  apis: [],
  all: false,
  driver: null,
  choices: [],
  chooseNote: null,
  notes: [],
  checklist: [],
  check: { kind: "none", reason: "" },
  ...more,
});

const twoNvidia: GpuHost = {
  gpus: [
    { id: "GPU-0", vendor: "nvidia", name: "NVIDIA GeForce RTX 4090", memoryBytes: 24 * 1024 ** 3, sharedBytes: null, driver: "580.95.05", integrated: false, index: 0, uuid: "GPU-0" },
    { id: "GPU-1", vendor: "nvidia", name: "NVIDIA GeForce RTX 3060", memoryBytes: 12 * 1024 ** 3, sharedBytes: null, driver: "580.95.05", integrated: false, index: 1, uuid: "GPU-1" },
  ],
  cuda: "13.0",
  wslCuda: false,
  cdi: [],
  renderNodes: [],
  elapsedMs: 70,
  notes: [],
  sources: [],
};

describe("the Run dialog's GPUs", () => {
  async function renderRun(edit: EditTarget | null = null, onClose = () => {}) {
    render(
      <Providers>
        <Connected>
          <RunDialog image="ollama/ollama:0.12.3" edit={edit} onClose={onClose} />
        </Connected>
      </Providers>,
    );
    const dialog = await screen.findByRole("dialog");
    // GPUs wait under More Options until the container has some.
    if (!edit) await userEvent.setup({ delay: null }).click(await within(dialog).findByRole("button", { name: /^More Options/ }));
    await waitFor(() => expect(within(dialog).getByRole("radiogroup", { name: "GPUs" })).toBeTruthy(), { timeout: 10_000 });
    return dialog;
  }

  it("gives a container every GPU WSL Containers has, and says it's DirectX 12 without NVIDIA", async () => {
    const run = answer("container_run", () => "f00d");
    const dialog = await renderRun();
    expect(within(dialog).getByText(/Containers get the AMD Radeon\(TM\) 860M Graphics through DirectX 12 with --gpus all\. CUDA needs an NVIDIA GPU\./)).toBeTruthy();
    const gpus = within(dialog).getByRole("radiogroup", { name: "GPUs" });
    expect(within(gpus).getAllByRole("radio").map((r) => r.textContent)).toEqual(["None", "All"]);
    expect(within(gpus).getByRole("radio", { name: "None" }).getAttribute("aria-checked")).toBe("true");
    const user = userEvent.setup({ delay: null });
    await user.click(within(gpus).getByRole("radio", { name: "All" }));
    await user.click(within(dialog).getByRole("button", { name: "Run Container" }));
    await waitFor(() => expect(run).toHaveBeenCalled());
    expect(run.mock.calls[0][0].spec).toMatchObject({ gpus: "all", gpuDriver: null });
  }, 30_000);

  it("chooses GPUs one at a time where the engine can, with each one's memory and driver", async () => {
    answer("gpu_host", () => twoNvidia);
    answer("gpu_engine", () =>
      row({
        engine: "docker",
        name: "Docker Engine",
        summary: "Containers get the NVIDIA GeForce RTX 4090 and the NVIDIA GeForce RTX 3060 through NVIDIA's container toolkit, with CUDA.",
        apis: ["cuda"],
        all: true,
        driver: "nvidia",
        choices: [
          { id: "0", gpu: "GPU-0", label: "NVIDIA GeForce RTX 4090 (GPU 0)" },
          { id: "1", gpu: "GPU-1", label: "NVIDIA GeForce RTX 3060 (GPU 1)" },
        ],
      }),
    );
    const run = answer("container_run", () => "f00d");
    const dialog = await renderRun();
    const user = userEvent.setup({ delay: null });
    await user.click(within(dialog).getByRole("radio", { name: "Choose" }));
    const choices = within(dialog).getByRole("group", { name: "GPUs to give the container" });
    expect(within(choices).getByText("12 GB memory · driver 580.95.05")).toBeTruthy();
    await user.click(within(dialog).getByRole("button", { name: "Run Container" }));
    expect(within(dialog).getByRole("alert").textContent).toBe("Choose at least one GPU, or None.");
    expect(run).not.toHaveBeenCalled();
    await user.click(within(choices).getByRole("checkbox", { name: /RTX 3060/ }));
    await user.click(within(dialog).getByRole("button", { name: "Run Container" }));
    await waitFor(() => expect(run).toHaveBeenCalled());
    expect(run.mock.calls[0][0].spec).toMatchObject({ gpus: ["1"], gpuDriver: "nvidia" });
  }, 30_000);

  it("says why an engine can't give a container a GPU, and won't offer one", async () => {
    answer("gpu_engine", () => row({ state: "noGpu", summary: "WSL has no GPU to give containers on this PC." }));
    const dialog = await renderRun();
    expect(within(dialog).getByText("WSL has no GPU to give containers on this PC.")).toBeTruthy();
    const all = within(dialog).getByRole("radio", { name: "All" });
    expect(all.hasAttribute("disabled") || all.getAttribute("aria-disabled") === "true" || all.closest("[data-disabled]") !== null).toBe(true);
  }, 30_000);

  it("keeps an edited container's GPUs, so saving nothing recreates nothing", async () => {
    const recreate = answer("container_recreate", () => "beef");
    const closed = vi.fn();
    const spec = { image: "ollama/ollama:0.12.3", name: "ollama", ports: [], env: [], volumes: [], restart: "no" as const, gpus: 2, gpuDriver: "nvidia" as const };
    const dialog = await renderRun({ containerId: "abc", spec, running: true, focus: "gpus" }, closed);
    expect(within(dialog).getByRole("radio", { name: "All" }).getAttribute("aria-checked")).toBe("true");
    const user = userEvent.setup({ delay: null });
    await user.click(within(dialog).getByRole("button", { name: "Apply Changes" }));
    await waitFor(() => expect(closed).toHaveBeenCalled());
    expect(recreate).not.toHaveBeenCalled();
  }, 30_000);
});

describe("Settings > Engines > GPUs", () => {
  async function renderEngines() {
    render(
      <Providers>
        <Connected>
          <SettingsPage />
        </Connected>
      </Providers>,
    );
    await waitFor(() => expect(document.getElementById("settings-engines")?.textContent).toMatch(/GPUs/), { timeout: 10_000 });
    const list = await screen.findByRole("list", { name: "What each engine can give containers" }, { timeout: 10_000 });
    return { section: within(document.getElementById("settings-engines")!), list: within(list) };
  }

  it("lists this computer's GPUs and proves DirectX 12 with Check GPU, pulling nothing", async () => {
    const check = vi.spyOn(handlers, "gpu_check");
    const { section, list } = await renderEngines();
    expect(section.getByRole("list", { name: "This computer's GPUs" }).textContent).toContain("AMD Radeon(TM) 860M Graphics · 7.9 GB memory · driver 32.0.31044.1004");
    await waitFor(() => expect(list.getAllByText("Ready").length).toBeGreaterThanOrEqual(2));
    expect(list.getByText("Not running")).toBeTruthy();
    expect(list.queryByRole("button", { name: /Pull and Check/ })).toBeNull();
    const user = userEvent.setup({ delay: null });
    await user.click(list.getAllByRole("button", { name: "Check GPU" })[0]);
    await waitFor(() => expect(list.getByText(/DirectX 12 works on WSL Containers: containers get the AMD Radeon\(TM\) 860M Graphics through \/dev\/dxg\./, { selector: ".banner-title" })).toBeTruthy(), {
      timeout: 10_000,
    });
    expect(check.mock.calls[0][0]).toMatchObject({ engine: "wslc", allowPull: false });
    const steps = list.getByRole("list", { name: "Steps checking GPUs on WSL Containers" });
    expect(within(steps).getAllByRole("listitem").map((li) => li.querySelector(".trace-step-title")?.textContent)).toEqual([
      "Find this computer's GPUs",
      "See what WSL Containers can give containers",
      "Look for DirectX 12 where WSL Containers runs",
    ]);
    // The banner shows with the last step, a beat before the check's job ends, and Check again stays off
    // until it has. Waiting for that keeps its result from landing in the next test's checks.
    await waitFor(() => expect(list.getByRole("button", { name: "Check GPUs on WSL Containers again" }).hasAttribute("disabled")).toBe(false), { timeout: 10_000 });
  }, 30_000);

  it("shows the CUDA image's size before pulling it, and pulls only when asked", async () => {
    answer("gpu_host", () => ({ ...twoNvidia, wslCuda: true }));
    answer("gpu_engine", (a) =>
      a.engine === "wslc"
        ? row({
            summary: "Containers get every GPU with --gpus all: CUDA on the NVIDIA GeForce RTX 4090 and the NVIDIA GeForce RTX 3060, and DirectX 12 on all of them.",
            apis: ["cuda", "directx"],
            all: true,
            check: { kind: "cuda", image: "docker.io/nvidia/cuda@sha256:b382", shown: "nvidia/cuda:12.8.2-base-ubuntu24.04", bytes: 34_792_394, present: false },
          })
        : original.gpu_engine(a),
    );
    const check = answer("gpu_check", (a) => ({ engine: a.engine, name: "WSL Containers", startedMs: 0, steps: [], verdict: { status: "pass", summary: "CUDA works on WSL Containers.", fix: null, snippet: null }, cuda: null }));
    const { list } = await renderEngines();
    await waitFor(() => expect(list.getByText(/Check GPU pulls/)).toBeTruthy());
    expect(list.getByText(/Check GPU pulls/).textContent).toBe("Check GPU pulls nvidia/cuda:12.8.2-base-ubuntu24.04 (35 MB) from Docker Hub, then runs nvidia-smi in it.");
    expect(check).not.toHaveBeenCalled();
    await userEvent.setup({ delay: null }).click(list.getByRole("button", { name: "Pull and Check (35 MB)" }));
    await waitFor(() => expect(check).toHaveBeenCalled());
    expect(check.mock.calls[0][0]).toMatchObject({ engine: "wslc", allowPull: true });
    // The verdict arrives with the check's job; a busy runner can take more than waitFor's default second.
    await waitFor(() => expect(list.getByText("CUDA works on WSL Containers.", { selector: ".banner-title" })).toBeTruthy(), { timeout: 10_000 });
  }, 30_000);

  it("cancels a running check", async () => {
    // The demo's check finishes in about a second and a half; on a busy runner Cancel came after it
    // had. This one runs until it's cancelled.
    answer("gpu_check", (a) => {
      sender(a.onReport)({ engine: a.engine, name: "Docker", startedMs: Date.now(), steps: [{ id: "gpus", title: "Find this computer's GPUs", status: "running", summary: "", explanation: null, evidence: [], elapsedMs: null }], verdict: null, cuda: null });
      return job(a.jobId as string | undefined, () => () => undefined);
    });
    const cancel = vi.spyOn(handlers, "job_cancel");
    const { list } = await renderEngines();
    await waitFor(() => expect(list.getAllByRole("button", { name: "Check GPU" }).length).toBeGreaterThan(0));
    const user = userEvent.setup({ delay: null });
    await user.click(list.getAllByRole("button", { name: "Check GPU" })[0]);
    await user.click(await list.findByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(cancel).toHaveBeenCalled());
    await waitFor(() => expect(list.getByText("Check GPU was cancelled.")).toBeTruthy());
  }, 30_000);
});

describe("GPU use on Stats", () => {
  const ollama: Container = { id: "f4b7a1bb", name: "ollama", image: "ollama/ollama:0.12.3", command: null, state: "running", health: null, status: "Up 2 hours", createdAt: null, ports: [], composeProject: null, composeService: null, networks: [] };

  function renderStats() {
    render(
      <Providers>
        <Connected>
          <GpuStats container={ollama} />
        </Connected>
      </Providers>,
    );
  }

  it("charts an NVIDIA GPU's use and memory while the tab is open", async () => {
    answer("gpu_host", () => twoNvidia);
    answer("containers_gpus", () => [{ id: "f4b7a1bb", gpus: ["0"], driver: "nvidia" }]);
    const sample = answer("gpu_sample", () => ({
      gpus: [{ index: 0, uuid: "GPU-0", name: "NVIDIA GeForce RTX 4090", utilization: 63, memoryUsedBytes: 9.6 * 1024 ** 3, memoryTotalBytes: 24 * 1024 ** 3, temperatureC: 66, powerW: 280 }],
      unavailable: null,
    }));
    renderStats();
    const panel = await screen.findByRole("region", { name: "GPU use" }, { timeout: 10_000 });
    await waitFor(() => expect(within(panel).getByText("63.0%")).toBeTruthy());
    expect(within(panel).getByText("9.6 GB")).toBeTruthy();
    expect(within(panel).getByText("NVIDIA GeForce RTX 4090 · 66 °C · 280 W")).toBeTruthy();
    expect(within(panel).getByText(/ollama has GPU 0, with CUDA\. GPU use is the whole GPU's/)).toBeTruthy();
    expect(sample).toHaveBeenCalledWith({ ids: ["0"] });
    cleanup();
    const calls = sample.mock.calls.length;
    await new Promise((r) => setTimeout(r, 2_500));
    expect(sample.mock.calls.length).toBe(calls);
  }, 30_000);

  it("says where to see GPU use without NVIDIA's driver, and reads nothing", async () => {
    answer("containers_gpus", () => [{ id: "f4b7a1bb", gpus: "all", driver: null }]);
    const sample = vi.spyOn(handlers, "gpu_sample");
    renderStats();
    const panel = await screen.findByRole("region", { name: "GPU use" }, { timeout: 10_000 });
    expect(panel.textContent).toMatch(/ollama has every GPU, with DirectX 12\. Quayside reads GPU use with nvidia-smi, which only NVIDIA's driver has, so it can't show how busy the AMD Radeon\(TM\) 860M Graphics is\./);
    expect(sample).not.toHaveBeenCalled();
  }, 30_000);

  it("shows nothing for a container without GPUs", async () => {
    const host = vi.spyOn(handlers, "gpu_host");
    const read = answer("containers_gpus", () => []);
    renderStats();
    await waitFor(() => expect(read).toHaveBeenCalled());
    expect(screen.queryByRole("region", { name: "GPU use" })).toBeNull();
    expect(host).not.toHaveBeenCalled();
  }, 30_000);
});
