// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ReactNode } from "react";
import { MemoryRouter, Route, Routes, useLocation } from "react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { AppModel } from "../lib/api";
import type { Feature, FeaturesView } from "../lib/features";
import type { Stack } from "../lib/stacks";

const calls: { command: string; args: Record<string, unknown> | undefined }[] = [];
let answer: (command: string, args: Record<string, unknown> | undefined) => unknown = () => null;
vi.mock("../lib/api", async (original) => ({
  ...(await original<typeof import("../lib/api")>()),
  call: (command: string, args?: Record<string, unknown>) => {
    calls.push({ command, args });
    return Promise.resolve(answer(command, args));
  },
}));
const notify = vi.fn();
const runTask = vi.fn();
vi.mock("../lib/activity", () => ({ useActivity: () => ({ notify, runTask }) }));
const confirm = vi.fn();
vi.mock("../lib/ui", () => ({ useUi: () => ({ confirm }) }));
vi.mock("../lib/engine", () => ({ useActiveKind: () => "wslc" }));
vi.mock("@tauri-apps/api/event", () => ({ listen: () => Promise.resolve(() => {}) }));

const { StackBanners, StackLine, stackPortsFact, worktreeFact } = await import("../components/Stacks");

afterEach(() => {
  cleanup();
  calls.length = 0;
  notify.mockReset();
  runTask.mockReset();
  confirm.mockReset();
});

const SHOP = "C:\\Users\\dev\\src\\shop";
const TREE = "C:\\Users\\dev\\src\\shop-wt\\feature-cart";
const STACK: Stack = {
  base: "shop",
  repo: SHOP,
  repoName: "shop",
  worktree: TREE,
  branch: "feature/cart",
  ports: [
    { service: "web", container: 80, protocol: "tcp", requested: 8080, host: 43_080 },
    { service: "api", container: 3000, protocol: "tcp", requested: 3000, host: 43_000 },
  ],
  domains: [],
  missing: false,
};
const APP: AppModel = {
  name: "shop-feature-cart",
  provider: "compose",
  file: `${TREE}\\compose.yaml`,
  dir: TREE,
  workloads: [],
  networks: [],
  volumes: [
    { key: "pgdata", name: "shop-feature-cart_pgdata", external: false },
    { key: "shared", name: "shared", external: true },
  ],
  endpoints: [],
  edges: [],
  status: { phase: "up", longRunning: 5, longRunningUp: 5, inits: 0, initsDone: 0, detail: null },
  running: 5,
  openedMs: null,
  missing: false,
  watch: { workloads: [], issues: [] },
  git: { repo: SHOP, repoKey: "c:/users/dev/src/shop", repoName: "shop", worktree: TREE, branch: "feature/cart" },
  stack: STACK,
};

const flag = (patch: Partial<Feature> = {}): FeaturesView => ({
  environment: null,
  features: [
    {
      id: "parallel-stacks",
      title: "Parallel stacks",
      summary: "",
      effects: [],
      docs: "apps#parallel-stacks",
      restart: false,
      shipped: true,
      on: false,
      active: false,
      hidden: false,
      lock: null,
      available: true,
      reason: null,
      confirmed: false,
      ...patch,
    },
  ],
});

function Where() {
  return <span data-testid="where">{useLocation().pathname + useLocation().search}</span>;
}

