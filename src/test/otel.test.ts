import { afterEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn((..._args: unknown[]) => Promise.resolve());
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => invoke(...args) }));

const { recordIpc, recordUiError, setUiExport } = await import("../lib/diagnostics");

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
});
