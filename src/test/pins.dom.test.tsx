// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook } from "@testing-library/react";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Image } from "../lib/api";

const pinImage = vi.fn((_reference: string, _pinned: boolean) => Promise.resolve());
const confirm = vi.fn(() => Promise.resolve(false));
vi.mock("../lib/engine", () => ({ useActiveKind: () => "docker" }));
vi.mock("../lib/activity", () => ({ useActivity: () => ({ notify: vi.fn() }) }));
vi.mock("../lib/ui", () => ({ useUi: () => ({ confirm }) }));
vi.mock("../lib/api", async (original) => ({
  ...(await original<typeof import("../lib/api")>()),
  api: { pinImage: (reference: string, pinned: boolean) => pinImage(reference, pinned) },
}));

const { pinMenuItem, usePinAction } = await import("../components/Pins");

const image = (repository: string | null, pin?: Image["pin"]): Image => ({ id: "sha256:abc", repository, tag: repository ? "9.5" : null, sizeBytes: null, createdAt: null, containers: 0, pin });

function setup() {
  const client = new QueryClient();
  client.setQueryData(["docker", "images"], []);
  client.setQueryData(["podman", "images"], []);
  const wrapper = ({ children }: { children: ReactNode }) => <QueryClientProvider client={client}>{children}</QueryClientProvider>;
  const { result } = renderHook(() => usePinAction(), { wrapper });
  return { client, toggle: result };
}

describe("pinning images", () => {
  beforeEach(() => {
    pinImage.mockClear();
    confirm.mockClear();
  });

  it("asks before unpinning an image Quayside uses, and keeps the pin if declined", async () => {
    const { toggle } = setup();
    const dashboard = image("mcr.microsoft.com/aspire/nightly/dashboard", "app");
    await act(() => toggle.current(dashboard));
    expect(confirm).toHaveBeenCalledOnce();
    expect(pinImage).not.toHaveBeenCalled();

    confirm.mockResolvedValueOnce(true);
    await act(() => toggle.current(dashboard));
    expect(pinImage).toHaveBeenCalledWith("mcr.microsoft.com/aspire/nightly/dashboard", false);
  });

  it("pins and unpins the user's own without asking, and refreshes every engine's images", async () => {
    const { client, toggle } = setup();
    await act(() => toggle.current(image("postgres")));
    await act(() => toggle.current(image("redis", "user")));
    expect(confirm).not.toHaveBeenCalled();
    expect(pinImage.mock.calls).toEqual([
      ["postgres", true],
      ["redis", false],
    ]);
    await vi.waitFor(() => expect(client.getQueryState(["podman", "images"])?.isInvalidated).toBe(true));
  });

  it("can't pin an untagged image and offers Unpin on a pinned one", () => {
    expect(pinMenuItem(image(null))).toMatchObject({ label: "Pin", disabled: true, hint: "Untagged" });
    expect(pinMenuItem(image("postgres", "user"))).toMatchObject({ label: "Unpin" });
  });
});
