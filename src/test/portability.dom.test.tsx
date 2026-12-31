// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AppModel } from "../lib/api";
import type { EnginePortability, PortabilityReport } from "../lib/portability";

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
vi.mock("../lib/activity", () => ({ useActivity: () => ({ notify }) }));
const confirm = vi.fn();
vi.mock("../lib/ui", () => ({ useUi: () => ({ confirm }) }));
vi.mock("../lib/engine", () => ({ useEngine: () => ({ engines: [], active: { kind: "wslc", generation: 1 } }), useActiveKind: () => "wslc" }));
vi.mock("../components/ai/useAssist", () => ({ useAssist: () => ({ button: null, panel: null }) }));

const { PortabilityChips, PortabilityPanel } = await import("../components/Portability");
const { useAskBeforeSwitch } = await import("../lib/portability");

afterEach(() => {
  cleanup();
  calls.length = 0;
  notify.mockReset();
  confirm.mockReset();
});
Element.prototype.scrollIntoView = vi.fn();

const FILE = "C:\\Users\\dev\\src\\shop\\compose.yaml";
const counts = (blockers: number, issues: number, unchecked: number, notes: number) => ({ blockers, issues, unchecked, notes });
const ready = (engine: EnginePortability["engine"], here = true): EnginePortability => ({ engine, here, status: "ready", counts: counts(0, 0, 0, 0), findings: [] });

const REPORT: PortabilityReport = {
  kind: "app",
  name: "shop",
  file: FILE,
  engines: [
    {
      engine: "wslc",
      here: true,
      status: "blockers",
      counts: counts(1, 0, 0, 0),
      findings: [
        {
          key: "init",
          verdict: "blocker",
          services: ["worker"],
          title: "worker asks for an init process",
          detail: "WSL Containers can't run an init process in a container.",
          fix: "Remove init: true; most programs run fine as a container's first process, or run the app on Docker Engine, Podman or Apple Containers.",
          fixes: ["remove:worker:init"],
          fixTitle: "Remove init: true from worker",
        },
      ],
    },
    ready("docker"),
    { engine: "podman", here: true, status: "unchecked", counts: counts(0, 0, 1, 0), findings: [{ key: "limits", verdict: "unchecked", services: ["api"], title: "api has memory or CPU limits", detail: "Podman applies them on a rootful machine.", fix: "If Podman refuses them, turn on Rootful in Settings > Engines." }] },
    {
      engine: "apple",
      here: false,
      status: "blockers",
      counts: counts(1, 0, 0, 0),
      caveat: "Apple's containers run on Macs with Apple silicon, so this is what such a Mac would find.",
      findings: [
        {
          key: "health-gate",
          verdict: "blocker",
          services: ["api"],
          title: "api waits for db to be healthy",
          detail: "Apple's containers never report healthy, so what waits for that doesn't start.",
          fix: "Have api wait for db to start instead.",
          snippet: "depends_on:\n  db:\n    condition: service_started",
        },
      ],
    },
  ],
  rows: [
    { key: "init", setting: "init: true", services: ["worker"], verdicts: ["blocker", "works", "works", "works"] },
    { key: "health-gate", setting: "depends_on with condition: service_healthy", services: ["api"], verdicts: ["works", "works", "works", "blocker"] },
  ],
  checked: 29,
  tookUs: 640,
};

function wrap(children: ReactNode, route = "/apps/shop?tab=portability", client = new QueryClient({ defaultOptions: { queries: { retry: false } } })) {
  return (
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={[route]}>{children}</MemoryRouter>
    </QueryClientProvider>
  );
}

beforeEach(() => {
  answer = (command) => (command === "app_portability" ? REPORT : null);
});

