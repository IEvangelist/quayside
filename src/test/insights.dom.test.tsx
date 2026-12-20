// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DISMISSED_KEY, reloadDismissed, type Insight } from "../lib/insights";

const openAssist = vi.hoisted(() => vi.fn());
vi.mock("../lib/ai", async (original) => ({ ...(await original<typeof import("../lib/ai")>()), openAssist }));

const { InsightsView } = await import("../components/Insights");

const loop: Insight = {
  id: "restartLoop:api",
  kind: "restartLoop",
  severity: "problem",
  subject: { kind: "container", id: "abc123abc123abc123", name: "api" },
  title: "api keeps restarting",
  detail: "api exits soon after it starts.",
  recommendation: "Read its last log lines.",
  evidence: ["Exited 4 times in the last 10 minutes"],
  action: { kind: "open", href: "/containers/abc123abc123abc123?tab=logs", label: "View Logs" },
};

function show(props: Partial<Parameters<typeof InsightsView>[0]> = {}) {
  return render(
    <MemoryRouter initialEntries={["/ai"]}>
      <InsightsView engine="docker" shown={[loop]} hidden={[]} ready aiOn {...props} />
    </MemoryRouter>,
  );
}

const dismissed = () => JSON.parse(localStorage.getItem(DISMISSED_KEY) ?? "{}");

beforeEach(() => {
  localStorage.clear();
  reloadDismissed();
  openAssist.mockClear();
});
afterEach(cleanup);

describe("Insights, used with a mouse and keyboard", () => {
  it("Dismiss and Snooze remember the insight", async () => {
    const user = userEvent.setup();
    show();
    await user.click(screen.getByRole("button", { name: "Dismiss: api keeps restarting" }));
    expect(dismissed()[loop.id]).toMatchObject({ until: null, severity: "problem" });

    localStorage.clear();
    reloadDismissed();
    await user.click(screen.getByRole("button", { name: "Snooze for a day: api keeps restarting" }));
    expect(dismissed()[loop.id].until).toBeGreaterThan(Date.now());
  });

  it("Fix with AI starts from the keyboard", async () => {
    const user = userEvent.setup();
    show();
    const fix = screen.getByRole("button", { name: "Fix with AI: api keeps restarting" });
    fix.focus();
    await user.keyboard("{Enter}");
    expect(openAssist).toHaveBeenCalledTimes(1);
    expect(openAssist.mock.calls[0][0]).toMatchObject({ label: "Fix with AI", subject: "api keeps restarting" });
  });

  it("the dismissed list opens, says it's expanded, and brings an insight back", async () => {
    const user = userEvent.setup();
    localStorage.setItem(DISMISSED_KEY, JSON.stringify({ [loop.id]: { until: null, severity: "problem", at: 1 } }));
    reloadDismissed();
    show({ shown: [], hidden: [loop] });
    const toggle = screen.getByRole("button", { name: "1 dismissed or snoozed insight" });
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    await user.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByRole("list", { name: "Dismissed and snoozed insights" })).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Show again: api keeps restarting" }));
    expect(dismissed()[loop.id]).toBeUndefined();
  });
});
