// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Sandbox } from "../lib/api";
import type { EgressRequest, FlightEvent, FlightRecord, SandboxStep } from "../lib/sandboxes";

const state = vi.hoisted(() => ({
  calls: [] as { cmd: string; args: Record<string, unknown> }[],
  answers: {} as Record<string, (args: Record<string, unknown>) => unknown>,
  listeners: new Map<string, (event: { payload: unknown }) => void>(),
  notify: vi.fn(),
  save: vi.fn(),
}));

vi.mock("@tauri-apps/api/core", async (original) => ({
  ...(await original<typeof import("@tauri-apps/api/core")>()),
  Channel: class {
    onmessage: (message: unknown) => void = () => {};
  },
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: (event: string, handler: (event: { payload: unknown }) => void) => {
    state.listeners.set(event, handler);
    return Promise.resolve(() => state.listeners.delete(event));
  },
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ save: (options: unknown) => state.save(options), open: vi.fn() }));
vi.mock("@tauri-apps/plugin-notification", () => ({ isPermissionGranted: async () => false, requestPermission: async () => "denied", sendNotification: vi.fn() }));
vi.mock("../lib/api", async (original) => ({
  ...(await original<typeof import("../lib/api")>()),
  call: async (cmd: string, args: Record<string, unknown> = {}) => {
    state.calls.push({ cmd, args });
    return state.answers[cmd] ? state.answers[cmd](args) : null;
  },
}));
vi.mock("../lib/engine", () => ({ useActiveKind: () => "docker", useEngine: () => ({ active: { kind: "docker" } }) }));
vi.mock("../lib/activity", async (original) => ({
  ...(await original<typeof import("../lib/activity")>()),
  useActivity: () => ({ notify: state.notify, runTask: vi.fn(), cancel: vi.fn() }),
}));
vi.mock("../lib/preferences", () => ({ usePreferences: () => ({ preferences: { desktopNotifications: true, flightEventsShown: 5_000, flightStepSeconds: 1 } }) }));

const { EgressCards } = await import("../components/SandboxParts");
const { ReviewDialog } = await import("../components/SandboxStart");
const { FlightRecorder } = await import("../components/SandboxFlight");
const { default: SandboxEgressListener } = await import("../components/SandboxEgressListener");

const preset = {
  id: "claude-code",
  name: "Claude Code",
  vendor: "Anthropic",
  image: "docker.io/library/node:22-bookworm",
  hosts: ["api.anthropic.com", "github.com"],
  keys: ["ANTHROPIC_API_KEY"],
  install: "npm install -g @anthropic-ai/claude-code",
  command: "claude",
  limits: {},
  saved: [{ name: "ANTHROPIC_API_KEY", saved: true }],
};

const sandbox = (more: Partial<Sandbox> = {}): Sandbox => ({
  id: "7e5a11c0",
  name: "claude-review",
  engine: "docker",
  image: "docker.io/library/node:22-bookworm",
  runtime: "runsc",
  isolation: "gvisor",
  network: { mode: "allow", hosts: ["api.anthropic.com", "github.com"] },
  shares: [{ host: "C:\\src\\pr-517", target: "/workspace", writable: true }],
  createdMs: 0,
  container: "quayside-sbx-7e5a11c0",
  status: "notCreated",
  needsReview: true,
  fingerprint: "0123456789abcdef0123456789abcdef",
  reach: ["Runs on its own kernel through gVisor (runsc), not on Docker Engine's.", "The first time it starts, runs npm install -g @anthropic-ai/claude-code inside it."],
  agent: null,
  preset: "claude-code",
  command: "claude",
  keys: [{ name: "ANTHROPIC_API_KEY", saved: true }],
  env: [],
  install: preset.install,
  installed: false,
  workdir: "/workspace",
  ports: [],
  limits: {},
  limitsPending: false,
  devcontainer: null,
  snapshots: [],
  restored: null,
  recording: false,
  unsupported: { ports: null, snapshots: null, keys: null },
  vm: null,
  ...more,
});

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

function show(ui: ReactNode, route = "/") {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={[route]}>{ui}</MemoryRouter>
    </QueryClientProvider>,
  );
}

const emit = (event: string, payload: unknown) => act(() => state.listeners.get(event)?.({ payload }));

beforeEach(() => {
  state.calls = [];
  state.answers = { sandbox_presets: () => [preset], sandbox_egress_requests: () => [] };
  state.listeners.clear();
  state.notify.mockReset();
});
afterEach(cleanup);

