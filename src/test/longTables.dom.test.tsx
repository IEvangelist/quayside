// @vitest-environment jsdom
/**
 * A table past VIRTUALIZE_PAST rows (src/lib/list.tsx) renders only the rows in view through React
 * Aria's virtualizer, and still works as a whole table: it says how many rows it has, the keyboard
 * reaches rows that weren't on screen, and selecting and sorting cover every row. The Volumes page
 * with 501 volumes, as the demo's `dialogs-many` scenario has.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import type { Handler } from "../../demo/fixtures/handlers";
import type { Volume } from "../lib/api";

let handlers: Record<string, Handler>;
let Page: () => ReactNode;

const COUNT = 501;
const volumes: Volume[] = Array.from({ length: COUNT }, (_, i) => ({ name: `${i.toString(16).padStart(4, "0")}${"ab".repeat(30)}`, driver: "local", mountpoint: `/var/lib/docker/volumes/${i}/_data`, createdAt: null }));
// The page sorts by name the way sortBy does, and shows an anonymous volume's first 12 characters.
const order = volumes.map((v) => v.name).sort(new Intl.Collator(undefined, { numeric: true, sensitivity: "base" }).compare);
const first = order[0].slice(0, 12);
const last = order[COUNT - 1].slice(0, 12);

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
  // React Aria's virtualizer renders every row in a test unless elements have a size, and jsdom lays
  // nothing out. A table frame as wide as a window and as tall as its rows: the page scrolls it, so
  // the window's 768 px decide which rows are in view.
  const frame = (el: HTMLElement, size: number) => (el.classList.contains("table-frame") ? size : 0);
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get() { return frame(this as HTMLElement, 1200); } });
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get() { return frame(this as HTMLElement, 40 * (COUNT + 1)); } });

  const { installMocks } = await import("../../demo/fixtures/mock");
  installMocks();
  handlers = (await import("../../demo/fixtures/handlers")).handlers;
  handlers.volumes_list = () => volumes.map((v) => ({ ...v }));
  const { ActivityProvider } = await import("../lib/activity");
  const { EngineProvider, useEngine } = await import("../lib/engine");
  const { PreferencesProvider } = await import("../lib/preferences");
  const { UiProvider } = await import("../lib/ui");
  const { VolumesPage } = await import("../pages/Resources");

  function Connected() {
    const { phase, active } = useEngine();
    return phase === "ready" && active ? <VolumesPage /> : null;
  }
  Page = () => (
    <PreferencesProvider>
      <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
        <MemoryRouter initialEntries={["/volumes"]}>
          <ActivityProvider>
            <EngineProvider>
              <UiProvider>
                <main id="main">
                  <Connected />
                </main>
              </UiProvider>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>
  );
}, 60_000);

afterEach(cleanup);
afterAll(() => {
  delete (HTMLElement.prototype as { clientWidth?: number }).clientWidth;
  delete (HTMLElement.prototype as { clientHeight?: number }).clientHeight;
});

/** The page, once the virtualizer has loaded and the first rows are in. */
async function open() {
  render(<Page />);
  const grid = await screen.findByRole("grid", { name: "Volumes" }, { timeout: 20_000 });
  await act(() => vi.dynamicImportSettled());
  await waitFor(() => expect(within(grid).getByRole("row", { name: new RegExp(first) })).toBeTruthy(), { timeout: 20_000 });
  return grid;
}

const bodyRows = (grid: HTMLElement) => within(grid).getAllByRole("row").filter((r) => r.getAttribute("aria-rowindex") !== "1");

describe("a table of 501 volumes", () => {
  it("renders only the rows in view, and says how many there are", async () => {
    const grid = await open();
    expect(grid.getAttribute("aria-rowcount"), "every row and the header").toBe(String(COUNT + 1));
    const rows = bodyRows(grid);
    expect(rows.length, `${rows.length} rows in the page`).toBeLessThan(40);
    expect(rows[0].getAttribute("aria-rowindex")).toBe("2");
    expect(within(grid).queryByRole("row", { name: new RegExp(last) }), "the last row isn't in view").toBeNull();
  }, 60_000);

  it("reaches the last row and comes back from the keyboard", async () => {
    const grid = await open();
    const user = userEvent.setup();
    act(() => bodyRows(grid)[0].focus());
    await user.keyboard("{End}");
    await waitFor(() => expect(document.activeElement?.getAttribute("aria-rowindex")).toBe(String(COUNT + 1)));
    expect(document.activeElement?.textContent).toContain(last);
    await user.keyboard("{ArrowUp}");
    await waitFor(() => expect(document.activeElement?.getAttribute("aria-rowindex")).toBe(String(COUNT)));
    await user.keyboard("{Home}");
    await waitFor(() => expect(document.activeElement?.getAttribute("aria-rowindex")).toBe("2"));
    expect(document.activeElement?.textContent).toContain(first);
  }, 60_000);

  it("selects every row, in view or not", async () => {
    await open();
    fireEvent.click(screen.getByRole("checkbox", { name: "Select all volumes" }));
    await waitFor(() => expect(screen.getByRole("toolbar").textContent).toContain(`${COUNT} volumes selected`));
  }, 60_000);

  it("sorts every row, not only the ones in view", async () => {
    const grid = await open();
    const user = userEvent.setup();
    await user.click(within(grid).getByRole("columnheader", { name: /^Name/ }));
    await waitFor(() => expect(bodyRows(grid)[0].textContent).toContain(last));
    expect(within(grid).getByRole("columnheader", { name: /^Name/ }).getAttribute("aria-sort")).toBe("descending");
  }, 60_000);
});
