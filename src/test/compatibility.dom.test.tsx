// @vitest-environment jsdom
import { act, render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

// What a Windows PC reports: WSL Containers and Docker Engine, no Apple engine.
vi.mock("../lib/engine", async (original) => ({
  ...(await original<typeof import("../lib/engine")>()),
  useEngine: () => ({
    engines: [
      { kind: "wslc", displayName: "WSL Containers", state: { kind: "ready" } },
      { kind: "docker", displayName: "Docker Engine", state: { kind: "missing" } },
    ],
    active: { kind: "wslc" },
  }),
}));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn() }));

const { CompatibilityPage } = await import("../pages/Compatibility");

describe("Compatibility engine cards", () => {
  it("says an engine this PC can't run isn't available instead of checking forever", async () => {
    render(<CompatibilityPage />);
    const card = (name: string) => screen.getByRole("heading", { name }).closest("article") as HTMLElement;
    expect(within(card("Apple Containers")).getByText("Not available")).toBeTruthy();
    expect(within(card("Apple Containers")).queryByText("Checking…")).toBeNull();
    expect(within(card("Docker Engine")).getByText("Not installed")).toBeTruthy();
    // Let React finish what the page scheduled, so none of it runs after the test's window is gone.
    await act(async () => {});
  });
});
