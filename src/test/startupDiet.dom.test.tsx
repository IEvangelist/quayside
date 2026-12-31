// @vitest-environment jsdom
/**
 * What the first paint leaves out (docs/specs/startup-diet.md): the Activity panel, the MCP
 * confirmation dialog, the no-results art and the command palette's commands load after startup, and
 * nobody waits on them or loses what they typed. Each of their chunks is held back here until the
 * test lets it go, so the tests see the moment before it arrives.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState, type ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import type { McpPrompt } from "../lib/api";

const chunks = vi.hoisted(() => {
  const held = () => {
    let release = () => {};
    const gate = new Promise<void>((resolve) => (release = resolve));
    return { asked: false, gate, release: () => release() };
  };
  return { panel: held(), dialog: held(), art: held(), palette: held() };
});
vi.mock("../components/ActivityPanel", async (original) => {
  chunks.panel.asked = true;
  await chunks.panel.gate;
  return original();
});
vi.mock("../components/McpConfirmDialog", async (original) => {
  chunks.dialog.asked = true;
  await chunks.dialog.gate;
  return original();
});
vi.mock("../components/NoResultsArt", async (original) => {
  chunks.art.asked = true;
  await chunks.art.gate;
  return original();
});
vi.mock("../components/PaletteBody", async (original) => {
  chunks.palette.asked = true;
  await chunks.palette.gate;
  return original();
});

beforeAll(async () => {
  vi.stubGlobal("ResizeObserver", class {
    observe() {}
    unobserve() {}
    disconnect() {}
  });
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
  const { installMocks } = await import("../../demo/fixtures/mock");
  installMocks();
}, 60_000);

afterEach(cleanup);

/** Loading a chunk means transforming its module, which a PC busy with builds can take seconds over. */
const LOADING = { timeout: 10_000 };

describe("an agent's request", () => {
  it("arrives before the dialog has loaded, waits for it, and shows the moment it does", async () => {
    const { McpConfirm } = await import("../components/McpConfirm");
    const { PreferencesProvider } = await import("../lib/preferences");
    const { emit } = await import("@tauri-apps/api/event");
    const { whenListening } = await import("../../demo/fixtures/plumbing");
    render(
      <PreferencesProvider>
        <McpConfirm />
      </PreferencesProvider>,
    );
    expect(chunks.dialog.asked).toBe(false);

    await whenListening("mcp://confirm");
    const prompt: McpPrompt = {
      id: 41,
      client: "Visual Studio Code",
      tool: "restart_container",
      title: "Restart shop-web-1",
      detail: "Stops and starts the container shop-web-1 on WSL Containers. Its logs and data are kept.",
      destructive: false,
      engine: "wslc",
      expiresMs: Date.now() + 10 * 60_000,
    };
    await act(() => emit("mcp://confirm", prompt));
    // The request is kept and its dialog asked for at once, but the dialog is still on its way.
    await waitFor(() => expect(chunks.dialog.asked).toBe(true), LOADING);
    expect(screen.queryByRole("alertdialog")).toBeNull();

    act(() => chunks.dialog.release());
    const dialog = await screen.findByRole("alertdialog", { name: "Restart shop-web-1" }, LOADING);
    expect(dialog.textContent).toContain("Visual Studio Code is asking through Quayside's MCP server.");
    const deny = within(dialog).getByRole("button", { name: "Deny" });
    await waitFor(() => expect(document.activeElement).toBe(deny), LOADING);
  });
});

