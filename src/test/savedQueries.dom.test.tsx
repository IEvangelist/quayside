// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { installMocks } from "../../demo/fixtures/mock";
import { SavedQueries, UNDO_MS } from "../components/logs/SavedQueries";
import { call } from "../lib/api";

// The demo's shop app keeps three saved queries, newest first.
const shop = { kind: "app" as const, name: "shop" };
const ALL = ["Slow checkouts", "Errors without health checks", "Worker failures"];

beforeAll(() => installMocks({ log: true }));
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

function show() {
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <SavedQueries scope={shop} query="" valid onPick={() => {}} />
    </QueryClientProvider>,
  );
}

/** The list as it reads: each query's name, and the Undo row's sentence in brackets. */
const rows = (dialog: HTMLElement) =>
  [...dialog.querySelectorAll(".saved-query")].map((li) => (li.classList.contains("saved-query-removed") ? `(${li.querySelector(".truncate")?.textContent})` : li.querySelector(".saved-query-name")?.textContent));
const calls = (cmd: string) => (window.__quaysideIpc ?? []).filter((c) => c.cmd === cmd);

async function open(user: ReturnType<typeof userEvent.setup>) {
  await user.click(await screen.findByRole("button", { name: /^Saved/ }));
  const dialog = await screen.findByRole("dialog", { name: "Saved queries for the shop app" });
  await waitFor(() => expect(rows(dialog)).toEqual(ALL));
  return dialog;
}

describe("removing a saved query (WCAG 3.3.4)", () => {
  it("leaves Undo in its place, and Undo puts it back there", async () => {
    show();
    const user = userEvent.setup();
    const dialog = await open(user);
    await user.click(within(dialog).getByRole("button", { name: "Remove Errors without health checks" }));
    await waitFor(() => expect(rows(dialog)).toEqual(["Slow checkouts", "(Removed Errors without health checks)", "Worker failures"]));
    const undo = within(dialog).getByRole("button", { name: "Undo" });
    expect(document.activeElement).toBe(undo);
    expect(undo.getAttribute("aria-describedby")).toBe(dialog.querySelector(".saved-query-removed-text")?.id);
    // The page behind the popover is hidden from assistive technology while it's open.
    expect(screen.getByRole("button", { name: /^Saved/, hidden: true }).textContent).toContain("2");

    await user.click(undo);
    await waitFor(() => expect(rows(dialog)).toEqual(ALL));
    expect(calls("log_query_restore").at(-1)?.args).toMatchObject({ query: { id: "q2", name: "Errors without health checks", scope: shop } });
    // Focus lands on the query it put back.
    expect(document.activeElement?.closest<HTMLElement>("[data-query]")?.dataset.query).toBe("q2");
  });

  it("says why when the query can't come back, as when its name was saved again", async () => {
    show();
    const user = userEvent.setup();
    const dialog = await open(user);
    await user.click(within(dialog).getByRole("button", { name: "Remove Slow checkouts" }));
    await within(dialog).findByRole("button", { name: "Undo" });
    await user.click(within(dialog).getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(rows(dialog)).toEqual(ALL));
    // Removed again, then a new query takes its name before Undo.
    await user.click(within(dialog).getByRole("button", { name: "Remove Slow checkouts" }));
    await within(dialog).findByRole("button", { name: "Undo" });
    await act(async () => {
      await call("log_query_save", { scope: shop, name: "Slow checkouts", query: "responseTime>500" });
    });
    await user.click(within(dialog).getByRole("button", { name: "Undo" }));
    expect((await within(dialog).findByRole("alert")).textContent).toBe("Slow checkouts was saved again since, so the one you removed can't come back.");
    expect(within(dialog).queryByRole("button", { name: "Undo" })).toBeNull();
    expect(document.activeElement).toBe(within(dialog).getByRole("textbox", { name: "Save the current query as" }));
  });

  it("keeps Undo for 10 seconds, and its time holds while focus or the pointer is on it", async () => {
    // Real time still passes, so Testing Library's waits work; the jumps below are on top of it.
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "Date"], shouldAdvanceTime: true });
    show();
    const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
    await user.click(await screen.findByRole("button", { name: /^Saved/ }));
    const dialog = await screen.findByRole("dialog", { name: "Saved queries for the shop app" });
    await user.click(await within(dialog).findByRole("button", { name: "Remove Worker failures" }));
    const undo = await within(dialog).findByRole("button", { name: "Undo" });
    expect(document.activeElement).toBe(undo);
    act(() => void vi.advanceTimersByTime(UNDO_MS * 3));
    expect(within(dialog).getByRole("button", { name: "Undo" })).toBeTruthy();

    // Focus moves on, and the pointer rests on the row a while: that time doesn't count either.
    act(() => within(dialog).getByRole("textbox", { name: "Save the current query as" }).focus());
    await user.hover(dialog.querySelector(".saved-query-removed")!);
    act(() => void vi.advanceTimersByTime(UNDO_MS * 2));
    await user.unhover(dialog.querySelector(".saved-query-removed")!);
    act(() => void vi.advanceTimersByTime(UNDO_MS - 1000));
    expect(within(dialog).getByRole("button", { name: "Undo" })).toBeTruthy();
    act(() => void vi.advanceTimersByTime(2000));
    expect(within(dialog).queryByRole("button", { name: "Undo" })).toBeNull();
    expect(rows(dialog).at(-1)).toBe("Errors without health checks");
  });
});
