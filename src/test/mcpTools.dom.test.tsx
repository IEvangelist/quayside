// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const status = vi.hoisted(() => ({
  enabled: true,
  listening: true,
  error: null as string | null,
  clients: [],
  managed: null as string | null,
  tools: [
    { name: "list_containers", title: "List Containers", effect: "read" },
    { name: "start_container", title: "Start Container", effect: "change" },
    { name: "remove_container", title: "Remove Container", effect: "destroy" },
  ],
}));

vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn() }));
vi.mock("../lib/activity", async (original) => ({ ...(await original<typeof import("../lib/activity")>()), useActivity: () => ({ notify: vi.fn() }) }));
vi.mock("../lib/mcp", async (original) => ({
  ...(await original<typeof import("../lib/mcp")>()),
  useMcpStatus: () => ({ data: status }),
}));

const { McpStatusLine, McpSwitch, McpTools } = await import("../components/McpSettings");

afterEach(() => {
  cleanup();
  status.managed = null;
});

describe("MCP server under managed settings", () => {
  it("can't be turned on or off here, and says the organization holds it", () => {
    status.managed = "HKLM\\SOFTWARE\\Policies\\Quayside";
    render(
      <QueryClientProvider client={new QueryClient()}>
        <McpSwitch />
        <McpStatusLine />
      </QueryClientProvider>,
    );
    expect((screen.getByRole("switch", { name: "MCP server" }) as HTMLInputElement).disabled).toBe(true);
    expect(screen.getByText("Set by your organization")).toBeTruthy();
    cleanup();
    status.managed = null;
    render(
      <QueryClientProvider client={new QueryClient()}>
        <McpSwitch />
        <McpStatusLine />
      </QueryClientProvider>,
    );
    expect((screen.getByRole("switch", { name: "MCP server" }) as HTMLInputElement).disabled).toBe(false);
    expect(screen.queryByText("Set by your organization")).toBeNull();
  });
});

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
