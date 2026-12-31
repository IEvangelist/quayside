// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { Button as AriaButton } from "react-aria-components";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers, type Handler } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import { sender } from "../../demo/fixtures/plumbing";
import type { KubeClusterStatus } from "../lib/api";
import type { KubeAppsWatch } from "../lib/kube";

vi.mock("../lib/engine", () => ({ useActiveKind: () => "docker" }));
vi.mock("../lib/ui", () => ({ useUi: () => ({ setActivityOpen: () => {}, confirm: async () => true }) }));
vi.mock("../lib/activity", () => ({ useActivity: () => ({ push: vi.fn(), runTask: vi.fn(), notify: vi.fn() }), useStillShown: () => () => true }));

const { APP_READS, useKubeApps, useKubeCluster, useKubeClusterOnce } = await import("../lib/kube");
const { ActionMenu } = await import("../components/ui");
const { useImageActions } = await import("../components/ImageActions");
const { pauseLiveUpdates, resumeLiveUpdates } = await import("../lib/liveUpdates");

beforeAll(() => {
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
  installMocks();
});

const original = { ...handlers };
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  resumeLiveUpdates();
  Object.assign(handlers, original);
});

function answer(command: string, handler: Handler) {
  const spy = vi.fn(handler);
  handlers[command] = spy;
  return spy;
}

const withClient = (children: ReactNode, client = new QueryClient({ defaultOptions: { queries: { retry: false } } })) => (
  <QueryClientProvider client={client}>{children}</QueryClientProvider>
);

const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

function ShopApps() {
  const apps = useKubeApps("kind-quayside", "shop", APP_READS);
  return <p>{apps.data ? "read" : "reading"}</p>;
}

describe("a Kubernetes app's page", () => {
  it("reads its apps when the watch says pods changed, once a minute otherwise, and on a timer while it can't watch", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    let tell: (e: KubeAppsWatch) => void = () => {};
    const watches = answer("kube_apps_watch", (a) => {
      tell = sender<KubeAppsWatch>(a.onEvent);
      return new Promise(() => {});
    });
    const reads = answer("kube_apps", original.kube_apps);
    render(withClient(<ShopApps />));
    await advance(100);
    expect([reads.mock.calls.length, watches.mock.calls.length]).toEqual([1, 1]);
    expect(watches.mock.calls[0][0]).toMatchObject({ context: "kind-quayside", namespace: "shop" });

    // Until the watch is up, it reads every 20 seconds.
    await advance(APP_READS.poll);
    expect(reads).toHaveBeenCalledTimes(2);
    act(() => tell({ kind: "watching" }));
    await advance(59_000);
    expect(reads, "with the pods watched and nothing changing, once a minute").toHaveBeenCalledTimes(2);
    await advance(1_000);
    expect(reads).toHaveBeenCalledTimes(3);

    // A change after a quiet stretch is read at once; ones that keep coming, once a gap.
    await advance(20_000);
    act(() => tell({ kind: "changed" }));
    await advance(100);
    expect(reads).toHaveBeenCalledTimes(4);
    for (let second = 0; second < 32; second++) {
      act(() => tell({ kind: "changed" }));
      await advance(1_000);
    }
    expect(reads, "two reads in 32 seconds of changes").toHaveBeenCalledTimes(6);

    // Lost, it reads on a timer again until the watch is back.
    act(() => tell({ kind: "lost" }));
    await advance(APP_READS.poll + 100);
    expect(reads).toHaveBeenCalledTimes(7);
  });

  it("stops watching and reading while live updates are paused, and catches up when they resume", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    const cancels = answer("job_cancel", original.job_cancel);
    const watches = answer("kube_apps_watch", () => new Promise(() => {}));
    const reads = answer("kube_apps", original.kube_apps);
    render(withClient(<ShopApps />));
    await advance(100);
    act(() => pauseLiveUpdates());
    await advance(100);
    expect(cancels.mock.calls.some(([a]) => String(a.jobId).startsWith("kube-watch-")), "the watch stops").toBe(true);
    await advance(5 * 60_000);
    expect([reads.mock.calls.length, watches.mock.calls.length]).toEqual([1, 1]);
    act(() => resumeLiveUpdates());
    await advance(100);
    expect([reads.mock.calls.length, watches.mock.calls.length], "one read for what changed meanwhile, and the watch again").toEqual([2, 2]);
  });
});

const running = { state: "running" } as KubeClusterStatus;

function ImageMenu() {
  const actions = useImageActions();
  return <ActionMenu label="Image actions" actions={actions.menuFor("redis:8")} onAction={() => {}} onOpen={actions.menuOpened} trigger={<AriaButton>More</AriaButton>} />;
}

function Settings() {
  const cluster = useKubeCluster({ poll: true });
  return <p>{cluster.data?.state ?? "…"}</p>;
}

function Palette() {
  return <p>{useKubeClusterOnce()?.state ?? "unknown"}</p>;
}

describe("Quayside's cluster's status", () => {
  it("is read by an image menu as it opens, once in five minutes, and offers loading the image while the cluster runs", async () => {
    const status = answer("kube_cluster_status", () => running);
    render(withClient(<ImageMenu />));
    expect(status).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "More" }));
    expect(await screen.findByRole("menuitem", { name: "Load into Quayside's Cluster" })).toBeTruthy();
    expect(status).toHaveBeenCalledTimes(1);
    await userEvent.keyboard("{Escape}");
    await userEvent.click(screen.getByRole("button", { name: "More" }));
    expect(await screen.findByRole("menuitem", { name: "Load into Quayside's Cluster" })).toBeTruthy();
    expect(status, "kept from the first open").toHaveBeenCalledTimes(1);
  });

  it("isn't offered when the cluster doesn't run", async () => {
    answer("kube_cluster_status", () => ({ state: "stopped" }) as KubeClusterStatus);
    render(withClient(<ImageMenu />));
    await userEvent.click(screen.getByRole("button", { name: "More" }));
    expect(await screen.findByRole("menuitem", { name: "Save to File…" })).toBeTruthy();
    expect(screen.queryByRole("menuitem", { name: "Load into Quayside's Cluster" })).toBeNull();
  });

  it("is polled by Settings only while the cluster starts", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    let state: KubeClusterStatus["state"] = "starting";
    const status = answer("kube_cluster_status", () => ({ state }) as KubeClusterStatus);
    render(withClient(<Settings />));
    await advance(100);
    await advance(6_000);
    expect(status).toHaveBeenCalledTimes(4);
    state = "running";
    await advance(2_000);
    expect(screen.getByText("running")).toBeTruthy();
    const settled = status.mock.calls.length;
    await advance(10 * 60_000);
    expect(status, "running, it isn't read again").toHaveBeenCalledTimes(settled);
  });

  it("is read by the palette only when nothing has read it this session", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    const status = answer("kube_cluster_status", () => running);
    const client = new QueryClient();
    const page = render(withClient(<Settings />, client));
    await advance(100);
    expect(status).toHaveBeenCalledTimes(1);
    page.unmount();
    // Longer than a query nothing uses is kept by default.
    await advance(10 * 60_000);
    render(withClient(<Palette />, client));
    await advance(100);
    expect(screen.getByText("running")).toBeTruthy();
    expect(status, "kept from the page's read").toHaveBeenCalledTimes(1);
    cleanup();

    render(withClient(<Palette />));
    await advance(100);
    expect(screen.getByText("running")).toBeTruthy();
    expect(status, "read once, with nothing read before").toHaveBeenCalledTimes(2);
  });
});
