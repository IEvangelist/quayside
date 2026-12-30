// @vitest-environment jsdom
/**
 * A startup read that answers after an event mustn't undo what the event said (B7 in the 0.12
 * retrospective). The sandbox egress listener and the MCP prompt queue listen first, then read, and
 * keep what events said since.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { McpPrompt } from "../lib/api";
import { EGRESS_KEY, type EgressRequest } from "../lib/sandboxes";

const state = vi.hoisted(() => ({
  /** What happened, in order: `listen <event>` and each command called. */
  order: [] as string[],
  listeners: new Map<string, (event: { payload: unknown }) => void>(),
  /** Each command's answer, given when the test says, as a slow startup read's would be. */
  answers: new Map<string, (value: unknown) => void>(),
  notify: vi.fn(),
}));

vi.mock("@tauri-apps/api/core", async (original) => ({
  ...(await original<typeof import("@tauri-apps/api/core")>()),
  invoke: (cmd: string) => {
    state.order.push(cmd);
    return new Promise((resolve) => state.answers.set(cmd, resolve));
  },
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: (event: string, handler: (event: { payload: unknown }) => void) => {
    state.order.push(`listen ${event}`);
    state.listeners.set(event, handler);
    return Promise.resolve(() => state.listeners.delete(event));
  },
}));
vi.mock("@tauri-apps/plugin-notification", () => ({ isPermissionGranted: async () => false, requestPermission: async () => "denied", sendNotification: vi.fn() }));
vi.mock("../lib/activity", async (original) => ({
  ...(await original<typeof import("../lib/activity")>()),
  useActivity: () => ({ notify: state.notify, runTask: vi.fn(), cancel: vi.fn() }),
}));
vi.mock("../lib/preferences", () => ({ usePreferences: () => ({ preferences: { desktopNotifications: false } }) }));
// The queue as the dialog gets it, without the dialog itself.
vi.mock("../components/McpConfirmDialog", () => ({
  McpConfirmDialog: ({ queue }: { queue: McpPrompt[] }) => (
    <ul aria-label="Waiting prompts">
      {queue.map((p) => (
        <li key={p.id}>{p.title}</li>
      ))}
    </ul>
  ),
}));

const { default: SandboxEgressListener } = await import("../components/SandboxEgressListener");
const { McpConfirm } = await import("../components/McpConfirm");

const request = (more: Partial<EgressRequest> = {}): EgressRequest => ({
  sandbox: "c1a0de5b",
  sandboxName: "claude-shop",
  engine: "docker",
  host: "pypi.org",
  port: 443,
  method: "CONNECT",
  firstMs: Date.now() - 60_000,
  lastMs: Date.now() - 30_000,
  count: 3,
  state: "waiting",
  untilMs: null,
  ...more,
});

const prompt = (id: number): McpPrompt => ({
  id,
  client: "Visual Studio Code",
  tool: "restart_container",
  title: `Restart web-${id}`,
  detail: `Stops and starts the container web-${id} on Docker Engine.`,
  destructive: false,
  engine: "docker",
  expiresMs: Date.now() + 600_000,
});

const emit = (event: string, payload: unknown) => act(() => state.listeners.get(event)?.({ payload }));

/** Answers a command the component is waiting on. */
async function answer(cmd: string, value: unknown) {
  await waitFor(() => expect(state.answers.has(cmd)).toBe(true));
  await act(async () => state.answers.get(cmd)?.(value));
}

function show(ui: ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(<QueryClientProvider client={client}>{ui}</QueryClientProvider>);
  return client;
}

beforeEach(() => {
  state.order = [];
  state.listeners.clear();
  state.answers.clear();
  state.notify.mockReset();
  window.location.hash = "#/containers";
});
afterEach(cleanup);

describe("the sandbox egress listener", () => {
  it("listens before its startup read, and a read that answers after an event doesn't undo it", async () => {
    const client = show(<SandboxEgressListener />);
    await waitFor(() => expect(state.order).toEqual(["listen sandbox://egress", "sandbox_egress_requests"]));
    // pypi.org was allowed once meanwhile, and the event says so.
    const allowed = request({ state: "allowedOnce", untilMs: Date.now() + 120_000 });
    emit("sandbox://egress", { requests: [allowed], raised: null });
    // The read, taken before that, answers late with the request still waiting.
    await answer("sandbox_egress_requests", [request()]);
    expect(client.getQueryData(EGRESS_KEY)).toEqual([allowed]);
    expect(state.notify).not.toHaveBeenCalled();
  });

  it("still announces what waited from before it listened, from the newest list, once", async () => {
    const client = show(<SandboxEgressListener />);
    const older = request({ host: "files.pythonhosted.org", lastMs: Date.now() - 5_000 });
    const raised = request({ host: "registry.npmjs.org", lastMs: Date.now() - 1_000 });
    await waitFor(() => expect(state.listeners.has("sandbox://egress")).toBe(true));
    emit("sandbox://egress", { requests: [older, raised], raised });
    await answer("sandbox_egress_requests", [older]);
    expect(client.getQueryData(EGRESS_KEY)).toEqual([older, raised]);
    expect(state.notify.mock.calls.map(([toast]) => toast.title)).toEqual(["claude-shop tried to reach registry.npmjs.org", "claude-shop tried to reach files.pythonhosted.org"]);
  });
});

describe("the MCP prompt queue", () => {
  it("listens before its startup read, and keeps a prompt withdrawn meanwhile withdrawn", async () => {
    render(<McpConfirm />);
    await waitFor(() => expect(state.order).toEqual(["listen mcp://confirm", "listen mcp://confirm-closed", "mcp_prompts"]));
    // Prompt 42 arrives and 41's agent gives up before the read, taken earlier, answers.
    emit("mcp://confirm", prompt(42));
    emit("mcp://confirm-closed", 41);
    await answer("mcp_prompts", [prompt(41), prompt(42), prompt(43)]);
    const queue = await screen.findByRole("list", { name: "Waiting prompts" }, { timeout: 10_000 });
    await waitFor(() => expect(within(queue).getAllByRole("listitem").map((li) => li.textContent)).toEqual(["Restart web-42", "Restart web-43"]));
  });
});