describe("a host a sandbox asks for", () => {
  it("allows it once, then waits for the sandbox's next request", async () => {
    state.answers.sandbox_egress_answer = () => [request({ state: "allowedOnce", untilMs: Date.now() + 120_000 })];
    show(<EgressCards requests={[request()]} />);
    const card = screen.getByRole("article", { name: "claude-shop tried to reach pypi.org" });
    expect(card.textContent).toContain("CONNECT pypi.org:443 was refused 3 times");
    await userEvent.click(within(card).getByRole("button", { name: "Allow Once" }));
    expect(state.calls.find((c) => c.cmd === "sandbox_egress_answer")?.args).toEqual({ engine: "docker", id: "c1a0de5b", host: "pypi.org", answer: "once" });
    expect(state.notify).toHaveBeenCalledWith(expect.objectContaining({ title: "Allowed pypi.org once" }), "info");
  });

  it("shows an allowance that's waiting to be used, with no second Allow Once", () => {
    show(<EgressCards requests={[request({ state: "allowedOnce", untilMs: Date.now() + 60_000 })]} />);
    const card = screen.getByRole("article", { name: "claude-shop tried to reach pypi.org" });
    expect(within(card).queryByRole("button", { name: "Allow Once" })).toBeNull();
    expect(card.textContent).toContain("Waiting for its next request");
    expect(within(card).getByRole("button", { name: "Always for This Sandbox" })).toBeTruthy();
  });

  it("toasts a new request with Review, unless its cards are already on screen", async () => {
    show(<SandboxEgressListener />);
    await waitFor(() => expect(state.listeners.has("sandbox://egress")).toBe(true));
    window.location.hash = "#/containers";
    emit("sandbox://egress", { requests: [request()], raised: request() });
    expect(state.notify).toHaveBeenCalledWith(
      expect.objectContaining({ tone: "warn", title: "claude-shop tried to reach pypi.org", action: { label: "Review", href: "/sandboxes/c1a0de5b" } }),
      "info",
    );
    state.notify.mockReset();
    window.location.hash = "#/sandboxes/c1a0de5b?tab=flight";
    emit("sandbox://egress", { requests: [request()], raised: request({ host: "files.pythonhosted.org" }) });
    expect(state.notify).not.toHaveBeenCalled();
  });

  it("announces a recent request raised before it was listening, once", async () => {
    window.location.hash = "#/containers";
    state.answers.sandbox_egress_requests = () => [request({ lastMs: Date.now() - 5_000 }), request({ sandbox: "0d3eaf17", sandboxName: "orders-api", host: "api.nuget.org", lastMs: Date.now() - 600_000 })];
    show(<SandboxEgressListener />);
    await waitFor(() => expect(state.notify).toHaveBeenCalledWith(expect.objectContaining({ title: "claude-shop tried to reach pypi.org" }), "info"));
    expect(state.notify).toHaveBeenCalledTimes(1);
  });
});

describe("starting a sandbox after its review", () => {
  it("approves what was reviewed, shows each step, and says when its install didn't finish", async () => {
    const steps: SandboxStep[] = [
      { step: "pull", state: "running" },
      { step: "pull", state: "done" },
      { step: "gateway", state: "running" },
      { step: "gateway", state: "done" },
      { step: "container", state: "running" },
      { step: "container", state: "done" },
      { step: "install", state: "running" },
      { step: "install", state: "running", text: "npm error code E403" },
      { step: "install", state: "failed", text: "npm error 403 Forbidden - GET https://registry.npmjs.org/@anthropic-ai%2fclaude-code" },
    ];
    state.answers.sandbox_start = (args) => {
      const channel = args.onProgress as { onmessage: (s: SandboxStep) => void };
      for (const s of steps) channel.onmessage(s);
      return { sandbox: sandbox({ status: "running", needsReview: false }), installError: "npm install -g @anthropic-ai/claude-code exited with 1: npm error 403 Forbidden" };
    };
    show(<ReviewDialog sandbox={sandbox()} onClose={() => {}} />);
    const review = screen.getByRole("dialog", { name: "Review claude-review" });
    expect(within(review).getAllByRole("listitem")).toHaveLength(2);
    await userEvent.click(within(review).getByRole("button", { name: "Approve and Start" }));

    const started = await screen.findByRole("dialog", { name: "Started claude-review" });
    expect(state.calls.find((c) => c.cmd === "sandbox_start")?.args).toMatchObject({ engine: "docker", id: "7e5a11c0", approve: "0123456789abcdef0123456789abcdef" });
    const timeline = within(started).getByRole("list", { name: "Starting claude-review" });
    expect(within(timeline).getAllByRole("listitem").map((li) => li.textContent)).toEqual([
      expect.stringContaining("Pull docker.io/library/node:22-bookworm"),
      expect.stringContaining("Start the egress gateway"),
      expect.stringContaining("Start the sandbox on its own kernel"),
      expect.stringContaining("Install Claude Code"),
    ]);
    expect(started.textContent).toContain("claude-review is running, but its install command didn't finish");
    expect(within(started).getByRole("button", { name: "Run Claude Code" })).toBeTruthy();
  });

  it("goes back to the review when the start is cancelled", async () => {
    state.answers.sandbox_start = () => Promise.reject({ code: "cancelled", message: "Cancelled", detail: null });
    show(<ReviewDialog sandbox={sandbox()} onClose={() => {}} />);
    await userEvent.click(screen.getByRole("button", { name: "Approve and Start" }));
    expect(await screen.findByRole("dialog", { name: "Review claude-review" })).toBeTruthy();
  });
});

