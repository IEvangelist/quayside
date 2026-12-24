// @vitest-environment jsdom
import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn() }));
vi.mock("../lib/mcp", async (original) => ({
  ...(await original<typeof import("../lib/mcp")>()),
  useMcpStatus: () => ({
    data: {
      tools: [
        { name: "list_containers", title: "List Containers", effect: "read" },
        { name: "start_container", title: "Start Container", effect: "change" },
        { name: "remove_container", title: "Remove Container", effect: "destroy" },
      ],
    },
  }),
}));

const { McpTools } = await import("../components/McpSettings");

afterEach(cleanup);

describe("What agents can do", () => {
  it("says what each policy does with each kind of tool, as policy.rs decides it", () => {
    render(<McpTools />);
    const row = (kind: string) =>
      within(screen.getByRole("rowheader", { name: new RegExp(`^${kind}`) }).closest("tr")!)
        .getAllByRole("cell")
        .map((c) => c.textContent);
    expect(row("Reads")).toEqual(["Runs", "Runs", "Runs"]);
    expect(row("Changes")).toEqual(["Asks you", "Runs", "Refused"]);
    expect(row("Risky changes")).toEqual(["Asks you", "Asks you", "Refused"]);
  });

  it("keeps every tool's name one click away", () => {
    render(<McpTools />);
    expect(screen.getByText("See all 3 tools")).toBeTruthy();
    expect(within(screen.getByRole("region", { name: "Risky changes" })).getByText("Remove Container")).toBeTruthy();
  });
});
