// @vitest-environment jsdom
import { QueryClient, QueryObserver } from "@tanstack/react-query";
import { waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { FOCUS_EVERY, MAIN_LIST, queryDefaults } from "../lib/queryDefaults";
import { followWindowFocus } from "../lib/windowFocus";

describe("window focus", () => {
  it("reads stale lists again when the window comes back to the front, not when it goes behind (#98)", async () => {
    let focusChanged: (event: { payload: boolean }) => void = () => {};
    followWindowFocus((handler) => {
      focusChanged = handler;
      return Promise.resolve(() => {});
    });
    const client = new QueryClient({ defaultOptions: { queries: { refetchOnWindowFocus: true, retry: false } } });
    client.mount();
    const images = vi.fn(() => Promise.resolve([]));
    const stop = new QueryObserver(client, { queryKey: ["wslc", "images"], queryFn: images }).subscribe(() => {});
    await waitFor(() => expect(images).toHaveBeenCalledTimes(1));

    focusChanged({ payload: false });
    await new Promise((r) => setTimeout(r, 10));
    expect(images).toHaveBeenCalledTimes(1);

    focusChanged({ payload: true });
    await waitFor(() => expect(images).toHaveBeenCalledTimes(2));

    document.dispatchEvent(new Event("visibilitychange", { bubbles: true }));
    await waitFor(() => expect(images).toHaveBeenCalledTimes(3));
    stop();
    client.unmount();
  });

  it("reads only a page's own list again, once it's FOCUS_EVERY old, and never the sidebar's counts (W6)", async () => {
    let focusChanged: (event: { payload: boolean }) => void = () => {};
    followWindowFocus((handler) => {
      focusChanged = handler;
      return Promise.resolve(() => {});
    });
    vi.useFakeTimers({ toFake: ["Date"] });
    const start = Date.now();
    const client = new QueryClient({ defaultOptions: { queries: { ...queryDefaults, retry: false } } });
    client.mount();
    const containers = vi.fn(() => Promise.resolve([]));
    const images = vi.fn(() => Promise.resolve([]));
    const observers = [
      new QueryObserver(client, { queryKey: ["wslc", "containers"], queryFn: containers, ...MAIN_LIST }),
      new QueryObserver(client, { queryKey: ["wslc", "containers"], queryFn: containers }),
      new QueryObserver(client, { queryKey: ["wslc", "images"], queryFn: images }),
    ].map((o) => o.subscribe(() => {}));
    await waitFor(() => expect([containers.mock.calls.length, images.mock.calls.length]).toEqual([1, 1]));

    vi.setSystemTime(start + FOCUS_EVERY - 1_000);
    focusChanged({ payload: true });
    await new Promise((r) => setTimeout(r, 20));
    expect([containers.mock.calls.length, images.mock.calls.length], "read less than FOCUS_EVERY ago").toEqual([1, 1]);

    vi.setSystemTime(start + FOCUS_EVERY + 1_000);
    focusChanged({ payload: true });
    await waitFor(() => expect(containers).toHaveBeenCalledTimes(2));
    expect(images, "the sidebar's counts").toHaveBeenCalledTimes(1);
    observers.forEach((stop) => stop());
    client.unmount();
    vi.useRealTimers();
  });
});
