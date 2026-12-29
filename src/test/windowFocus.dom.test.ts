// @vitest-environment jsdom
import { QueryClient, QueryObserver } from "@tanstack/react-query";
import { waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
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
});
