// @vitest-environment jsdom
/**
 * The engine update notice: a toast once per release for the engine in use, with Open Settings, and
 * nothing at startup about an engine you aren't using, whose update waits in Settings and on its tile.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import { engines } from "../../demo/fixtures/world";
import { EngineSwitcher } from "../components/EngineSwitcher";
import { ActivityProvider, toastQueue } from "../lib/activity";
import { EngineProvider, useEngine } from "../lib/engine";
import { PreferencesProvider } from "../lib/preferences";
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
  installMocks();
});

const original = { ...handlers };
afterEach(() => {
  cleanup();
  Object.assign(handlers, original);
  for (const toast of toastQueue.visibleToasts) toastQueue.close(toast.key);
  localStorage.clear();
});

function Ready({ children }: { children: ReactNode }) {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <>{children}</> : null;
}

async function startUp() {
  const versions = vi.fn(original.engines_versions);
  handlers.engines_versions = versions;
  render(
    <PreferencesProvider>
      <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
        <MemoryRouter initialEntries={["/containers"]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <UpdatesProvider>
                <UiProvider>
                  <Ready>
                    <EngineSwitcher />
                  </Ready>
                </UiProvider>
              </UpdatesProvider>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>,
  );
  await screen.findByRole("button", { name: /^Engine/ }, { timeout: 10_000 });
  await waitFor(() => expect(versions).toHaveBeenCalled());
}

const notices = () => toastQueue.visibleToasts.map((t) => t.content).filter((c) => c.title.endsWith(" is available"));

describe("the engine update notice", () => {
  it("says nothing at startup about an engine that isn't in use", async () => {
    // The demo's WSL Containers is in use, and Docker Engine 28.5.2 is out.
    await startUp();
    await new Promise((done) => setTimeout(done, 200));
    expect(notices()).toEqual([]);
    expect(localStorage.getItem("quayside.engineUpdateSeen.docker")).toBeNull();
  });

  it("says once per release that the engine in use can be updated, with a way to Settings", async () => {
    handlers.engines_bootstrap = () => ({ engines, active: { kind: "docker", generation: 1 } });
    await startUp();
    await waitFor(() => expect(notices()).toHaveLength(1));
    expect(notices()[0]).toMatchObject({ title: "Docker Engine 28.5.2 is available", action: { label: "Open Settings", href: "/settings?section=engines" } });
    expect(localStorage.getItem("quayside.engineUpdateSeen.docker")).toBe("28.5.2");

    cleanup();
    for (const toast of toastQueue.visibleToasts) toastQueue.close(toast.key);
    await startUp();
    await new Promise((done) => setTimeout(done, 200));
    expect(notices()).toEqual([]);
  });
});
