// @vitest-environment jsdom
import { QueryClient, QueryClientProvider, useQuery } from "@tanstack/react-query";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { RefreshButton } from "../components/RefreshButton";

vi.mock("../lib/engine", () => ({ useActiveKind: () => "wslc" }));

function Page({ images }: { images: () => Promise<string[]> }) {
  useQuery({ queryKey: ["wslc", "images"], queryFn: images });
  return <RefreshButton list="images" />;
}

describe("the Refresh button", () => {
  it("says when the list was read, says Refreshing while it's read again, and reads it again when pressed (#98)", async () => {
    let finish: (list: string[]) => void = () => {};
    const images = vi.fn(() => (images.mock.calls.length === 1 ? Promise.resolve(["alpine"]) : new Promise<string[]>((r) => (finish = r))));
    render(
      <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
        <Page images={images} />
      </QueryClientProvider>,
    );
    expect(await screen.findByText("Updated now")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Refresh" }));
    expect(await screen.findByText("Refreshing…")).toBeTruthy();
    expect(images).toHaveBeenCalledTimes(2);

    await act(async () => finish(["alpine", "redis"]));
    expect(await screen.findByText("Updated now")).toBeTruthy();
  });
});
