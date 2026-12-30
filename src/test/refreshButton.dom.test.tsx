// @vitest-environment jsdom
import { QueryClient, QueryClientProvider, useQuery } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { RefreshButton } from "../components/RefreshButton";
import { toastQueue } from "../lib/activity";
import { refreshEngine } from "../lib/refresh";

vi.mock("../lib/engine", () => ({ useActiveKind: () => "wslc", useActiveKindOrNull: () => "wslc" }));

function Page({ images }: { images: () => Promise<string[]> }) {
  useQuery({ queryKey: ["wslc", "images"], queryFn: images });
  return <RefreshButton list="images" />;
}

const shown = () => document.querySelector(".refresh-when")?.textContent;
const announced = () => screen.getByRole("status").textContent;

afterEach(cleanup);

describe("the Refresh button", () => {
  it("says when the list was read, Refreshing while it's read again, and reads it again when pressed (#98)", async () => {
    let finish: (list: string[]) => void = () => {};
    const images = vi.fn(() => (images.mock.calls.length === 1 ? Promise.resolve(["alpine"]) : new Promise<string[]>((r) => (finish = r))));
    render(
      <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
        <Page images={images} />
      </QueryClientProvider>,
    );
    await waitFor(() => expect(shown()).toBe("Updated now"));

    fireEvent.click(screen.getByRole("button", { name: "Refresh" }));
    await waitFor(() => expect(shown()).toBe("Refreshing…"));
    expect(images).toHaveBeenCalledTimes(2);

    await act(async () => finish(["alpine", "redis"]));
    await waitFor(() => expect(shown()).toBe("Refreshed"));
  });

  it("shows a reload that changed nothing and answered at once: Refreshing for a moment, then Refreshed, then the time (#98)", async () => {
    const images = vi.fn(() => Promise.resolve(["alpine"]));
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <QueryClientProvider client={client}>
        <Page images={images} />
      </QueryClientProvider>,
    );
    // The last test's Refreshed shows for a few seconds first.
    await waitFor(() => expect(shown()).toBe("Updated now"), { timeout: 4000 });
    expect(announced()).toBe("");

    // F5 goes through the same call as the button.
    void refreshEngine(client, "wslc");
    await new Promise((r) => setTimeout(r, 300));
    expect(images).toHaveBeenCalledTimes(2);
    expect(shown()).toBe("Refreshing…");

    await waitFor(() => expect(shown()).toBe("Refreshed"));
    expect(announced()).toBe("Refreshed");
    await waitFor(() => expect(shown()).toBe("Updated now"), { timeout: 4000 });
    expect(announced()).toBe("");
    expect(toastQueue.visibleToasts).toHaveLength(0);
  }, 15_000);

  it("says Refreshed in a toast on a page without the button", async () => {
    await refreshEngine(new QueryClient(), "wslc");
    expect(toastQueue.visibleToasts.map((t) => t.content.title)).toEqual(["Refreshed"]);
  });

  it("reads what else its page shows, from the button and from F5, and gives the time of the query it watches", async () => {
    toastQueue.visibleToasts.forEach((t) => toastQueue.close(t.key));
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const probe = vi.fn(() => Promise.resolve([]));
    let also = vi.fn(() => client.fetchQuery({ queryKey: ["endpoint-probes"], queryFn: probe, staleTime: 0 }));
    function Ports() {
      useQuery({ queryKey: ["endpoint-probes"], queryFn: probe });
      return <RefreshButton watch={["endpoint-probes"]} also={() => also()} />;
    }
    const { unmount } = render(
      <QueryClientProvider client={client}>
        <Ports />
      </QueryClientProvider>,
    );
    await waitFor(() => expect(shown()).toBe("Updated now"), { timeout: 4000 });

    fireEvent.click(screen.getByRole("button", { name: "Refresh" }));
    await waitFor(() => expect(shown()).toBe("Refreshed"));
    expect(also).toHaveBeenCalledTimes(1);
    expect(probe).toHaveBeenCalledTimes(2);

    // F5 runs the page's own reads too, and a failing one doesn't stop the refresh.
    also = vi.fn(() => Promise.reject(new Error("the port didn't answer")));
    await refreshEngine(client, "wslc");
    expect(also).toHaveBeenCalledTimes(1);

    // Once the page is gone, F5 reads only the engine's lists, and says so in a toast.
    unmount();
    await refreshEngine(client, "wslc");
    expect(also).toHaveBeenCalledTimes(1);
    expect(toastQueue.visibleToasts.map((t) => t.content.title)).toEqual(["Refreshed"]);
  }, 15_000);
});
