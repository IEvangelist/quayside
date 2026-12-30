// @vitest-environment jsdom
/**
 * Accessibility gaps from the conformance report (docs/specs/a11y-gaps.md, a11y-gaps-1): one-key
 * shortcuts that can be turned off (WCAG 2.1.4), time limits that warn and extend, and
 * notifications that keep their buttons (2.2.1), and live updates that pause (2.2.2).
 */
import { focusManager, QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { useEffect, useState, type ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { installMocks } from "../../demo/fixtures/mock";
import { ActivityPanel } from "../components/ActivityPanel";
import { LiveUpdatesStatus } from "../components/LiveUpdates";
import { TimeLimitWarning } from "../components/TimeLimit";
import { ActivityProvider, useActivity } from "../lib/activity";
import { liveUpdatesPaused, pauseLiveUpdates, resumeLiveUpdates } from "../lib/liveUpdates";
import { PREFERENCES_KEY, PreferencesProvider } from "../lib/preferences";
import { usePageVisible } from "../lib/queries";
import { useShortcuts } from "../lib/shortcuts";
import type { TimeLimit } from "../lib/timeLimits";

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
  installMocks();
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  localStorage.clear();
  resumeLiveUpdates();
});

function Shortcuts({ help }: { help: () => void }) {
  useShortcuts({ help });
  return <input aria-label="Name" />;
}

describe("single-key shortcuts (WCAG 2.1.4)", () => {
  it("open the shortcuts with ? outside a text field while they're on, as they are by default", () => {
    const help = vi.fn();
    render(
      <PreferencesProvider>
        <Shortcuts help={help} />
      </PreferencesProvider>,
    );
    fireEvent.keyDown(document.body, { key: "?" });
    expect(help).toHaveBeenCalledTimes(1);
    fireEvent.keyDown(screen.getByRole("textbox", { name: "Name" }), { key: "?" });
    expect(help).toHaveBeenCalledTimes(1);
  });

  it("do nothing once turned off, while Ctrl+/ still opens the shortcuts", () => {
    localStorage.setItem(PREFERENCES_KEY, JSON.stringify({ singleKeyShortcuts: false }));
    const help = vi.fn();
    render(
      <PreferencesProvider>
        <Shortcuts help={help} />
      </PreferencesProvider>,
    );
    fireEvent.keyDown(document.body, { key: "?" });
    expect(help).not.toHaveBeenCalled();
    fireEvent.keyDown(document.body, { key: "/", ctrlKey: true });
    expect(help).toHaveBeenCalledTimes(1);
  });
});

/** A request whose deadline More Time moves, as the MCP confirmation and the approval card keep it. */
function Request({ start, onMoreTime }: { start: TimeLimit; onMoreTime: () => Promise<TimeLimit> }) {
  const [limit, setLimit] = useState(start);
  return (
    <TimeLimitWarning
      limit={limit}
      onMoreTime={async () => {
        const next = await onMoreTime();
        setLimit(next);
        return next;
      }}
    />
  );
}

const liveRegion = () => document.querySelector("[aria-live=assertive]")!;

