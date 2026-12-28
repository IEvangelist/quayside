// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import { installMocks } from "../../demo/fixtures/mock";
import { ActivityProvider } from "../lib/activity";
import { EngineProvider, useEngine } from "../lib/engine";
import { PreferencesProvider } from "../lib/preferences";
import { UiProvider } from "../lib/ui";
import { UpdatesProvider } from "../lib/updates";
import { SettingsPage } from "../pages/Settings";
import { sectionModules, useSettingsSections } from "../settings/registry";
import type { SettingsSection } from "../settings/types";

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
  // jsdom has no canvas; the pages that draw on one draw nothing here.
  HTMLCanvasElement.prototype.getContext = (() => null) as typeof HTMLCanvasElement.prototype.getContext;
  installMocks();
});

afterAll(cleanup);

let shown: SettingsSection[] = [];

// The app shows its pages once an engine is connected (App.tsx's Workspace), and so does this.
function Connected() {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? (
    <>
      <Rows />
      <SettingsPage />
    </>
  ) : null;
}

function Rows() {
  shown = useSettingsSections();
  return null;
}

function renderSettings() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={["/settings"]}>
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
}

const sectionEl = (id: string) => document.getElementById(`settings-${id}`);

describe("the Settings page", () => {
  it("shows every section, and search finds a row from each", async () => {
    renderSettings();
    await waitFor(() => expect(sectionModules.filter((m) => !sectionEl(m.id)).map((m) => m.id)).toEqual([]), { timeout: 20_000 });

    // Each search is pasted in one go: typing it a key at a time renders the whole page per key,
    // which a machine busy with builds can't do inside the timeout.
    const user = userEvent.setup({ delay: null });
    const search = screen.getByRole("searchbox", { name: "Search settings" });
    for (const { id } of sectionModules) {
      const label = shown.find((s) => s.id === id)?.rows[0]?.label;
      expect(label, `a row in ${id}`).toBeTruthy();
      await user.clear(search);
      await user.paste(label!);
      expect(sectionEl(id), `${id} after searching "${label}"`).not.toBeNull();
    }

    await user.clear(search);
    await user.paste("zzzz-no-such-setting");
    expect(sectionModules.filter((m) => sectionEl(m.id))).toEqual([]);
    expect(screen.getByRole("button", { name: "Clear Search" })).toBeTruthy();
  }, 60_000);
});
