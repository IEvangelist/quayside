// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { installMocks } from "../../demo/fixtures/mock";
import { ActivityProvider } from "../lib/activity";
import { EngineProvider, useEngine } from "../lib/engine";
import { switchLanguage } from "../lib/i18n";
import { PreferencesProvider } from "../lib/preferences";
import { UiProvider } from "../lib/ui";
import { UpdatesProvider } from "../lib/updates";
import { SettingsPage } from "../pages/Settings";
import { sectionModules } from "../settings/registry";
import type { SettingsSection } from "../settings/types";

/** What each ResizeObserver watches, so a test can say an element changed size. */
const observers: { callback: ResizeObserverCallback; targets: Element[] }[] = [];
const resize = (el: Element) => observers.filter((o) => o.targets.includes(el)).forEach((o) => o.callback([], {} as ResizeObserver));

beforeAll(() => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      #watch: { callback: ResizeObserverCallback; targets: Element[] };
      constructor(callback: ResizeObserverCallback) {
        this.#watch = { callback, targets: [] };
        observers.push(this.#watch);
      }
      observe(el: Element) {
        this.#watch.targets.push(el);
      }
      unobserve() {}
      disconnect() {
        this.#watch.targets = [];
      }
    },
  );
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
  // jsdom has no canvas; the pages that draw on one draw nothing here.
  HTMLCanvasElement.prototype.getContext = (() => null) as typeof HTMLCanvasElement.prototype.getContext;
  installMocks();
});

afterEach(cleanup);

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

/** Every section, built in page order as a search builds them, to read their rows. */
function Rows() {
  shown = sectionModules.flatMap((m) => {
    const section = m.useSection();
    return section ? [section] : [];
  });
  return null;
}

