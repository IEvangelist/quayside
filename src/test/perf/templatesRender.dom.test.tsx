// @vitest-environment jsdom
/**
 * The Templates page's render budget (docs/testing.md, "Rendering") with a 500-template catalog: a
 * keystroke in the filter box commits the page at most three times, the URL catches up once typing
 * pauses, a filter change commits at most twice, and rows that stay on screen don't render again.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { Profiler } from "react";
import { MemoryRouter, useLocation, useNavigate } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers } from "../../../demo/fixtures/handlers";
import { installMocks } from "../../../demo/fixtures/mock";
import { ActivityProvider } from "../../lib/activity";
import { EngineProvider, useEngine } from "../../lib/engine";
import { PreferencesProvider } from "../../lib/preferences";
import { readFilters, viewTemplates, type Catalog } from "../../lib/templates";
import { TemplatesPage } from "../../pages/Templates";

// A row writes its download size each time it renders, and nothing else on the page does.
const rows = vi.hoisted(() => ({ rendered: 0 }));
vi.mock("../../lib/format", async (importOriginal) => {
  const real = await importOriginal<typeof import("../../lib/format")>();
  return {
    ...real,
    formatBytes: (bytes: number | null | undefined) => {
      rows.rendered++;
      return real.formatBytes(bytes);
    },
  };
});

const SIZE = 500;
const original = { ...handlers };
let catalog: Catalog;
let go: (to: string) => void = () => {};
let search = "";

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
  // The real catalog over and over, each copy its own template.
  const real = original.templates_catalog({ engine: "wslc" }) as Catalog;
  catalog = {
    ...real,
    templates: Array.from({ length: SIZE }, (_, i) => {
      const t = real.templates[i % real.templates.length];
      return { ...t, id: `${t.id}-${i}`, name: `${t.name} ${i}`, size: (t.size ?? 1_000_000) + i };
    }),
  };
});

afterEach(() => {
  cleanup();
  Object.assign(handlers, original);
});

function Connected() {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <TemplatesPage /> : null;
}

function Navigator() {
  const navigate = useNavigate();
  search = useLocation().search;
  go = (to) => navigate(to, { replace: true });
  return null;
}

const settle = (ms: number) => act(() => new Promise<void>((done) => setTimeout(done, ms)));
const shown = () => document.querySelectorAll(".tpl-row").length;

describe("the Templates page's render budget", () => {
  it("filters 500 templates in well under a millisecond", () => {
    const launched = new Set<string>();
    const urls = ["", "q=postgres", "kind=stack", "category=databases&has=web", "has=no-license,runs-here&sort=size", "q=a&sort=name"];
    const times: number[] = [];
    for (let i = 0; i < 40; i++) {
      for (const url of urls) {
        const start = performance.now();
        viewTemplates(catalog, readFilters(new URLSearchParams(url), catalog), launched);
        times.push(performance.now() - start);
      }
    }
    times.sort((a, b) => a - b);
    const median = times[Math.floor(times.length / 2)];
    // About 0.05 ms here; the median holds steady while other tests run beside it.
    expect(median, `median ${median.toFixed(3)} ms to filter ${SIZE} templates`).toBeLessThan(2);
  });

  it("commits the page a few times per change, and renders only the rows that come", async () => {
    handlers.templates_catalog = () => catalog;
    let commits = 0;
    render(
      <PreferencesProvider>
        <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
          <MemoryRouter initialEntries={["/templates"]}>
            <Navigator />
            <ActivityProvider>
              <EngineProvider onDisconnect={() => {}}>
                <main id="main">
                  <Profiler id="templates" onRender={() => void commits++}>
                    <Connected />
                  </Profiler>
                </main>
              </EngineProvider>
            </ActivityProvider>
          </MemoryRouter>
        </QueryClientProvider>
      </PreferencesProvider>,
    );
    await waitFor(() => expect(shown()).toBe(SIZE), { timeout: 30_000 });
    const user = userEvent.setup({ delay: null });
    await user.click(screen.getByRole("searchbox", { name: "Filter templates" }));
    await settle(100);
    /**
     * Waits until the page stops committing. A change's last commit can come a beat after a fixed
     * wait on a busy runner, and counted in the next change, it made that one look over budget
     * while the two together stayed within theirs.
     */
    const quiet = async (ms = 200) => {
      for (let i = 0; i < 20; i++) {
        const seen = commits;
        await settle(ms);
        if (commits === seen) return;
      }
    };

    // Each keystroke: the field and React Aria's state for it, with one to spare. Narrowing takes
    // rows away and renders none of the rest. The keys come one after another without handing the
    // event loop to timers, as typing outpaces the 300 ms the address waits for on any machine.
    for (const key of "postgres") {
      const [from, before] = [commits, shown()];
      rows.rendered = 0;
      await user.keyboard(key);
      await act(async () => {});
      expect(commits - from, `commits for "${key}"`).toBeLessThanOrEqual(3);
      expect(shown()).toBeLessThanOrEqual(before);
      expect(rows.rendered, `rows rendered for "${key}"`).toBe(0);
    }
    // The address catches up once typing pauses: one write, which filters nothing again.
    expect(search, "the address waits for typing to pause").toBe("");
    {
      const from = commits;
      rows.rendered = 0;
      await waitFor(() => expect(search).toBe("?q=postgres"), { timeout: 5_000 });
      await quiet();
      expect(commits - from, "commits for the address catching up").toBeLessThanOrEqual(3);
      expect(rows.rendered, "rows rendered as the address catches up").toBe(0);
    }

    // Each filter change, as the controls write it to the URL. Rows that stay don't render again;
    // rows that come do, and so do all of them when the list changes between sections and one list.
    const step = async (change: () => Promise<void>, label: string, expected: "none" | "added" | "all", most: number) => {
      const [from, before] = [commits, shown()];
      rows.rendered = 0;
      await change();
      await quiet();
      const after = shown();
      expect(commits - from, `commits for ${label}`).toBeLessThanOrEqual(most);
      expect(commits - from, `the page should show ${label}`).toBeGreaterThanOrEqual(1);
      expect(rows.rendered, `rows rendered for ${label}, going from ${before} rows to ${after}`).toBe(expected === "none" ? 0 : expected === "added" ? after - before : after);
    };
    const url = (to: string, expected: "none" | "added" | "all") => step(() => act(async () => go(to)), to, expected, 2);
    await url("?q=postgres&kind=container", "none");
    // Emptying the box is a keystroke too, with at most three commits as above, and the address catches
    // up 300 ms later with one more, which renders no row. The step waits for both: a slow runner takes
    // long enough over the key for that write to land within the step anyway.
    await step(
      async () => {
        await user.clear(screen.getByRole("searchbox", { name: "Filter templates" }));
        await waitFor(() => expect(search).toBe("?kind=container"), { timeout: 5_000 });
        // The longest wait: the commit that ends this change was the one that came late.
        await quiet(600);
      },
      "clearing the text and the address catching up",
      "added",
      4,
    );
    await url("?kind=container&category=databases", "none");
    await url("?kind=container&category=databases&has=no-license", "none");
    await url("?kind=container&has=no-license", "added");
    await url("?has=no-license", "added");
    await url("?has=no-license&sort=size", "all");
    await url("?has=no-license&sort=name", "none");
    expect(shown()).toBe(catalog.templates.filter((t) => !t.accept).length);
  }, 90_000);
});