function wrap(node: ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={["/apps/shop-feature-cart"]}>
        <Routes>
          <Route path="*" element={<>{node}<Where /></>} />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

describe("a stack in a list", () => {
  it("says its branch and where each port went, in words a screen reader reads", () => {
    wrap(<StackLine stack={STACK} />);
    const line = document.querySelector(".stack-line")!;
    expect(line.textContent).toContain("feature/cart");
    expect(line.textContent).toContain("web 8080 → moved to 43080");
    expect(line.getAttribute("title")).toBe(TREE);
  });

  it("says its worktree is gone instead of its ports", () => {
    wrap(<StackLine stack={{ ...STACK, missing: true }} />);
    const line = document.querySelector(".stack-line")!;
    expect(line.hasAttribute("data-missing")).toBe(true);
    expect(line.textContent).toContain("its worktree is gone");
    expect(line.textContent).not.toContain("43080");
  });
});

describe("a stack's page", () => {
  it("lists its ports, opens a running one in the browser, and copies the compose command", async () => {
    answer = (command) => (command === "stack_override" ? { path: "C:\\Users\\dev\\.quayside\\stacks\\shop-feature-cart.yaml", command: "docker compose -p shop-feature-cart up -d" } : null);
    const writeText = vi.fn(() => Promise.resolve());
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
    const open = vi.fn();
    vi.stubGlobal("open", open);
    wrap(
      <dl>
        {worktreeFact(STACK)}
        {stackPortsFact(APP, STACK, true)}
      </dl>,
    );
    const ports = screen.getByRole("list", { name: "Ports shop-feature-cart moved" });
    expect(within(ports).getAllByRole("listitem")).toHaveLength(2);
    expect(screen.getByText("feature/cart").closest(".fact-line")?.textContent).toBe("feature/cart in shop");
    expect(screen.getByText("feature/cart").closest(".fact-line")?.getAttribute("title")).toBe(TREE);
    expect(screen.getByRole("button", { name: "Open web 8080 moved to 43080" })).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Copy the compose command for shop-feature-cart" }));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith("docker compose -p shop-feature-cart up -d"));
    expect(calls.find((c) => c.command === "stack_override")?.args).toEqual({ file: `${TREE}\\compose.yaml` });
    expect(notify).toHaveBeenCalledWith(expect.objectContaining({ tone: "ok", title: "Copied the compose command" }), "info");
    vi.unstubAllGlobals();
  });

  it("shows ports as text while nothing runs", () => {
    wrap(
      <dl>
        {stackPortsFact({ ...APP, running: 0 }, STACK, false)}
      </dl>,
    );
    expect(screen.queryByRole("button", { name: /^Open web/ })).toBeNull();
    expect(document.querySelectorAll(".stack-port-static")).toHaveLength(2);
  });
});

describe("banners", () => {
  it("offer to remove a stack whose worktree is gone, naming what goes, and run it as a job", async () => {
    answer = (command) => (command === "features_list" ? flag({ on: true, active: true }) : null);
    confirm.mockResolvedValue(true);
    const gone = { ...APP, running: 0, stack: { ...STACK, missing: true } };
    wrap(<StackBanners app={gone} />);
    expect(screen.getByText("shop-feature-cart's worktree is gone")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Remove Stack and Its Volumes…" }));
    await waitFor(() => expect(confirm).toHaveBeenCalled());
    const asked = confirm.mock.calls[0][0] as { title: string; confirmLabel: string; body: ReactNode };
    expect(asked.title).toBe("Remove shop-feature-cart and its volumes?");
    expect(asked.confirmLabel).toBe("Remove Stack and Its Volumes");
    render(<>{asked.body}</>);
    expect(document.body.textContent).toContain(`Its worktree ${TREE} is gone.`);
    expect(document.body.textContent).toContain("its 1 volume (shop-feature-cart_pgdata) with the data in them");
    await waitFor(() => expect(runTask).toHaveBeenCalled());
    expect(runTask.mock.calls[0][1]).toBe("Remove shop-feature-cart");
  });

  it("removes nothing when the user says no", async () => {
    answer = (command) => (command === "features_list" ? flag({ on: true, active: true }) : null);
    confirm.mockResolvedValue(false);
    wrap(<StackBanners app={{ ...APP, running: 0, stack: { ...STACK, missing: true } }} />);
    fireEvent.click(screen.getByRole("button", { name: "Remove Stack and Its Volumes…" }));
    await waitFor(() => expect(confirm).toHaveBeenCalled());
    expect(runTask).not.toHaveBeenCalled();
  });

  it("offer Labs for a worktree's file while Parallel stacks is off", async () => {
    answer = (command) => (command === "features_list" ? flag() : null);
    const plain = { ...APP, name: "shop", stack: undefined };
    wrap(<StackBanners app={plain} />);
    await waitFor(() => expect(screen.getByText(`${TREE} is a git worktree`)).toBeTruthy());
    expect(document.body.textContent).toContain("so it can't run beside the main checkout of shop. Parallel stacks gives feature/cart a name and ports of its own.");
    fireEvent.click(screen.getByRole("button", { name: "Turn On in Labs" }));
    expect(screen.getByTestId("where").textContent).toBe("/settings?section=labs&confirm=parallel-stacks");
  });

  it("say nothing when the organization holds the flag, or the app isn't in a worktree", async () => {
    answer = (command) => (command === "features_list" ? flag({ lock: { by: "policy", rule: "off", source: "HKLM" } }) : null);
    wrap(<StackBanners app={{ ...APP, name: "shop", stack: undefined }} />);
    await waitFor(() => expect(calls.some((c) => c.command === "features_list")).toBe(true));
    expect(document.querySelector(".banner")).toBeNull();
    cleanup();
    answer = (command) => (command === "features_list" ? flag() : null);
    wrap(<StackBanners app={{ ...APP, name: "shop", stack: undefined, git: { ...APP.git!, worktree: null } }} />);
    await waitFor(() => expect(calls.filter((c) => c.command === "features_list").length).toBeGreaterThan(1));
    expect(document.querySelector(".banner")).toBeNull();
  });
});
