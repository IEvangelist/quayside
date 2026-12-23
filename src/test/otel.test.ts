import { afterEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn((..._args: unknown[]) => Promise.resolve());
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => invoke(...args) }));

const { recordIpc, recordUiError, setUiExport } = await import("../lib/diagnostics");
const { call } = await import("../lib/api");

describe("forwarding the UI's calls to the OpenTelemetry exporter", () => {
  afterEach(() => {
    setUiExport(false);
    invoke.mockClear();
    vi.useRealTimers();
  });

  it("sends nothing while export of UI calls is off", () => {
    vi.useFakeTimers();
    recordIpc("containers_list", 1, 12, null);
    vi.advanceTimersByTime(10_000);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("batches calls and UI errors while it's on, and leaves out its own polling", () => {
    vi.useFakeTimers();
    setUiExport(true);
    recordIpc("containers_list", 1, 12, null);
    recordIpc("otel_status", 2, 3, null);
    recordIpc("image_pull", 3, 40, { code: "command", message: "denied", detail: "pull access denied" });
    recordUiError("uncaught error", new Error("boom"));
    vi.advanceTimersByTime(2_000);
    expect(invoke).toHaveBeenCalledTimes(1);
    const [command, { calls }] = invoke.mock.calls[0] as [string, { calls: { operation: string; outcome: string; error: string | null; output: string | null }[] }];
    expect(command).toBe("diagnostics_ui_calls");
    expect(calls.map((c) => c.operation)).toEqual(["containers_list", "image_pull", "uncaught error"]);
    expect(calls[1]).toMatchObject({ outcome: "error", error: "denied", output: "pull access denied" });

    vi.advanceTimersByTime(4_000);
    expect(invoke).toHaveBeenCalledTimes(1);
  });

  it("drops what's waiting when it's turned off", () => {
    vi.useFakeTimers();
    setUiExport(true);
    recordIpc("containers_list", 1, 12, null);
    setUiExport(false);
    setUiExport(true);
    vi.advanceTimersByTime(2_000);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("starts a span for each backend call and hands the backend its traceparent", async () => {
    vi.useFakeTimers();
    setUiExport(true);
    await call("containers_list", { engine: "wslc" });
    const [command, args, options] = invoke.mock.calls[0] as [string, unknown, { headers: { traceparent: string } }];
    expect([command, args]).toEqual(["containers_list", { engine: "wslc" }]);
    const match = /^00-([0-9a-f]{32})-([0-9a-f]{16})-01$/.exec(options.headers.traceparent);
    expect(match).not.toBeNull();
    vi.advanceTimersByTime(2_000);
    const { calls } = invoke.mock.calls[1][1] as { calls: { operation: string; traceId: string; spanId: string }[] };
    expect(calls[0]).toMatchObject({ operation: "containers_list", traceId: match![1], spanId: match![2] });
  });
});