async function providers(children: ReactNode) {
  const { ActivityProvider } = await import("../lib/activity");
  const { EngineProvider } = await import("../lib/engine");
  const { PreferencesProvider } = await import("../lib/preferences");
  const { UiProvider } = await import("../lib/ui");
  const { UpdatesProvider } = await import("../lib/updates");
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return (
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={["/containers"]}>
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

describe("the Activity panel", () => {
  it("opens on the first press while it's still loading, and at once after that", async () => {
    const { StatusBar } = await import("../components/Activity");
    function Bar() {
      const [open, setOpen] = useState(false);
      return <StatusBar activityOpen={open} onActivityOpenChange={setOpen} />;
    }
    render(await providers(<Bar />));
    const user = userEvent.setup({ delay: null });
    const button = await screen.findByRole("button", { name: "Activity and notifications" }, LOADING);

    await user.click(button);
    // One press is enough: the panel opens when it arrives, not empty before it.
    await waitFor(() => expect(chunks.panel.asked).toBe(true), LOADING);
    expect(document.querySelector(".popover-activity")).toBeNull();
    expect(screen.queryByRole("dialog", { name: "Activity" })).toBeNull();
    act(() => chunks.panel.release());
    const panel = await screen.findByRole("dialog", { name: "Activity" }, LOADING);
    expect(within(panel).getByRole("tab", { name: "Activity" })).toBeTruthy();
    expect(within(panel).getByText("Pulls and engine setup show their progress here.")).toBeTruthy();

    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Activity" })).toBeNull());
    await user.click(button);
    expect(screen.getByRole("dialog", { name: "Activity" })).toBeTruthy();
  }, 60_000);
});

describe("an empty list", () => {
  it("shows its illustration, quip and fact together, and in the same frame once the art has loaded", async () => {
    const { NoResults } = await import("../components/NoResults");
    const first = render(<NoResults what="containers" query="zz-nothing" fact="No containers match “zz-nothing”." onClear={() => {}} />);
    // Until the art arrives there's nothing, rather than the fact without its picture.
    await waitFor(() => expect(chunks.art.asked).toBe(true), LOADING);
    expect(first.container.innerHTML).toBe("");
    act(() => chunks.art.release());
    const yard = await screen.findByRole("status", {}, LOADING);
    expect(yard.querySelector("svg.no-results-art")).not.toBeNull();
    expect(yard.querySelector(".no-results-quip")?.textContent).toBeTruthy();
    expect(yard.querySelector(".no-results-fact")?.textContent).toBe("No containers match “zz-nothing”.");
    cleanup();

    const again = render(<NoResults what="images" query="redis" fact="No images match “redis”." />);
    expect(again.container.querySelector("svg.no-results-art")).not.toBeNull();
    expect(again.container.querySelector(".no-results-fact")?.textContent).toBe("No images match “redis”.");
  });
});

describe("the command palette", () => {
  it("keeps what's typed before its commands have loaded, and searches for it once they have", async () => {
    const { CommandPalette } = await import("../components/CommandPalette");
    const { useUi } = await import("../lib/ui");
    function Open() {
      const { setPaletteOpen } = useUi();
      return <button onClick={() => setPaletteOpen(true)}>Open the palette</button>;
    }
    render(await providers(<><Open /><CommandPalette /></>));
    const user = userEvent.setup({ delay: null });
    await user.click(await screen.findByRole("button", { name: "Open the palette" }, LOADING));
    await waitFor(() => expect(chunks.palette.asked).toBe(true), LOADING);
    await screen.findByRole("dialog", { name: "Command palette" }, LOADING);
    expect(screen.queryByRole("searchbox")).toBeNull();

    await user.keyboard("Turm{Backspace}n");
    // A key the palette keeps is spent: a search field that appears before its character lands
    // mustn't take it too.
    const key = new KeyboardEvent("keydown", { key: "s", bubbles: true, cancelable: true });
    act(() => void document.body.dispatchEvent(key));
    expect(key.defaultPrevented, "the kept key is spent").toBe(true);
    act(() => chunks.palette.release());
    const search = await screen.findByRole("searchbox", { name: "Search commands" }, LOADING);
    expect((search as HTMLInputElement).value).toBe("Turns");
  }, 60_000);
});

describe("a part loaded after startup", () => {
  // Last in the file: it swaps the idle callback for one it runs by hand, and puts the globals back after.
  it("waits for Quayside to be idle, loads at once when it's needed, and tries again after a failed load", async () => {
    const idle: (() => void)[] = [];
    vi.stubGlobal("requestIdleCallback", (run: () => void) => idle.push(run));
    vi.stubGlobal("cancelIdleCallback", () => {});
    try {
      const { afterStartup } = await import("../components/afterStartup");
      function Probe({ needed, part }: { needed: boolean; part: ReturnType<typeof afterStartup<string>> }) {
        return <span>{part.useLoaded(needed) ?? "not yet"}</span>;
      }
      const later = vi.fn(() => Promise.resolve("loaded when idle"));
      const preloaded = afterStartup(later);
      render(<Probe needed={false} part={preloaded} />);
      expect(later).not.toHaveBeenCalled();
      act(() => idle.splice(0).forEach((run) => run()));
      expect(later).toHaveBeenCalledTimes(1);
      expect(await screen.findByText("loaded when idle")).toBeTruthy();
      cleanup();

      let fail = true;
      const flaky = vi.fn(() => (fail ? Promise.reject(new Error("chunk missing")) : Promise.resolve("loaded when needed")));
      const onDemand = afterStartup(flaky);
      const view = render(<Probe needed part={onDemand} />);
      expect(flaky).toHaveBeenCalledTimes(1);
      await act(() => new Promise((settled) => setTimeout(settled, 0)));
      expect(screen.getByText("not yet")).toBeTruthy();
      fail = false;
      view.rerender(<Probe needed={false} part={onDemand} />);
      view.rerender(<Probe needed part={onDemand} />);
      expect(await screen.findByText("loaded when needed")).toBeTruthy();
      expect(flaky).toHaveBeenCalledTimes(2);
    } finally {
      vi.unstubAllGlobals();
    }
  });
});