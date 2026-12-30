// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import { policyView } from "../../demo/fixtures/features/w0-flags-policy";
import { installMocks } from "../../demo/fixtures/mock";

const HKLM = "HKLM\\SOFTWARE\\Policies\\Quayside";
const POLICY = policyView(
  {
    settings: { theme: "dark", density: { value: "comfortable", locked: false } },
    updates: { channel: "stable" },
    reporting: { endpoint: "https://collector.contoso.com/v1", headers: { Authorization: "Bearer secret" } },
  },
  HKLM,
);
const loadPolicy = vi.fn(async () => POLICY);
vi.mock("../lib/policy", async (original) => ({ ...(await original<typeof import("../lib/policy")>()), usePolicy: () => POLICY, loadPolicy }));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn() }));

const { ActivityProvider } = await import("../lib/activity");
const { EngineProvider, useEngine } = await import("../lib/engine");
const { PreferencesProvider } = await import("../lib/preferences");
const { UiProvider } = await import("../lib/ui");
const { UpdatesProvider } = await import("../lib/updates");
const { SettingsPage } = await import("../pages/Settings");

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

afterAll(cleanup);

function Connected() {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <SettingsPage /> : null;
}

const section = (id: string) => document.getElementById(`settings-${id}`)!;

describe("Settings under managed settings", () => {
  it("locks what the policy locks, skips it on Reset, and lists the policy under About", async () => {
    render(
      <PreferencesProvider>
        <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
          <MemoryRouter initialEntries={["/settings?group=general"]}>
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
    await waitFor(() => expect(section("updates")).toBeTruthy(), { timeout: 10_000 });
    const user = userEvent.setup({ delay: null });

    const updates = within(section("updates"));
    const channel = updates.getByRole("radiogroup", { name: "Update channel" });
    expect(within(channel).getAllByRole("radio").every((r) => (r as HTMLInputElement).disabled)).toBe(true);
    expect((within(channel).getByRole("radio", { name: "Stable" }) as HTMLInputElement).checked).toBe(true);
    expect(updates.getByText("Set by your organization")).toBeTruthy();
    expect(section("updates").textContent).toContain(`in ${HKLM}`);
    const mode = updates.getByRole("radiogroup", { name: "Install updates" });
    expect(within(mode).getAllByRole("radio").some((r) => (r as HTMLInputElement).disabled)).toBe(false);

    const nav = within(screen.getByRole("navigation", { name: "Settings sections" }));
    await user.click(nav.getByRole("button", { name: "Appearance" }));
    await waitFor(() => expect(section("appearance")).toBeTruthy());
    const appearance = within(section("appearance"));
    const theme = appearance.getByRole("radiogroup", { name: "Theme" });
    expect((within(theme).getByRole("radio", { name: "Dark" }) as HTMLInputElement).checked).toBe(true);
    expect(document.documentElement.dataset.theme).toBe("dark");
    expect(appearance.queryByRole("button", { name: "Reset Appearance" })).toBeNull();
    await user.click(within(appearance.getByRole("radiogroup", { name: "Density" })).getByRole("radio", { name: "Compact" }));
    await user.click(appearance.getByRole("button", { name: "Reset Appearance" }));
    expect((within(appearance.getByRole("radiogroup", { name: "Density" })).getByRole("radio", { name: "Comfortable" }) as HTMLInputElement).checked).toBe(true);
    expect((within(theme).getByRole("radio", { name: "Dark" }) as HTMLInputElement).checked).toBe(true);

    await user.click(nav.getByRole("button", { name: "About" }));
    await waitFor(() => expect(section("about")).toBeTruthy());
    const about = within(section("about"));
    expect(about.getByText("Managed by your organization")).toBeTruthy();
    await user.click(about.getByRole("button", { name: "View Policy" }));
    const dialog = within(await screen.findByRole("dialog", { name: "Managed settings" }));
    expect(dialog.getByRole("rowheader", { name: "updates.channel" })).toBeTruthy();
    expect(dialog.getAllByText(HKLM).length).toBeGreaterThan(0);
    expect(dialog.getByText("Masked")).toBeTruthy();
    expect(screen.getByRole("dialog").textContent).not.toContain("Bearer secret");
    await user.click(dialog.getByRole("button", { name: "Read Again" }));
    expect(loadPolicy).toHaveBeenCalledWith(true);
  }, 30_000);
});
