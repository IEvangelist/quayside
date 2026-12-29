// @vitest-environment jsdom
/**
 * The Windows containers page over the demo's w3-windows-containers-setup world: what Set Up
 * changes, said before anything runs; Hyper-V joining that list when it's ticked; and the timeline
 * as Set Up runs through to Windows' restart.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";

beforeAll(async () => {
  document.documentElement.dataset.platform = "windows";
  vi.stubGlobal("ResizeObserver", class {
    observe() {}
    unobserve() {}
    disconnect() {}
  });
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
  window.history.replaceState(null, "", "/?scenario=w3-windows-containers-setup&flags=windows-containers");
  const { installMocks } = await import("../../demo/fixtures/mock");
  installMocks({ log: true });
  await import("../pages/WindowsContainers");
}, 60_000);

afterAll(cleanup);

async function providers(children: ReactNode, path: string) {
  const { ActivityProvider } = await import("../lib/activity");
  const { EngineProvider } = await import("../lib/engine");
  const { PreferencesProvider } = await import("../lib/preferences");
  const { UiProvider } = await import("../lib/ui");
  const { UpdatesProvider } = await import("../lib/updates");
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return (
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={[path]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <UpdatesProvider>
                <UiProvider>{children}</UiProvider>
              </UpdatesProvider>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>
  );
}

const sent = (cmd: string) => (window.__quaysideIpc ?? []).filter((c) => c.cmd === cmd);

describe("setting up Windows containers", () => {
  it("says what Set Up changes first, adds Hyper-V when it's ticked, and runs the timeline to Windows' restart", async () => {
    const { WindowsContainersPage } = await import("../pages/WindowsContainers");
    const user = userEvent.setup({ delay: null });
    const view = render(await providers(<WindowsContainersPage />, "/windows-containers"));

    const card = await screen.findByRole("region", { name: "What Set Up changes" }, { timeout: 10_000 });
    const changes = within(card).getAllByRole("listitem").map((li) => li.textContent);
    expect(changes).toContain("Turn on Windows' Containers feature.AdministratorRestart");
    expect(changes.some((c) => c?.startsWith("Download Docker ") && !c.includes("Administrator"))).toBe(true);
    expect(within(card).queryByText(/Turn on Hyper-V/)).toBeNull();
    expect(screen.getByText(/Not set up: Set Up makes the changes below/)).toBeTruthy();

    const timeline = screen.getByRole("list", { name: "Setting up Windows containers" });
    expect(within(timeline).getAllByRole("button").map((b) => b.querySelector(".trace-step-title")?.textContent)).toEqual([
      "Windows edition",
      "Containers feature",
      "Hyper-V (optional)",
      "Docker's Windows engine",
      "Engine service",
    ]);
    // A step opens to the facts Quayside read, not commands to copy.
    await user.click(within(timeline).getByRole("button", { name: /Windows edition/ }));
    const facts = timeline.querySelector<HTMLElement>("dl.win-facts")!;
    expect(facts.getAttribute("aria-label")).toBe("What Quayside read for Windows edition");
    expect(within(facts).getByText("Windows 11 Pro")).toBeTruthy();
    expect(within(timeline).queryByRole("button", { name: "Copy command" })).toBeNull();

    await user.click(within(card).getByRole("checkbox", { name: /Also turn on Hyper-V/ }));
    expect(within(card).getByText("Turn on Hyper-V, so containers can use Hyper-V isolation.")).toBeTruthy();

    await user.click(within(card).getByRole("button", { name: "Set Up" }));
    await waitFor(() => expect(sent("windows_engine_setup")).toHaveLength(1));
    expect(sent("windows_engine_setup")[0].args).toMatchObject({ hyperv: true });
    await waitFor(() => expect(screen.queryByRole("region", { name: "What Set Up changes" })).toBeNull());

    await screen.findByRole("button", { name: "Restart Windows…" }, { timeout: 15_000 });
    expect(screen.getByText(/Restart needed: Restart Windows to finish turning on its Containers feature/)).toBeTruthy();
    const summaries = [...timeline.querySelectorAll(".trace-step-summary")].map((s) => s.textContent);
    expect(summaries.filter((s) => s === "Turned on. Windows restarts to finish.")).toHaveLength(2);
    view.unmount();
  }, 60_000);
});
