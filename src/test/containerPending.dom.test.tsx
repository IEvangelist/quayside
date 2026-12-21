// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook } from "@testing-library/react";
import type { ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";

const settle: Array<() => void> = [];
vi.mock("../lib/engine", () => ({ useActiveKind: () => "docker" }));
vi.mock("../lib/activity", () => ({ useActivity: () => ({ notify: vi.fn() }) }));
vi.mock("../lib/api", async (original) => ({
  ...(await original<typeof import("../lib/api")>()),
  api: {
    containerAction: () => new Promise<void>((resolve) => settle.push(resolve)),
    remove: () => new Promise<void>((resolve) => settle.push(resolve)),
  },
}));

const { useContainerAction, useContainerPending, useRemove } = await import("../lib/queries");

describe("pending container actions", () => {
  it("tracks every row's action, not only the last one started", async () => {
    const client = new QueryClient();
    const wrapper = ({ children }: { children: ReactNode }) => <QueryClientProvider client={client}>{children}</QueryClientProvider>;
    // Two separate hook instances, as a row and its Compose group's Stop All use.
    const { result } = renderHook(() => ({ row: useContainerAction(), group: useContainerAction(), remove: useRemove("container"), pending: useContainerPending() }), { wrapper });

    await act(async () => {
      result.current.remove.mutate({ id: "a", name: "a", force: true });
      result.current.row.mutate({ id: "b", name: "b", action: "stop" });
      result.current.group.mutate({ id: "c", name: "c", action: "start" });
    });
    await vi.waitFor(() => expect(Object.fromEntries(result.current.pending)).toEqual({ a: "remove", b: "stop", c: "start" }));

    await act(async () => {
      settle.splice(0).forEach((done) => done());
    });
    await vi.waitFor(() => expect(result.current.pending.size).toBe(0));
  });
});
