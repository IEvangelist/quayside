// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import { ActivityProvider } from "../lib/activity";
import { EngineProvider, useEngine } from "../lib/engine";
import { switchLanguage, t } from "../lib/i18n";
import { PreferencesProvider } from "../lib/preferences";

const noop = () => {};
vi.mock("../lib/ui", async (original) => ({
  ...(await original<typeof import("../lib/ui")>()),
  useUi: () => ({ confirm: async () => true, openPull: noop, setPaletteOpen: noop, setActivityOpen: noop, toggleSidebar: noop, openSignIn: noop, openBuild: noop, setShortcutsOpen: noop }),
}));

const { AppsPage } = await import("../pages/Apps");

beforeAll(() => {
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  Element.prototype.scrollIntoView = () => {};
  installMocks();
});

const original = { ...handlers };
afterEach(async () => {
  cleanup();
  Object.assign(handlers, original);
  await act(() => switchLanguage("en"));
});

function Connected() {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <AppsPage /> : null;
}

function renderApps() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={["/apps"]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <main id="main">
                <Connected />
              </main>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>,
  );
}

describe("an app's lamp while a job runs on it", () => {
  it("says what the job does, in the window's language", async () => {
    handlers.app_job = () => new Promise(() => {});
    await act(() => switchLanguage("pseudo"));
    renderApps();
    const user = userEvent.setup();
    const row = await screen.findByRole("row", { name: /shop/ }, { timeout: 5000 });
    await user.click(within(row).getByRole("button", { name: t("apps.appsTable.moreActions", "More actions for {{name}}", { name: "shop" }) }));
    await user.click(await screen.findByRole("menuitem", { name: t("apps.appsTable.pullImages", "Pull Images") }));
    // The job's title is in pseudo too, so finding it by an English title would leave the lamp as it was.
    expect(await within(row).findByText(t("apps.busy.pull", "Pull images for…"))).toBeTruthy();
  });
});
