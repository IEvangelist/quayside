// @vitest-environment jsdom
/**
 * The Builds list counts a running build's time up each second. React Aria keeps a table row's cells
 * until the row's dependencies change, so the clock has to be one of them.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen } from "@testing-library/react";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import type { Handler } from "../../demo/fixtures/handlers";
import type { BuildRecord } from "../lib/api";

let handlers: Record<string, Handler>;
let Providers: (props: { children: ReactNode }) => ReactNode;

async function run(ms: number, step = 250) {
  for (let left = ms; left > 0; left -= step) {
    await act(async () => {
      await vi.advanceTimersByTimeAsync(Math.min(step, left));
    });
  }
}

beforeAll(async () => {
  class Inert {
    observe() {}
    unobserve() {}
    disconnect() {}
  }
  vi.stubGlobal("ResizeObserver", Inert);
  vi.stubGlobal("IntersectionObserver", Inert);
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
  Element.prototype.scrollTo = () => {};
  Element.prototype.scrollIntoView = () => {};
  // A wide window, so the column layout keeps the Duration column it would hide in jsdom's zero-width frame.
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 1600 });

  const { installMocks } = await import("../../demo/fixtures/mock");
  installMocks({ log: true });
  handlers = (await import("../../demo/fixtures/handlers")).handlers;
  const { ActivityProvider } = await import("../lib/activity");
  const { EngineProvider, useEngine } = await import("../lib/engine");
  const { PreferencesProvider } = await import("../lib/preferences");
  const { UiProvider } = await import("../lib/ui");
  await import("../pages/Builds");
  // UiProvider loads its dialogs once it mounts. Loaded here, before the clock is faked, none of
  // them is still loading when the test ends and its environment goes away, which Vitest counts as
  // a failure on a busy machine.
  await Promise.all([
    import("../components/PullDialog"),
    import("../components/BuildDialog"),
    import("../components/Registries"),
    import("../components/ShortcutsSheet"),
    import("../components/RunDialog"),
  ]);

  function Connected({ children }: { children: ReactNode }) {
    const { phase, active } = useEngine();
    return phase === "ready" && active ? children : null;
  }
  Providers = ({ children }) => (
    <PreferencesProvider>
      <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
        <MemoryRouter initialEntries={["/builds"]}>
          <ActivityProvider>
            <EngineProvider>
              <UiProvider>
                <main id="main">
                  <Connected>{children}</Connected>
                </main>
              </UiProvider>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>
  );
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "setImmediate", "clearImmediate", "Date", "requestAnimationFrame", "cancelAnimationFrame"] });
}, 60_000);

afterEach(cleanup);
afterAll(() => vi.useRealTimers());

describe("Builds list", () => {
  it("counts a running build's time up while the page is open", async () => {
    const { BuildsPage } = await import("../pages/Builds");
    const [template] = handlers.builds_list({}) as BuildRecord[];
    const running: BuildRecord = { ...template, id: "running-build", status: "running", startedMs: Date.now() - 5_000, finishedMs: null, error: null };
    // The same record on every call, as a build whose progress hasn't moved: only the clock changes.
    handlers.builds_list = () => [running];
    render(
      <Providers>
        <BuildsPage />
      </Providers>,
    );
    await run(1_500);
    const row = () => screen.getAllByRole("row").find((r) => r.querySelector(".num.muted"));
    const time = () => row()?.querySelector(".num.muted")?.textContent;
    const first = time();
    expect(first, "the running build's row shows its time").toBeTruthy();
    await run(3_000);
    expect(time()).not.toBe(first);
  }, 60_000);
});
