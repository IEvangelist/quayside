// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { view } from "../../demo/fixtures/features/w3-energy";
import { handlers, type Handler } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import EnergyStats from "../components/EnergyStats";
import EnergyStatus from "../components/EnergyStatus";
import { ActivityProvider } from "../lib/activity";
import type { EnergyView } from "../lib/energy";
import { EngineProvider, useEngine } from "../lib/engine";
import { PreferencesProvider } from "../lib/preferences";
import type { StatsSample } from "../lib/queries";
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
  Element.prototype.scrollIntoView = () => {};
  installMocks();
});

const original = { ...handlers };
afterEach(() => {
  cleanup();
  Object.assign(handlers, original);
});

/** Replaces a command's demo answer for one test, keeping the calls for assertions. */
function answer(command: string, handler: Handler) {
  const spy = vi.fn(handler);
  handlers[command] = spy;
  return spy;
}

function Ready({ children }: { children: ReactNode }) {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <>{children}</> : null;
}

function show(children: ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <UpdatesProvider>
                <UiProvider>
                  <Ready>{children}</Ready>
                </UiProvider>
              </UpdatesProvider>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>,
  );
}

const history: StatsSample[] = Array.from({ length: 10 }, (_, i) => ({ t: i * 3000, cpu: 2 + i * 0.2, memory: 1, rx: 0, tx: 0 }));

/** A chart by its caption: jsdom doesn't name a figure from its figcaption. */
async function chart(caption: string): Promise<HTMLElement> {
  const label = await screen.findByText(caption, { selector: "figcaption" });
  return label.closest("figure") as HTMLElement;
}

describe("energy on a container's Stats tab", () => {
  it("charts the container's estimate beside its engine's, and says how they're made", async () => {
    const sample = answer("energy_sample", () => view());
    show(<EnergyStats engine="wslc" history={history} cpuPercent={3.2} />);
    // 3.2% of a CPU at 3.5 W a busy CPU, against the VM's 1.1 W.
    const ours = await chart("Energy (estimated)");
    expect(within(ours).getByText(/^0\.11\sW$/)).toBeTruthy();
    const vm = await chart("WSL Containers' VM (estimated)");
    expect(within(vm).getByText(/^1\.1\sW$/)).toBeTruthy();
    expect(within(vm).getByText(/31% of a CPU · this container is 10% of it/)).toBeTruthy();
    expect(
      screen.getByText(
        /^Estimated from CPU time and a model of a 28\sW laptop processor\. On battery, Quayside measures the processor's power from the battery's discharge\. Energy is sampled every 10 seconds while this tab is open\.$/,
      ),
    ).toBeTruthy();
    expect(sample).toHaveBeenCalled();
  });

  it("says why nothing measures the processor's power on a desktop", async () => {
    answer("energy_sample", () => ({
      ...view(),
      device: { class: "desktop", cpus: 12, ratedW: 65, calibrated: null },
      measured: [{ id: "battery", state: "unavailable", note: "This PC has no battery to measure the processor's power with." }],
    }));
    show(<EnergyStats engine="wslc" history={history} cpuPercent={3.2} />);
    expect(
      await screen.findByText(/^Estimated from CPU time and a model of a 65\sW desktop processor\. This PC has no battery to measure the processor's power with\. Energy is sampled/),
    ).toBeTruthy();
  });

  it("says when the counters can't be read", async () => {
    answer("energy_sample", () => Promise.reject({ code: "io", message: "Quayside couldn't read this computer's counters: the process list didn't answer.", detail: null }));
    show(<EnergyStats engine="wslc" history={history} cpuPercent={3.2} />);
    expect(await screen.findByText("Quayside couldn't read this computer's counters: the process list didn't answer.")).toBeTruthy();
    expect(screen.queryByRole("figure")).toBeNull();
  });

  it("estimates only the container when its engine's processes aren't here", async () => {
    answer("energy_sample", () => ({ ...view(), engines: [] }));
    show(<EnergyStats engine="wslc" history={history} cpuPercent={3.2} />);
    expect(await screen.findByText(/Quayside didn't find WSL Containers' processes on this computer, so only the container is estimated\./)).toBeTruthy();
    expect(screen.getAllByRole("figure")).toHaveLength(1);
  });
});

function onBattery(): EnergyView {
  const now = view();
  const quiet = now.engines[0].history.map((h) => ({ ...h, cpu: 0.06, watts: 0.21, idle: true }));
  return {
    ...now,
    power: { kind: "battery", drawW: 11.4, percent: 64, capacityWh: 57 },
    engines: [
      ...now.engines,
      { engine: "docker", label: "WSL's VM", shared: true, measured: false, cpu: 0.06, watts: 0.21, wattsPerCpu: 3.5, idle: true, idleBusy: { since: Date.now() - 14 * 60_000, until: Date.now(), cpu: 0.06, watts: 0.21, samples: 85 }, history: quiet },
    ],
  };
}

describe("energy in the status bar", () => {
  it("notes an engine busy while idle on battery, and opens what each engine costs", async () => {
    answer("energy_status", () => onBattery());
    show(<EnergyStatus />);
    const note = await screen.findByRole("button", { name: "Docker Engine busy while idle, on battery" });
    await userEvent.click(note);
    const dialog = await screen.findByRole("dialog", { name: "Energy on battery" });
    expect(within(dialog).getByText(/^Drawing 11\sW · 64% left$/)).toBeTruthy();
    const [vm, wsl] = within(within(dialog).getByRole("list", { name: "Engines on this computer" })).getAllByRole("listitem");
    expect(within(vm).getByText("WSL Containers")).toBeTruthy();
    expect(within(vm).getByText("Running containers")).toBeTruthy();
    expect(within(wsl).getByText("Docker Engine")).toBeTruthy();
    expect(within(wsl).getByText("Busy while idle")).toBeTruthy();
    expect(within(wsl).getByText("WSL's VM, shared with your other WSL distros: 6% of a CPU with no container running, for 14 minutes")).toBeTruthy();
    expect(within(wsl).getByText(/^About 0\.21\sW · 0\.4% of the battery an hour$/)).toBeTruthy();
    expect(within(dialog).getByText(/Every figure here is an estimate unless it says measured\./)).toBeTruthy();
  });

  it("says nothing on mains", async () => {
    const status = answer("energy_status", () => ({ ...onBattery(), power: { kind: "mains" } }));
    show(<EnergyStatus />);
    await waitFor(() => expect(status).toHaveBeenCalled());
    expect(screen.queryByRole("button", { name: /busy while idle/ })).toBeNull();
  });
});