function renderSettings(entry = "/settings") {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={[entry]}>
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
  it("opens on About, shows one group at a time, and search finds a row from every section it shows", async () => {
    renderSettings();
    await waitFor(() => expect(sectionEl("about")).not.toBeNull(), { timeout: 20_000 });
    expect(sectionEl("updates")).toBeNull();

    // With every Labs flag off, the sections that wait for one have nothing to show.
    const waiting = sectionModules.filter((m) => m.flag).map((m) => m.id);
    expect(waiting).toEqual(expect.arrayContaining(["windows-containers", "resource-saver", "machines", "local-domains", "log-alerts"]));
    expect(shown.filter((s) => waiting.includes(s.id)).map((s) => s.id)).toEqual([]);

    // Each search is pasted in one go: typing it a key at a time renders the whole page per key,
    // which a machine busy with builds can't do inside the timeout.
    const user = userEvent.setup({ delay: null });
    const search = screen.getByRole("searchbox", { name: "Search settings" });
    for (const { id } of sectionModules.filter((m) => !waiting.includes(m.id))) {
      const label = shown.find((s) => s.id === id)?.rows[0]?.label;
      expect(label, `a row in ${id}`).toBeTruthy();
      await user.clear(search);
      await user.paste(label!);
      expect(sectionEl(id), `${id} after searching "${label}"`).not.toBeNull();
    }

    await user.clear(search);
    await user.paste("zzzz-no-such-setting");
    expect(sectionModules.filter((m) => sectionEl(m.id))).toEqual([]);
    // The no-results yard loads after startup, so the first empty search waits for it.
    expect(await screen.findByRole("button", { name: "Clear Search" })).toBeTruthy();
  }, 60_000);

  it("expands a group in the side list without leaving the open one, and its sections open it", async () => {
    renderSettings();
    await waitFor(() => expect(sectionEl("about")).not.toBeNull(), { timeout: 20_000 });
    const user = userEvent.setup({ delay: null });
    const nav = screen.getByRole("navigation", { name: "Settings sections" });

    await user.click(within(nav).getByRole("button", { name: "Expand Engines" }));
    expect(sectionEl("about")).not.toBeNull();
    expect(sectionEl("engines")).toBeNull();

    await user.click(within(nav).getByRole("button", { name: "WSL memory" }));
    await waitFor(() => expect(sectionEl("engines")).not.toBeNull());
    expect(sectionEl("about")).toBeNull();
    expect(within(nav).getByRole("button", { name: "Engines", current: "page" })).toBeTruthy();

    await user.click(within(nav).getByRole("button", { name: "Collapse Engines" }));
    expect(within(nav).queryByRole("button", { name: "WSL memory" })).toBeNull();
  }, 60_000);

  it("leaves out the sections whose Labs flag is off, and a search for one finds its flag in Labs", async () => {
    renderSettings("/settings?group=engines");
    await waitFor(() => expect(sectionEl("engines")).not.toBeNull(), { timeout: 20_000 });
    const user = userEvent.setup({ delay: null });
    const nav = screen.getByRole("navigation", { name: "Settings sections" });
    await user.click(within(nav).getByRole("button", { name: "Expand Networking" }));
    await user.click(within(nav).getByRole("button", { name: "Expand Developer tools" }));

    for (const id of ["windows-containers", "resource-saver", "machines"]) expect(sectionEl(id), id).toBeNull();
    for (const name of ["Windows containers", "Resource saver", "Linux machines", "Local domains", "Alert rules"]) expect(within(nav).queryByRole("button", { name }), name).toBeNull();
    for (const name of ["Remote engines", "WSL memory", "Docker API", "Network", "Logs"]) expect(within(nav).getByRole("button", { name }), name).toBeTruthy();

    await user.click(screen.getByRole("searchbox", { name: "Search settings" }));
    await user.paste("Resource saver");
    await waitFor(() => expect(document.getElementById("labs-flag-resource-saver")).not.toBeNull());
    expect(sectionEl("resource-saver")).toBeNull();
    expect(within(nav).getByRole("button", { name: "Labs" })).toBeTruthy();
  }, 60_000);

  it("opens Labs at the flag when a link names a section whose flag is off", async () => {
    const rect = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      const y = this.id === "labs-flag-resource-saver" ? 700 : 0;
      return { x: 0, y, top: y, left: 0, right: 0, bottom: y, width: 0, height: 0, toJSON: () => ({}) } as DOMRect;
    });
    const scrolls: ScrollToOptions[] = [];
    const scrollTo = vi.fn((options?: ScrollToOptions | number) => void (typeof options === "object" && scrolls.push(options)));
    Object.defineProperty(HTMLElement.prototype, "scrollTo", { value: scrollTo, configurable: true, writable: true });
    try {
      renderSettings("/settings?section=resource-saver");
      await waitFor(() => expect(scrolls).toContainEqual({ top: 684, behavior: "smooth" }), { timeout: 20_000 });
      const nav = screen.getByRole("navigation", { name: "Settings sections" });
      expect(within(nav).getByRole("button", { name: "Labs", current: "page" })).toBeTruthy();
      expect(sectionEl("labs")).not.toBeNull();
      expect(sectionEl("engines")).toBeNull();
    } finally {
      rect.mockRestore();
      delete (HTMLElement.prototype as { scrollTo?: unknown }).scrollTo;
    }
  }, 60_000);

  it("keeps a deep-linked section in place while sections above it grow, until the user scrolls", async () => {
    // jsdom lays nothing out: Registries' top is what `top` says, and the pane records where it's sent.
    let top = 900;
    const rect = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      const y = this.id === "settings-registries" ? top : 0;
      return { x: 0, y, top: y, left: 0, right: 0, bottom: y, width: 0, height: 0, toJSON: () => ({}) } as DOMRect;
    });
    const scrolls: ScrollToOptions[] = [];
    const scrollTo = vi.fn((options?: ScrollToOptions | number) => void (typeof options === "object" && scrolls.push(options)));
    Object.defineProperty(HTMLElement.prototype, "scrollTo", { value: scrollTo, configurable: true, writable: true });
    try {
      renderSettings("/settings?section=registries");
      await waitFor(() => expect(scrolls).toEqual([{ top: 884, behavior: "smooth" }]), { timeout: 20_000 });

      // About's update history arrives after the page scrolled and pushes Registries down.
      top = 1050;
      resize(document.querySelector(".settings-sections")!);
      expect(scrolls.at(-1)).toEqual({ top: 1034, behavior: "auto" });

      // Once the user scrolls on their own, the page stays where they put it.
      document.getElementById("main")!.dispatchEvent(new Event("wheel"));
      top = 1200;
      resize(document.querySelector(".settings-sections")!);
      expect(scrolls).toHaveLength(2);
    } finally {
      rect.mockRestore();
      delete (HTMLElement.prototype as { scrollTo?: unknown }).scrollTo;
    }
  }, 60_000);

  it("keeps the Language row a search found after it switches the language", async () => {
    renderSettings();
    await waitFor(() => expect(sectionEl("about")).not.toBeNull(), { timeout: 20_000 });
    const user = userEvent.setup({ delay: null });
    await user.click(screen.getByRole("searchbox", { name: "Search settings" }));
    await user.paste("lang");
    await waitFor(() => expect(document.querySelector(".language-picker")).not.toBeNull());
    try {
      // In the pseudo-locale "Language" and its keywords read "[Ļåñĝûåĝé…]", which "lang" doesn't match.
      await act(() => switchLanguage("pseudo"));
      expect(document.querySelector(".language-picker")).not.toBeNull();
    } finally {
      await act(() => switchLanguage("en"));
    }
  }, 60_000);
});