describe("a request's time limit (WCAG 2.2.1)", () => {
  it("warns with 20 seconds left, says so once, and More Time adds 2 minutes", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    const now = Date.now();
    const onMoreTime = vi.fn(async () => ({ expiresMs: now + 150_000, moreTimeLeft: 9 }));
    render(<Request start={{ expiresMs: now + 30_000, moreTimeLeft: 10 }} onMoreTime={onMoreTime} />);
    expect(screen.queryByRole("button", { name: "More Time" })).toBeNull();
    expect(liveRegion().textContent).toBe("");

    await act(async () => void (await vi.advanceTimersByTimeAsync(10_500)));
    expect(screen.getByText("20 seconds left before this counts as Deny")).toBeTruthy();
    expect(liveRegion().textContent).toBe("Less than 20 seconds left before this counts as Deny. More Time gives it 2 more minutes.");
    await act(async () => void (await vi.advanceTimersByTimeAsync(3_000)));
    expect(screen.getByText("17 seconds left before this counts as Deny")).toBeTruthy();
    expect(liveRegion().textContent, "said once, not every second").toMatch(/^Less than 20 seconds/);

    await act(async () => void fireEvent.click(screen.getByRole("button", { name: "More Time" })));
    expect(onMoreTime).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("button", { name: "More Time" }), "2 minutes and more are left").toBeNull();
    expect(liveRegion().textContent).toMatch(/^Added 2 minutes\. It counts as Deny at /);

    // The new deadline warns in its own last 20 seconds.
    await act(async () => void (await vi.advanceTimersByTimeAsync(117_000)));
    expect(screen.getByRole("button", { name: "More Time" })).toBeTruthy();
  });

  it("says when a request has had all the extra time it can get", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    render(<Request start={{ expiresMs: Date.now() + 12_000, moreTimeLeft: 0 }} onMoreTime={() => Promise.reject(new Error("no"))} />);
    await act(async () => void (await vi.advanceTimersByTimeAsync(100)));
    expect(screen.getByText("12 seconds left before this counts as Deny")).toBeTruthy();
    expect(screen.getByText("It already had all the extra time it can get.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "More Time" })).toBeNull();
    expect(liveRegion().textContent).toBe("Less than 20 seconds left before this counts as Deny. It can't be given more time.");
  });
});

function Providers({ children }: { children: ReactNode }) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return (
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter>
          <ActivityProvider>{children}</ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>
  );
}

describe("Activity's Notifications tab (WCAG 2.2.1)", () => {
  it("keeps a toast's button while it applies, then says why it's gone", async () => {
    const undo = vi.fn();
    let applies = true;
    function Changed() {
      const { notify } = useActivity();
      useEffect(
        () =>
          notify(
            {
              tone: "ok",
              title: "Changed compose.yaml",
              action: { label: "Undo", run: undo, applies: () => applies, gone: "This change can't be undone here any more." },
            },
            "info",
          ),
        [notify],
      );
      return <ActivityPanel />;
    }
    render(
      <Providers>
        <Changed />
      </Providers>,
    );
    const tab = await screen.findByRole("tab", { name: "Notifications" });
    await act(async () => void fireEvent.click(tab));
    const panel = screen.getByRole("tabpanel");
    await act(async () => void fireEvent.click(within(panel).getByRole("button", { name: "Undo" })));
    expect(undo).toHaveBeenCalledTimes(1);

    applies = false;
    await act(async () => void fireEvent.click(screen.getByRole("tab", { name: "Activity" })));
    await act(async () => void fireEvent.click(screen.getByRole("tab", { name: "Notifications" })));
    const again = screen.getByRole("tabpanel");
    expect(within(again).queryByRole("button", { name: "Undo" })).toBeNull();
    expect(within(again).getByText("This change can't be undone here any more.")).toBeTruthy();
  });
});

function Poller() {
  return <span>{usePageVisible() ? "polling" : "held"}</span>;
}

describe("Pause Live Updates (WCAG 2.2.2)", () => {
  it("holds every poller until Resume, and the status bar says so", async () => {
    render(
      <>
        <Poller />
        <LiveUpdatesStatus />
      </>,
    );
    expect(screen.getByText("polling")).toBeTruthy();
    expect(screen.queryByText("Live updates paused")).toBeNull();

    act(() => pauseLiveUpdates());
    expect(screen.getByText("held")).toBeTruthy();
    expect(focusManager.isFocused(), "TanStack Query's timers wait too").toBe(false);
    expect(await screen.findByText("Live updates paused")).toBeTruthy();
    expect(screen.getByRole("status").textContent).toBe("Live updates paused. Lists and charts stay as they are until you resume.");

    await act(async () => void fireEvent.click(screen.getByRole("button", { name: "Resume" })));
    expect(liveUpdatesPaused()).toBe(false);
    expect(screen.getByText("polling")).toBeTruthy();
    expect(focusManager.isFocused()).toBe(true);
    expect(screen.queryByText("Live updates paused")).toBeNull();
    expect(screen.getByRole("status").textContent).toBe("Live updates resumed.");
  });
});
