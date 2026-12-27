// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, renderHook, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Feature, FeaturesView } from "../lib/features";

const listeners = new Map<string, (event: { payload: unknown }) => void>();
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((event: string, handler: (event: { payload: unknown }) => void) => {
    listeners.set(event, handler);
    return Promise.resolve(() => listeners.delete(event));
  }),
}));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn() }));
const notify = vi.fn();
vi.mock("../lib/activity", () => ({ useActivity: () => ({ notify }) }));

let served: FeaturesView;
const set = vi.fn(async (id: string, on: boolean) => {
  served = { ...served, features: served.features.map((f) => (f.id === id ? { ...f, on, active: on, confirmed: f.confirmed || on } : f)) };
  return served;
});
vi.mock("../lib/api", async (original) => ({
  ...(await original<typeof import("../lib/api")>()),
  call: vi.fn(async (command: string, args?: Record<string, unknown>) => {
    if (command === "features_list") return served;
    if (command === "features_set") return set(String(args?.id), Boolean(args?.on));
    throw new Error(`No fixture for ${command}`);
  }),
}));

const { useFeature } = await import("../lib/features");
const { LabsFlag } = await import("../components/Labs");
const labs = await import("../settings/sections/labs");

const HKLM = "HKLM\\SOFTWARE\\Policies\\Quayside";
const flag = (over: Partial<Feature> = {}): Feature => ({
  id: "energy",
  title: "Energy estimates",
  summary: "Estimates the power engines and containers use.",
  effects: [{ kind: "background", text: "Samples power and CPU use every 10 seconds on battery" }],
  docs: "container-details#energy",
  restart: false,
  shipped: true,
  on: false,
  active: false,
  hidden: false,
  lock: null,
  available: true,
  reason: null,
  confirmed: false,
  ...over,
});
const view = (...features: Feature[]): FeaturesView => ({ features, environment: null });

function wrap(children: ReactNode) {
  return (
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <MemoryRouter>{children}</MemoryRouter>
    </QueryClientProvider>
  );
}

function showFlag(feature: Feature) {
  served = view(feature);
  render(wrap(<LabsFlag feature={feature} />));
  return screen.getByRole("switch", { name: feature.title });
}

/** The Labs section as Settings lays it out: notes as text, every other row as it renders. */
function LabsSection() {
  const section = labs.useSection();
  return (
    <>
      {section.rows.map((row) => (
        <div key={row.id}>{row.note ? <p>{row.hint}</p> : row.render()}</div>
      ))}
    </>
  );
}

beforeEach(() => {
  set.mockClear();
  notify.mockClear();
});
afterEach(cleanup);

describe("useFeature", () => {
  it("is off until the list arrives, then follows it and the backend's event", async () => {
    served = view(flag({ on: true, active: true }), flag({ id: "local-domains", title: "Local domains and HTTPS" }));
    const client = new QueryClient();
    const { result } = renderHook(() => [useFeature("energy"), useFeature("local-domains")], {
      wrapper: ({ children }) => <QueryClientProvider client={client}>{children}</QueryClientProvider>,
    });
    expect(result.current).toEqual([false, false]);
    await waitFor(() => expect(result.current).toEqual([true, false]));
    act(() => listeners.get("features-changed")!({ payload: view(flag(), flag({ id: "local-domains", on: true, active: true })) }));
    await waitFor(() => expect(result.current).toEqual([false, true]));
  });

  it("keeps a flag that needs a restart off until Quayside restarts", async () => {
    served = view(flag({ on: true, active: false, restart: true }), flag({ id: "local-domains", on: true, active: true }));
    const { result } = renderHook(() => [useFeature("energy"), useFeature("local-domains")], {
      wrapper: ({ children }) => <QueryClientProvider client={new QueryClient()}>{children}</QueryClientProvider>,
    });
    await waitFor(() => expect(result.current).toEqual([false, true]));
  });
});

describe("Labs", () => {
  it("asks before a flag goes on the first time, with Cancel focused, and Escape or Cancel leave it off", async () => {
    const user = userEvent.setup();
    const toggle = showFlag(flag());
    await user.click(toggle);
    const card = screen.getByRole("group", { name: "Turn on Energy estimates?" });
    expect(card.textContent).toContain("Samples power and CPU use every 10 seconds on battery");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Cancel" }));
    expect((toggle as HTMLInputElement).checked).toBe(false);

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("group", { name: /^Turn on/ })).toBeNull();
    await user.click(toggle);
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("group", { name: /^Turn on/ })).toBeNull();
    expect(set).not.toHaveBeenCalled();

    await user.click(toggle);
    await user.click(screen.getByRole("button", { name: "Turn On" }));
    expect(set).toHaveBeenCalledWith("energy", true);
    await waitFor(() => expect(screen.queryByRole("group", { name: /^Turn on/ })).toBeNull());
  });

  it("turns a flag that's been on before on and off without asking", async () => {
    const user = userEvent.setup();
    await user.click(showFlag(flag({ confirmed: true })));
    expect(screen.queryByRole("group", { name: /^Turn on/ })).toBeNull();
    expect(set).toHaveBeenCalledWith("energy", true);
    cleanup();
    await user.click(showFlag(flag({ on: true, active: true, confirmed: true })));
    expect(set).toHaveBeenLastCalledWith("energy", false);
  });

  it("shows what turning it on changes, and says who holds a locked flag and why one can't run", async () => {
    const user = userEvent.setup();
    const toggle = showFlag(flag({ lock: { by: "policy", rule: "off", source: HKLM } }));
    expect((toggle as HTMLInputElement).disabled).toBe(true);
    expect(screen.getByText("Set by your organization")).toBeTruthy();
    expect(document.body.textContent).toContain(`in ${HKLM}`);
    const more = screen.getByRole("button", { name: "What changes" });
    expect(more.getAttribute("aria-expanded")).toBe("false");
    await user.click(more);
    expect(more.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByText("Samples power and CPU use every 10 seconds on battery")).toBeTruthy();
    cleanup();

    expect((showFlag(flag({ available: false, reason: "Windows only" })) as HTMLInputElement).disabled).toBe(true);
    expect(screen.getByText("Windows only")).toBeTruthy();
    cleanup();

    showFlag(flag({ on: true, active: false, restart: true, confirmed: true }));
    expect(screen.getByRole("status").textContent).toBe("Restart Quayside to finish turning it on.");
  });

  it("says what Labs is for while nothing has shipped, and that the organization hid some", async () => {
    served = view(flag({ shipped: false }));
    render(wrap(<LabsSection />));
    await waitFor(() => expect(screen.getByText("No features in Labs right now")).toBeTruthy());
    expect(screen.queryByRole("switch")).toBeNull();
    cleanup();

    served = view(flag({ hidden: true, lock: { by: "policy", rule: "hidden", source: HKLM } }));
    render(wrap(<LabsSection />));
    await waitFor(() => expect(screen.getByText("Your organization hides 1 feature here.")).toBeTruthy());
  });

  it("names the flags QUAYSIDE_FEATURES holds on", async () => {
    served = { features: [flag({ on: true, active: true, confirmed: true, lock: { by: "environment", value: "all" } })], environment: { value: "all", unknown: [] } };
    render(wrap(<LabsSection />));
    await waitFor(() => expect(screen.getByText(/QUAYSIDE_FEATURES turns on Energy estimates while Quayside runs/)).toBeTruthy());
    expect(screen.getByText("Turned on by QUAYSIDE_FEATURES")).toBeTruthy();
    expect((screen.getByRole("switch", { name: "Energy estimates" }) as HTMLInputElement).disabled).toBe(true);
  });
});