describe("the flight recorder", () => {
  const events: FlightEvent[] = [
    { kind: "note", atMs: 1_000, by: "You", text: "Started it" },
    { kind: "command", atMs: 2_000, by: "Quayside's install step", command: preset.install, exitCode: 0, durationMs: 7_200, output: "added 3 packages in 7s" },
    { kind: "egress", atMs: 3_000, host: "api.anthropic.com", port: 443, method: "CONNECT", allowed: true, status: 200, bytes: 4_096, durationMs: 900 },
    { kind: "sample", atMs: 4_000, cpuPct: 12, memoryBytes: 1_000_000, netInBytes: 0, netOutBytes: 0 },
  ];
  const record: FlightRecord = {
    events,
    summary: { commands: 1, failedCommands: 0, toolCalls: 0, requests: 1, denied: 0, bytes: 4_096, hosts: [{ host: "api.anthropic.com", requests: 1, denied: 0, bytes: 4_096 }], filesChanged: 0, peakCpuPct: 12, peakMemoryBytes: 1_000_000, firstMs: 1_000, lastMs: 4_000 },
    recording: true,
    truncated: false,
  };

  it("lists what happened newest first, filters by lane, and adds the recorder's batches as they come", async () => {
    state.answers.sandbox_flight = () => record;
    show(<FlightRecorder sandbox={sandbox({ id: "c1a0de5b", name: "claude-shop", status: "running", needsReview: false, recording: true })} />);
    const list = await screen.findByRole("list", { name: "What happened in claude-shop, newest first" });
    // Samples draw the CPU line; the list leaves them out until Use is chosen.
    expect(within(list).getAllByRole("listitem")).toHaveLength(3);
    expect(screen.getByText("Recording")).toBeTruthy();

    await waitFor(() => expect(state.listeners.has("sandbox://flight")).toBe(true));
    emit("sandbox://flight", { sandbox: "c1a0de5b", events: [{ kind: "egress", atMs: 5_000, host: "pypi.org", port: 443, method: "CONNECT", allowed: false, status: 403, bytes: 0, durationMs: 0 }] });
    emit("sandbox://flight", { sandbox: "someone-else", events: [{ kind: "note", atMs: 6_000, by: "You", text: "Not this one" }] });
    const newest = () => within(screen.getByRole("list", { name: "What happened in claude-shop, newest first" })).getAllByRole("listitem");
    await waitFor(() => expect(newest()).toHaveLength(4));
    expect(newest()[0].textContent).toContain("Refused pypi.org:443");
    expect(screen.getByText(/2 requests, 1 refused/)).toBeTruthy();

    await userEvent.click(screen.getByRole("radio", { name: "Network" }));
    expect(within(screen.getByRole("list", { name: "What happened in claude-shop, newest first" })).getAllByRole("listitem")).toHaveLength(2);
  });

  it("opens a command's output", async () => {
    state.answers.sandbox_flight = () => record;
    show(<FlightRecorder sandbox={sandbox({ id: "c1a0de5b", name: "claude-shop", status: "running", needsReview: false })} />);
    const command = await screen.findByRole("button", { name: /npm install -g @anthropic-ai\/claude-code/ });
    expect(command.getAttribute("aria-expanded")).toBe("false");
    await userEvent.click(command);
    expect(command.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByText("added 3 packages in 7s")).toBeTruthy();
  });

  it("says why the record couldn't be read, and tries again", async () => {
    let tries = 0;
    state.answers.sandbox_flight = () => (tries++ === 0 ? Promise.reject({ code: "io", message: "flight.jsonl is in use", detail: null }) : record);
    show(<FlightRecorder sandbox={sandbox({ id: "c1a0de5b", name: "claude-shop", status: "running", needsReview: false })} />);
    expect(await screen.findByText("flight.jsonl is in use")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Try Again" }));
    expect(await screen.findByRole("list", { name: "What happened in claude-shop, newest first" })).toBeTruthy();
  });

  it("exports Markdown where the user saves it", async () => {
    state.answers.sandbox_flight = () => record;
    state.save.mockResolvedValue("C:\\Users\\dev\\Documents\\claude-shop-flight-record.md");
    show(<FlightRecorder sandbox={sandbox({ id: "c1a0de5b", name: "claude-shop", status: "running", needsReview: false })} />);
    await userEvent.click(await screen.findByRole("button", { name: "Export Markdown…" }));
    expect(state.save).toHaveBeenCalledWith(expect.objectContaining({ defaultPath: "claude-shop-flight-record.md" }));
    await waitFor(() =>
      expect(state.calls.find((c) => c.cmd === "sandbox_flight_export")?.args).toEqual({ id: "c1a0de5b", format: "markdown", destination: "C:\\Users\\dev\\Documents\\claude-shop-flight-record.md" }),
    );
  });

  describe("scrubbed from the keyboard", () => {
    const shop = () => <FlightRecorder sandbox={sandbox({ id: "c1a0de5b", name: "claude-shop", status: "running", needsReview: false })} />;
    const rows = () => within(screen.getByRole("list", { name: "What happened in claude-shop, newest first" })).getAllByRole("listitem");
    const slider = () => screen.getByRole("slider", { name: "Moment in the record" });
    const current = () => rows().find((r) => r.getAttribute("aria-current") === "true")?.textContent ?? null;

    it("loads as many events as Settings says", async () => {
      state.answers.sandbox_flight = () => record;
      show(shop());
      await screen.findByRole("slider", { name: "Moment in the record" });
      expect(state.calls.find((c) => c.cmd === "sandbox_flight")?.args).toEqual({ id: "c1a0de5b", limit: 5_000 });
    });

    it("moves a playhead by event and by the step Settings sets, marks its row, and lets go with Escape", async () => {
      state.answers.sandbox_flight = () => record;
      show(shop());
      expect((await screen.findByRole("slider")).getAttribute("aria-valuetext")).toMatch(/^Following the recorder/);
      slider().focus();
      await userEvent.keyboard("{End}");
      expect(slider().getAttribute("aria-valuetext")).toContain("api.anthropic.com");
      expect(current()).toContain("api.anthropic.com");
      await userEvent.keyboard("{ArrowLeft}");
      expect(current()).toContain(preset.install);
      expect(screen.getByText(/^At /)).toBeTruthy();
      // One second back from the install command, as flightStepSeconds says: the note is nearest.
      await userEvent.keyboard("{Shift>}{ArrowLeft}{/Shift}");
      expect(current()).toContain("Started it");
      await userEvent.keyboard("{Escape}");
      expect(slider().getAttribute("aria-valuetext")).toMatch(/^Following the recorder/);
      expect(current()).toBeNull();
      expect(screen.getByRole("status").textContent).toBe("Following the recorder again.");
    });

    it("picks a stretch with Enter, lists only what's in it, and says so", async () => {
      state.answers.sandbox_flight = () => record;
      show(shop());
      (await screen.findByRole("slider")).focus();
      await userEvent.keyboard("{Home}{Enter}{ArrowRight}{Enter}");
      expect(rows().map((r) => r.textContent)).toEqual([expect.stringContaining(preset.install), expect.stringContaining("Started it")]);
      expect(slider().getAttribute("aria-valuetext")).toMatch(/to .*, 2 events$/);
      expect(screen.getByRole("status").textContent).toMatch(/, 2 events$/);
      await userEvent.click(screen.getByRole("radio", { name: "Network" }));
      expect(screen.getByText("No events match in the time picked.")).toBeTruthy();
    });

    it("holds the list still while a moment is picked, and Jump to Live brings in what arrived", async () => {
      state.answers.sandbox_flight = () => record;
      show(shop());
      (await screen.findByRole("slider")).focus();
      await userEvent.keyboard("{End}");
      await waitFor(() => expect(state.listeners.has("sandbox://flight")).toBe(true));
      emit("sandbox://flight", { sandbox: "c1a0de5b", events: [{ kind: "egress", atMs: 9_000, host: "pypi.org", port: 443, method: "CONNECT", allowed: false, status: 403, bytes: 0, durationMs: 0 }] });
      await waitFor(() => expect(screen.getByText(/2 requests, 1 refused/)).toBeTruthy());
      expect(rows()).toHaveLength(3);
      await userEvent.click(screen.getByRole("button", { name: "Jump to Live (1 new event)" }));
      expect(rows()).toHaveLength(4);
      expect(rows()[0].textContent).toContain("Refused pypi.org:443");
      expect(screen.queryByRole("button", { name: /^Jump to Live/ })).toBeNull();
    });

    it("opens on a moment named in the address", async () => {
      state.answers.sandbox_flight = () => record;
      show(shop(), "/sandboxes/c1a0de5b?at=2000");
      await screen.findByRole("slider");
      expect(current()).toContain(preset.install);
      await userEvent.click(screen.getByRole("button", { name: "Clear the time picked" }));
      expect(current()).toBeNull();
    });
  });
});
