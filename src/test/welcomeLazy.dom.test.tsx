// @vitest-environment jsdom
/**
 * The welcome page loads only when it shows (docs/performance.md#budgets): a launch with an engine to
 * use never asks for its code, and a launch without one asks for it once the engines are known,
 * showing the page the moment it arrives. Its chunk is held back here until the test lets it go.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers } from "../../demo/fixtures/handlers";

const welcome = vi.hoisted(() => {
  let release = () => {};
  const gate = new Promise<void>((resolve) => (release = resolve));
  return { asked: false, gate, release: () => release() };
});
vi.mock("../pages/Welcome", async (original) => {
  welcome.asked = true;
  await welcome.gate;
  return original();
});

beforeAll(async () => {
  class Inert {
    observe() {}
    unobserve() {}
    disconnect() {}
    takeRecords() {
      return [];
    }
  }
  vi.stubGlobal("ResizeObserver", Inert);
  vi.stubGlobal("IntersectionObserver", Inert);
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, onchange: null, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {}, dispatchEvent: () => false }));
  HTMLCanvasElement.prototype.getContext = (() => null) as typeof HTMLCanvasElement.prototype.getContext;
  Element.prototype.scrollTo = () => {};
  Element.prototype.scrollIntoView = () => {};
  const { installMocks } = await import("../../demo/fixtures/mock");
  installMocks();
}, 60_000);

const original = { ...handlers };
afterEach(() => {
  cleanup();
  Object.assign(handlers, original);
});

/** Loading a chunk means transforming its module, which a PC busy with builds can take seconds over. */
const LOADING = { timeout: 15_000 };

async function launch() {
  const { App } = await import("../App");
  const { ActivityProvider } = await import("../lib/activity");
  const { EngineProvider } = await import("../lib/engine");
  const { PreferencesProvider } = await import("../lib/preferences");
  const { UiProvider } = await import("../lib/ui");
  const { UpdatesProvider } = await import("../lib/updates");
  const { ContextMenuProvider } = await import("../lib/contextMenu");
  render(
    <PreferencesProvider>
      <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
        <MemoryRouter initialEntries={["/containers"]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <UpdatesProvider>
                <UiProvider>
                  <ContextMenuProvider>
                    <App />
                  </ContextMenuProvider>
                </UiProvider>
              </UpdatesProvider>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>,
  );
}

describe("the welcome page", () => {
  // First in the file: once a launch has asked for the page, its module stays loaded.
  it("isn't loaded by a launch that has an engine to use", async () => {
    await launch();
    await waitFor(() => expect(document.querySelector(".shell")).not.toBeNull(), LOADING);
    await screen.findByRole("navigation", {}, LOADING);
    await act(() => new Promise((settled) => setTimeout(settled, 300)));
    expect(welcome.asked).toBe(false);
  }, 60_000);

  it("loads once a launch finds no engine to use, and shows the moment it arrives", async () => {
    const { engines } = original.engines_bootstrap({}) as { engines: unknown[] };
    handlers.engines_bootstrap = () => ({ engines, active: null });
    await launch();
    await waitFor(() => expect(welcome.asked).toBe(true), LOADING);
    expect(document.querySelector(".shell")).toBeNull();
    expect(document.querySelector(".welcome")).toBeNull();

    act(() => welcome.release());
    expect(await screen.findByRole("heading", { level: 1, name: /container engine/ }, LOADING)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Check Again" })).toBeTruthy();
  }, 60_000);
});
