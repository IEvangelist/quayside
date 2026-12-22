import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { whenIdle } from "../lib/idle";

describe("whenIdle", () => {
  beforeEach(() => void vi.useFakeTimers());
  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it("falls back to a timer without requestIdleCallback, as in WebKitGTK", () => {
    vi.stubGlobal("window", {});
    const run = vi.fn();
    whenIdle(run);
    vi.advanceTimersByTime(1999);
    expect(run).not.toHaveBeenCalled();
    vi.advanceTimersByTime(1);
    expect(run).toHaveBeenCalledOnce();
  });

  it("cancels the fallback timer", () => {
    vi.stubGlobal("window", {});
    const run = vi.fn();
    whenIdle(run)();
    vi.runAllTimers();
    expect(run).not.toHaveBeenCalled();
  });

  it("uses requestIdleCallback where there is one", () => {
    const request = vi.fn((_run: () => void) => 7);
    const cancel = vi.fn();
    vi.stubGlobal("window", { requestIdleCallback: request });
    vi.stubGlobal("requestIdleCallback", request);
    vi.stubGlobal("cancelIdleCallback", cancel);
    const run = vi.fn();
    const stop = whenIdle(run);
    request.mock.calls[0][0]();
    expect(run).toHaveBeenCalledOnce();
    stop();
    expect(cancel).toHaveBeenCalledWith(7);
  });

  it("passes the timeout to requestIdleCallback", () => {
    const request = vi.fn((_run: () => void, _options?: IdleRequestOptions) => 1);
    vi.stubGlobal("window", { requestIdleCallback: request });
    vi.stubGlobal("requestIdleCallback", request);
    whenIdle(() => undefined, 3000);
    expect(request.mock.calls[0][1]).toEqual({ timeout: 3000 });
  });
});