describe("an app's portability", () => {
  it("puts each engine's verdict under the header, each a link to its tab", async () => {
    render(wrap(<PortabilityChips name="shop" file={FILE} />));
    const group = await screen.findByRole("group", { name: "How shop runs on each engine" });
    const links = within(group).getAllByRole("link");
    expect(links.map((l) => l.textContent)).toEqual(["WSL Containers: 1 blocker", "Docker: ready", "Podman: 1 not checked", "Apple: 1 blocker"]);
    expect(links[1].getAttribute("href")).toContain("/apps/shop?tab=portability&engine=docker");
    expect(calls).toEqual([{ command: "app_portability", args: { file: FILE, detected: [] } }]);
  });

  it("shows nothing for an app without a compose file, and reads nothing", () => {
    render(wrap(<PortabilityChips name="shop" file={null} />));
    expect(screen.queryByRole("group")).toBeNull();
    expect(calls).toEqual([]);
  });

  it("lists one engine's findings at a time, with what Quayside can change and the whole table", async () => {
    render(wrap(<PortabilityPanel name="shop" file={FILE} />));
    await screen.findByRole("heading", { name: "shop on WSL Containers" });
    expect(screen.getByText("worker asks for an init process")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Remove init: true from worker…" })).toBeTruthy();
    fireEvent.click(screen.getByRole("radio", { name: /Apple Containers/ }));
    expect(screen.getByRole("heading", { name: "shop on Apple Containers" })).toBeTruthy();
    expect(screen.getByText(/this is what such a Mac would find/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Remove/ })).toBeNull();
    fireEvent.click(screen.getByRole("radio", { name: /Docker Engine/ }));
    expect(screen.getByText("Docker Engine runs everything in compose.yaml as written.")).toBeTruthy();
    const table = screen.getByRole("table");
    const rows = within(table).getAllByRole("row");
    expect(within(rows[1]).getAllByRole("cell").map((c) => c.textContent)).toEqual(["Blocker", "Works", "Works", "Works"]);
  });

  it("shows a change as a diff, writes it on asking, and undoes it", async () => {
    answer = (command) =>
      ({
        app_portability: REPORT,
        portability_fix_preview: {
          file: FILE,
          hash: "0c89e394af3edf33",
          fixes: [{ id: "remove:worker:init", title: "Remove init: true from worker" }],
          diff: [
            { kind: "context", old: 60, new: 60, text: "    image: shop-worker:latest" },
            { kind: "remove", old: 61, new: null, text: "    init: true" },
          ],
        },
        portability_fix_apply: { file: FILE, title: "Removed init: true from worker in compose.yaml", fixed: 1, undo: "u1" },
        portability_fix_undo: { file: FILE, title: "Undid “Removed init: true from worker in compose.yaml”" },
      })[command];
    render(wrap(<PortabilityPanel name="shop" file={FILE} />));
    fireEvent.click(await screen.findByRole("button", { name: "Remove init: true from worker…" }));
    const dialog = await screen.findByRole("dialog", { name: "Change compose.yaml?" });
    await within(dialog).findByText("init: true", { exact: false });
    expect(calls.some((c) => c.command === "portability_fix_apply")).toBe(false);
    await act(async () => fireEvent.click(within(dialog).getByRole("button", { name: "Make Change" })));
    await waitFor(() => expect(calls.find((c) => c.command === "portability_fix_apply")?.args).toEqual({ file: FILE, fixes: ["remove:worker:init"], hash: "0c89e394af3edf33" }));
    await waitFor(() => expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: "Removed init: true from worker in compose.yaml", action: expect.objectContaining({ label: "Undo" }) }), "info"));
    const undo = await screen.findByRole("button", { name: "Undo" });
    await act(async () => fireEvent.click(undo));
    await waitFor(() => expect(calls.find((c) => c.command === "portability_fix_undo")?.args).toEqual({ undo: "u1" }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Undo" })).toBeNull());
  });

  it("says why when it can't read the file, and checks again on asking", async () => {
    answer = (command) => (command === "app_portability" ? Promise.reject({ code: "io", message: "The file is in use by another process.", detail: null }) : null);
    render(wrap(<PortabilityPanel name="shop" file={FILE} />));
    expect(await screen.findByText("Couldn't check shop")).toBeTruthy();
    answer = (command) => (command === "app_portability" ? REPORT : null);
    fireEvent.click(screen.getByRole("button", { name: "Try Again" }));
    await screen.findByRole("heading", { name: "shop on WSL Containers" });
  });
});

describe("switching engines", () => {
  function Guard({ onReady }: { onReady: (ask: (kind: "docker" | "apple" | "wslc") => Promise<boolean>) => void }) {
    onReady(useAskBeforeSwitch());
    return null;
  }

  async function guard(apps: Partial<AppModel>[]) {
    const client = new QueryClient();
    client.setQueryData(["wslc", "apps"], apps);
    let ask: (kind: "docker" | "apple" | "wslc") => Promise<boolean> = async () => false;
    render(wrap(<Guard onReady={(a) => (ask = a)} />, "/", client));
    return ask;
  }

  it("goes straight on when nothing stops the apps there", async () => {
    const ask = await guard([{ name: "shop", file: FILE, missing: false }]);
    expect(await ask("docker")).toBe(true);
    expect(confirm).not.toHaveBeenCalled();
  });

  it("asks first when an app has a blocker on the new engine, and does what the answer says", async () => {
    answer = (command) => (command === "app_portability" ? { ...REPORT, engines: [ready("wslc"), ...REPORT.engines.slice(1, 3), { ...REPORT.engines[0], engine: "apple" }] } : null);
    const ask = await guard([{ name: "shop", file: FILE, missing: false }, { name: "k8s", file: null, missing: false }]);
    confirm.mockResolvedValueOnce(false);
    expect(await ask("apple")).toBe(false);
    expect(confirm).toHaveBeenCalledWith(expect.objectContaining({ title: "Switch to Apple Containers?", confirmLabel: "Switch Anyway" }));
    expect(calls.filter((c) => c.command === "app_portability")).toHaveLength(1);
  });

  it("asks nothing without apps it can read", async () => {
    const ask = await guard([]);
    expect(await ask("docker")).toBe(true);
    expect(await ask("wslc")).toBe(true);
    expect(calls).toEqual([]);
  });
});
