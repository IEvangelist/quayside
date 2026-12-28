// @vitest-environment jsdom
/**
 * Resource saver in the window, over the demo's w2-resource-saver-resting world: the status bar's
 * moon, the banner with Wake Now, and Settings > Resource saver.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";

beforeAll(async () => {
  vi.stubGlobal("ResizeObserver", class {
    observe() {}
    unobserve() {}
    disconnect() {}
  });
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
  HTMLCanvasElement.prototype.getContext = (() => null) as typeof HTMLCanvasElement.prototype.getContext;
  window.history.replaceState(null, "", "/?scenario=w2-resource-saver-resting&flags=resource-saver");
  const { installMocks } = await import("../../demo/fixtures/mock");
  installMocks({ log: true });
  // The status bar and Settings pull in most of the app; load them once, outside each test's time.
  await Promise.all([import("../components/Activity"), import("../pages/Settings")]);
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

describe("a resting engine in the window", () => {
  it("shows a moon in the status bar and a banner whose Wake Now wakes it", async () => {
    const { StatusBar } = await import("../components/Activity");
    const { RestingBanner } = await import("../components/ResourceSaver");
    const { useResourceSaverBridge } = await import("../lib/resourceSaver");
    function Bridge() {
      useResourceSaverBridge();
      return null;
    }
    const view = render(
      await providers(
        <>
          <Bridge />
          <RestingBanner />
          <StatusBar activityOpen={false} onActivityOpenChange={() => {}} />
        </>,
        "/containers",
      ),
    );
    await waitFor(() => expect(view.container.querySelector(".saver-bar")?.textContent).toMatch(/Docker Engine is resting/), { timeout: 5_000 });
    expect(view.container.querySelector(".saver-bar")?.textContent).toMatch(/after 10 minutes idle and freed 1\.4 GB\. Lists show what it had then/);
    const status = screen.getByRole("contentinfo", { name: "Status" });
    expect(status.querySelector(".statusbar-item")?.textContent).toMatch(/Docker Engine .* · Resting$/);

    await userEvent.setup({ delay: null }).click(screen.getByRole("button", { name: "Wake Now" }));
    await waitFor(() => expect(view.container.querySelector(".saver-bar")).toBeNull(), { timeout: 5_000 });
    expect(sent("engine_wake")).toHaveLength(1);
    expect(sent("engine_wake")[0].args).toEqual({ engine: "docker" });
    expect(status.querySelector(".statusbar-item")?.textContent).not.toMatch(/Resting/);
    view.unmount();
  }, 60_000);

  it("lists each engine's idle time in Settings, and saves a new one", async () => {
    const { SettingsPage } = await import("../pages/Settings");
    const { useEngine } = await import("../lib/engine");
    // The app shows its pages once an engine is connected (App.tsx's Workspace), and so does this.
    function Connected() {
      const { phase, active } = useEngine();
      return phase === "ready" && active ? <SettingsPage /> : null;
    }
    const view = render(await providers(<Connected />, "/settings?section=resource-saver"));
    const section = await waitFor(() => {
      const el = document.getElementById("settings-resource-saver");
      if (!el || !within(el).queryByRole("radiogroup", { name: "Rest Docker Engine after" })) throw new Error("not yet");
      return el;
    }, { timeout: 10_000 });
    expect(within(section).getByText(/Stops its WSL distro, Ubuntu-24\.04, when nothing else runs in it/)).toBeTruthy();
    expect(within(section).getByRole("radiogroup", { name: "Rest WSL Containers after" })).toBeTruthy();
    await userEvent.setup({ delay: null }).click(within(within(section).getByRole("radiogroup", { name: "Rest Docker Engine after" })).getByRole("radio", { name: "30 min" }));
    await waitFor(() => expect(sent("resource_saver_set").at(-1)?.args).toMatchObject({ settings: { minutes: { docker: 30 } } }));
    expect(within(section).getByRole("switch", { name: "Stay awake while Watch follows an app" })).toBeTruthy();
    view.unmount();
  }, 60_000);

  it("names the program that woke the engine, and says how long waking took", async () => {
    const { useResourceSaverBridge } = await import("../lib/resourceSaver");
    const { RestingBanner } = await import("../components/ResourceSaver");
    const { useActivity } = await import("../lib/activity");
    const { invoke } = await import("@tauri-apps/api/core");
    type View = import("../lib/resourceSaver").SaverView;
    function Notices() {
      useResourceSaverBridge();
      const { notices } = useActivity();
      return (
        <>
          <RestingBanner />
          <ul>
            {notices.map((n) => (
              <li key={n.id}>{`${n.title}${n.description ? `: ${n.description}` : ""}`}</li>
            ))}
          </ul>
        </>
      );
    }
    const view = render(await providers(<Notices />, "/containers"));
    const now = await invoke<View>("resource_saver_status");
    const at = (phase: "resting" | "waking" | "awake", waker: string | null): View => ({ ...now, active: { ...now.active!, phase, waker } });
    const emit = (payload: View) => invoke("plugin:event|emit", { event: "resource-saver://changed", payload });
    // The banner shows the resting view once the bridge listens, as a Docker client finds it.
    await waitFor(
      async () => {
        await emit(at("resting", null));
        expect(view.container.querySelector(".saver-bar")?.textContent).toMatch(/Docker Engine is resting/);
      },
      { timeout: 10_000 },
    );
    await emit(at("waking", "docker"));
    await emit({ ...at("awake", "docker"), lastWake: { engine: "docker", atMs: Date.now(), tookMs: 4_100, by: "docker", budgetMs: 5_000 } });
    await waitFor(() => expect(view.container.textContent).toContain("Docker Engine is awake: It woke in 4.1 s for docker."));
    expect(view.container.textContent).toContain("Waking Docker Engine for docker");
    view.unmount();
  }, 60_000);
});
