// @vitest-environment jsdom
import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

// An agent waiting to start an app whose services reach this computer past their containers.
window.history.replaceState({}, "", "/?scenario=sec-review-3-agent-start");

const { installMocks } = await import("../../demo/fixtures/mock");
const { PreferencesProvider } = await import("../lib/preferences");
const { McpConfirm } = await import("../components/McpConfirm");

beforeAll(() => {
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
  installMocks();
});

afterEach(cleanup);

describe("An agent's request that reaches this computer", () => {
  it("lists each setting it reaches and offers no Allow for This Session", async () => {
    render(
      <PreferencesProvider>
        <McpConfirm />
      </PreferencesProvider>,
    );
    const dialog = await screen.findByRole("alertdialog", { name: "Start monitor?" }, { timeout: 10_000 });
    const reaching = within(dialog).getByRole("group", { name: "Reaches this computer" });
    expect(within(reaching).getAllByRole("listitem").map((li) => li.textContent)).toEqual([
      "agent runs privileged (privileged: true), with the host's devices and every capability.",
      "agent mounts C:\\Users\\dev\\.ssh, outside the app's folder, read-only.",
      "probe uses the host's network instead of its own (network_mode: host).",
    ]);
    expect(within(dialog).queryByRole("button", { name: "Allow for This Session" })).toBeNull();
    expect(within(dialog).getByRole("button", { name: "Allow" })).toBeTruthy();
    expect(within(dialog).getByText(/Quayside asks every time an agent wants to reach this computer past its containers\./)).toBeTruthy();
  }, 20_000);
});
