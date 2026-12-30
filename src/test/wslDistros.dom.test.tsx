// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers, type Handler } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import { ActivityProvider } from "../lib/activity";
import { EngineProvider, useEngine } from "../lib/engine";
import { PreferencesProvider } from "../lib/preferences";
import { UiProvider } from "../lib/ui";
import { UpdatesProvider } from "../lib/updates";
import type { WslOverview, WslPlan } from "../lib/wslIntegration";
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

function Connected() {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <SettingsPage /> : null;
}

async function renderDistros() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={["/settings?group=engines"]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <UpdatesProvider>
                <UiProvider>
                  <main id="main">
                    <Connected />
                  </main>
                </UiProvider>
              </UpdatesProvider>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>,
  );
  await waitFor(() => expect(document.getElementById("settings-wsl-distros")?.textContent).toMatch(/Ubuntu-24\.04|No WSL distros|Not available/), { timeout: 10_000 });
  return within(document.getElementById("settings-wsl-distros")!);
}

const overview = () => original.wsl_distros({}) as WslOverview;
/** The distros as the demo starts, before any test turns one on or off. */
const initial = structuredClone(overview());

describe("Settings > WSL distros", () => {
  it("lists each distro with its default, its lamp and where Docker in it goes", async () => {
    const section = await renderDistros();
    expect(section.getByText("Default")).toBeTruthy();
    expect(section.getByText(/WSL 2\. Docker here reaches WSL Containers through Quayside\. Last used 4 minutes ago\./)).toBeTruthy();
    expect(section.getAllByText("Off").length).toBe(2);
    expect(section.getByRole("switch", { name: "Ubuntu-24.04" })).toHaveProperty("checked", true);
    expect(section.getByRole("switch", { name: "Debian" })).toHaveProperty("checked", false);
    expect(section.getByRole("button", { name: "Test Ubuntu-24.04" })).toBeTruthy();
    expect(section.queryByRole("button", { name: "Test Debian" })).toBeNull();
  }, 30_000);

  it("lists every change before turning a distro on, then shows each step and the verdict", async () => {
    const plan = answer("wsl_distro_plan", original.wsl_distro_plan);
    const enable = answer("wsl_distro_enable", original.wsl_distro_enable);
    const section = await renderDistros();
    const user = userEvent.setup({ delay: null });
    await user.click(section.getByRole("switch", { name: "Alpine" }));
    const changes = await section.findByRole("list", { name: "What turning Docker on in Alpine changes" });
    expect(within(changes).getAllByRole("listitem").map((li) => li.textContent)).toEqual([
      expect.stringContaining("Copy the relay"),
      expect.stringContaining("Point the relay at Quayside"),
      expect.stringContaining("Start the relay when a shell opens"),
      expect.stringContaining("Start the relay"),
      expect.stringContaining("Create the quayside Docker context"),
      expect.stringContaining("Make quayside the current context"),
      expect.stringContaining("Check that Docker answers"),
    ]);
    expect(section.getByText(/apk add docker-cli/)).toBeTruthy();
    // Nothing changes until Turn On.
    expect(enable).not.toHaveBeenCalled();
    await user.click(section.getByRole("checkbox", { name: "Set DOCKER_HOST in new shells" }));
    await waitFor(() => expect(plan).toHaveBeenLastCalledWith(expect.objectContaining({ name: "Alpine", options: { currentContext: true, dockerHost: true, rootSocket: false } })));
    await waitFor(() => expect(within(changes).getByText("Set DOCKER_HOST")).toBeTruthy());
    await user.click(section.getByRole("button", { name: "Turn On" }));
    expect(enable).toHaveBeenCalledWith(expect.objectContaining({ name: "Alpine", options: { currentContext: true, dockerHost: true, rootSocket: false } }));
    await waitFor(() => expect(section.getByText(/Turned on: Docker in Alpine reaches the engine selected in Quayside\./)).toBeTruthy(), { timeout: 10_000 });
    const steps = section.getByRole("list", { name: "Steps turning it on for Alpine" });
    expect(within(steps).getAllByRole("listitem")).toHaveLength(8);
    expect(within(steps).getByText(/Docker Engine 25\.0\.3 \(API 1\.44\) answered/)).toBeTruthy();
  }, 30_000);

  it("explains why a distro can't be turned on, and offers only Cancel", async () => {
    answer("wsl_distro_plan", (args) => ({ ...(original.wsl_distro_plan(args) as WslPlan), blocked: "Interop is off in this distro: /etc/wsl.conf has enabled=false in its [interop] section." }));
    const section = await renderDistros();
    const user = userEvent.setup({ delay: null });
    await user.click(section.getByRole("switch", { name: "Debian" }));
    await waitFor(() => expect(section.getByText("Quayside can't turn it on here")).toBeTruthy());
    expect(section.getByText(/Interop is off in this distro/)).toBeTruthy();
    expect((section.getByRole("button", { name: "Turn On" }) as HTMLButtonElement).disabled).toBe(true);
    // Esc cancels, and focus goes back to the switch.
    await user.keyboard("{Escape}");
    await waitFor(() => expect(section.queryByText("Quayside can't turn it on here")).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(section.getByRole("switch", { name: "Debian" })));
  }, 30_000);

  it("lists what turning a distro off undoes, then undoes it", async () => {
    const disable = answer("wsl_distro_disable", original.wsl_distro_disable);
    const section = await renderDistros();
    const user = userEvent.setup({ delay: null });
    await user.click(section.getByRole("switch", { name: "Ubuntu-24.04" }));
    expect(section.getByText("Turn off Docker in Ubuntu-24.04?")).toBeTruthy();
    expect(section.getByText("Started the relay")).toBeTruthy();
    expect(section.getByText(/Made quayside the current Docker context in \/home\/dev\/\.docker\/config\.json, in place of default/)).toBeTruthy();
    await user.click(section.getByRole("button", { name: "Turn Off" }));
    expect(disable).toHaveBeenCalledWith(expect.objectContaining({ name: "Ubuntu-24.04" }));
    await waitFor(() => expect(section.getByText(/Turned off: Docker in Ubuntu-24\.04 no longer reaches Quayside/)).toBeTruthy(), { timeout: 10_000 });
  }, 30_000);

  it("tests a distro step by step", async () => {
    const test = answer("wsl_distro_test", original.wsl_distro_test);
    answer("wsl_distros", () => {
      const o = structuredClone(initial);
      return { ...o, distros: o.distros.map((d) => ({ ...d, enabled: true, options: d.options ?? { currentContext: true, dockerHost: false, rootSocket: false } })) };
    });
    const section = await renderDistros();
    const user = userEvent.setup({ delay: null });
    await user.click(section.getByRole("button", { name: "Test Debian" }));
    expect(test).toHaveBeenCalledWith(expect.objectContaining({ name: "Debian" }));
    await waitFor(() => expect(section.getByText(/Works: Docker in Debian reaches the engine selected in Quayside\./)).toBeTruthy(), { timeout: 10_000 });
    const steps = section.getByRole("list", { name: "Test steps for Debian" });
    expect(within(steps).getAllByRole("listitem").map((li) => li.textContent)).toEqual([
      expect.stringContaining("Distro running"),
      expect.stringContaining("WSL interop"),
      expect.stringContaining("Relay"),
      expect.stringContaining("Docker through Quayside"),
      expect.stringMatching(/docker CLI.*sudo apt install docker-cli/),
    ]);
  }, 30_000);

  it("says why where WSL isn't, and what to do with no distros", async () => {
    answer("wsl_distros", () => ({ unavailable: "WSL is on Windows only, so Docker inside WSL distros is too.", engine: null, fastPath: null, distros: [], missing: [] }));
    let section = await renderDistros();
    expect(section.getByText("Not available")).toBeTruthy();
    expect(section.getByText("WSL is on Windows only, so Docker inside WSL distros is too.")).toBeTruthy();
    cleanup();
    answer("wsl_distros", () => ({ ...initial, distros: [] }));
    section = await renderDistros();
    expect(section.getByText("No WSL distros yet")).toBeTruthy();
    expect(section.getByText(/wsl --install Ubuntu/)).toBeTruthy();
  }, 30_000);

  it("says when distros skip Quayside for Docker Engine, and forgets a distro WSL no longer has", async () => {
    const forget = answer("wsl_distro_forget", () => ({ ...initial, missing: [] }));
    const direct = { ...initial, engine: "Docker Engine", fastPath: "Ubuntu-24.04", missing: ["Ubuntu-22.04"] };
    direct.distros = direct.distros.map((d) => (d.relay ? { ...d, relay: { ...d.relay, fastPath: true } } : d));
    answer("wsl_distros", () => direct);
    const section = await renderDistros();
    expect(section.getByText(/Docker Engine in Ubuntu-24\.04 is the engine, so Quayside shares its socket at \/mnt\/wsl\/quayside\/docker\.sock/)).toBeTruthy();
    expect(section.getByText(/Docker here reaches Ubuntu-24\.04's Docker Engine directly\./)).toBeTruthy();
    const user = userEvent.setup({ delay: null });
    await user.click(section.getByRole("button", { name: "Forget Ubuntu-22.04" }));
    expect(forget).toHaveBeenCalledWith(expect.objectContaining({ name: "Ubuntu-22.04" }));
    await waitFor(() => expect(section.queryByRole("button", { name: "Forget Ubuntu-22.04" })).toBeNull());
  }, 30_000);
});
