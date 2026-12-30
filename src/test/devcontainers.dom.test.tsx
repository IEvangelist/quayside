// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes, useLocation } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers, type Handler } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import { sender } from "../../demo/fixtures/plumbing";
import { ActivityProvider } from "../lib/activity";
import type { AppModel } from "../lib/api";
import type { DevConfig, DevContainerApp, DevTools, JobEvent } from "../lib/devcontainers";
import { EngineProvider, useEngine } from "../lib/engine";
import { PreferencesProvider } from "../lib/preferences";

const confirm = vi.fn(async () => true);
const noop = () => {};
vi.mock("../lib/ui", async (original) => ({
  ...(await original<typeof import("../lib/ui")>()),
  useUi: () => ({ confirm, openPull: noop, setPaletteOpen: noop, setActivityOpen: noop, toggleSidebar: noop, openSignIn: noop, openBuild: noop, setShortcutsOpen: noop }),
}));

const { AppsPage } = await import("../pages/Apps");
const { DevContainerPage } = await import("../pages/DevContainer");
const { runStore } = await import("../lib/devcontainers");

beforeAll(() => {
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  Element.prototype.scrollIntoView = () => {};
  installMocks();
});

const original = { ...handlers };
afterEach(() => {
  cleanup();
  Object.assign(handlers, original);
  confirm.mockClear();
  for (const r of runStore.list()) runStore.patch(r.key, () => ({ status: "succeeded" }));
  for (const r of runStore.list()) runStore.dismiss(r.key);
});

function answer(command: string, handler: Handler) {
  const spy = vi.fn(handler);
  handlers[command] = spy;
  return spy;
}

let where = "";
function Where() {
  const location = useLocation();
  where = `${location.pathname}${location.search}`;
  return null;
}

function Connected() {
  const { phase, active } = useEngine();
  if (phase !== "ready" || !active) return null;
  return (
    <Routes>
      <Route path="/apps" element={<AppsPage />} />
      <Route path="/apps/devcontainer/:key" element={<DevContainerPage />} />
    </Routes>
  );
}

function renderAt(route: string) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={[route]}>
          <Where />
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <main id="main">
                <Connected />
              </main>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>,
  );
}

const config = (over: Partial<DevConfig> = {}): DevConfig => ({
  name: null,
  source: { kind: "image", image: "mcr.microsoft.com/devcontainers/typescript-node:1-22-bookworm" },
  features: [],
  forwardPorts: [],
  appPorts: [],
  lifecycle: [],
  remoteUser: null,
  containerUser: null,
  workspaceFolder: null,
  extensions: [],
  shutdownAction: null,
  runArgs: [],
  mounts: [],
  env: [],
  hostRequirements: [],
  ...over,
});

interface Shape {
  key: string;
  name: string;
  folder: string;
  containers: { name: string; service?: string }[];
  config?: DevConfig | null;
  problem?: DevContainerApp["devcontainer"]["problem"];
  composeProject?: string | null;
  openedMs?: number | null;
}

function devApp(s: Shape): DevContainerApp {
  const container = (name: string, containerId: string | null) => ({
    name,
    role: "main" as const,
    sidecarOf: null,
    containerId,
    containerName: containerId ? name : null,
    image: "vsc-image",
    build: true,
    state: containerId ? ("running" as const) : null,
    health: null,
    healthcheck: false,
    exitCode: null,
    ports: [],
    networks: [],
    mounts: [],
  });
  const containers = s.containers.map((c, i) => ({ ...container(c.service ?? c.name, `${s.key}${i}`.padEnd(64, "0")), containerName: c.name }));
  const workloads = (containers.length ? containers : [container(s.name, null)]).map((c) => ({ name: c.name, replicas: 1, containers: [c] }));
  const running = containers.length;
  return {
    name: s.name,
    provider: "devcontainer",
    file: null,
    dir: s.folder,
    workloads,
    networks: [],
    volumes: [],
    endpoints: [],
    edges: [],
    status: { phase: running ? "up" : "notStarted", longRunning: workloads.length, longRunningUp: running, inits: 0, initsDone: 0, detail: null },
    running,
    openedMs: s.openedMs ?? null,
    missing: false,
    watch: { workloads: [], issues: [] },
    devcontainer: {
      key: s.key,
      folder: s.folder,
      configFile: `${s.folder}\\.devcontainer\\devcontainer.json`,
      config: s.config === undefined ? config() : s.config,
      problem: s.problem ?? null,
      configMissing: false,
      unreadable: null,
      variant: null,
      composeProject: s.composeProject ?? null,
      service: s.composeProject ? "app" : null,
      workspaceFolder: `/workspaces/${s.name}`,
      timelineApp: s.composeProject ?? `dev-container-${s.key}`,
      uri: `vscode-remote://dev-container+00/workspaces/${s.name}`,
      openedMs: s.openedMs ?? null,
      labeled: running > 0,
    },
  };
}

const FEATURES = [
  { id: "ghcr.io/devcontainers/features/docker-outside-of-docker:1", options: [] },
  { id: "ghcr.io/devcontainers/features/github-cli:1", options: [{ name: "version", value: "latest" }] },
];
const STOREFRONT = devApp({
  key: "5f0a1b2c3d4e",
  name: "storefront",
  folder: "C:\\src\\storefront",
  containers: [{ name: "vigorous_hopper" }],
  config: config({ features: FEATURES, lifecycle: [{ hook: "postCreateCommand", onHost: false, commands: [{ name: null, command: "npm ci" }] }] }),
});
const INVENTORY = devApp({
  key: "7a8b9c0d1e2f",
  name: "inventory",
  folder: "C:\\src\\inventory",
  containers: [
    { name: "inventory_devcontainer-app-1", service: "app" },
    { name: "inventory_devcontainer-db-1", service: "db" },
  ],
  config: config({ source: { kind: "compose", files: ["C:\\src\\inventory\\compose.yaml"], service: "app", runServices: ["app", "db"] } }),
  composeProject: "inventory_devcontainer",
});

const TOOLS: DevTools = {
  cli: { path: "C:\\Users\\dev\\AppData\\Roaming\\npm\\node_modules\\@devcontainers\\cli\\devcontainer.js", version: "0.93.0" },
  node: { path: "C:\\Program Files\\nodejs\\node.exe", version: "22.21.1" },
  code: { path: "C:\\Users\\dev\\AppData\\Local\\Programs\\Microsoft VS Code\\bin\\code.cmd", version: null },
  via: "Docker Engine's docker CLI",
  blocked: null,
  install: "npm install -g @devcontainers/cli",
};

describe("dev containers on the Apps page", () => {
  it("lists each dev container once, beside Compose apps, and opens one in VS Code with its folder, file and workspace", async () => {
    // The Compose project a dev container runs on is listed by Compose too; the dev container claims it.
    answer("apps_list", (a) => {
      const apps = original.apps_list(a) as AppModel[];
      return [...apps, { ...apps[0], name: "inventory_devcontainer", dir: "C:\\src\\inventory" }];
    });
    answer("devcontainers_list", () => [STOREFRONT, INVENTORY]);
    const open = answer("devcontainer_open_vscode", () => ({ uri: STOREFRONT.devcontainer.uri, program: "code.cmd", args: ["--folder-uri", STOREFRONT.devcontainer.uri], command: "" }));
    renderAt("/apps");
    const user = userEvent.setup();
    await screen.findByRole("link", { name: "storefront" }, { timeout: 10_000 });
    expect(screen.getByRole("link", { name: "inventory" })).toBeTruthy();
    expect(screen.getAllByRole("link", { name: "shop" }).length).toBeGreaterThan(0);
    expect(screen.queryByRole("link", { name: "inventory_devcontainer" })).toBeNull();
    expect(screen.getAllByText("Dev Container")).toHaveLength(2);

    await user.click(screen.getByRole("button", { name: "Open storefront in VS Code" }));
    expect(open).toHaveBeenCalledTimes(1);
    expect(open.mock.calls[0][0]).toMatchObject({ folder: "C:\\src\\storefront", config: "C:\\src\\storefront\\.devcontainer\\devcontainer.json", workspace: "/workspaces/storefront" });

    // The filter finds them by kind as well as by name.
    await user.type(screen.getByRole("searchbox", { name: "Filter apps" }), "dev container");
    await waitFor(() => expect(screen.queryAllByRole("link", { name: "shop" })).toHaveLength(0));
    expect(screen.getByRole("link", { name: "storefront" })).toBeTruthy();
  }, 30_000);
});

describe("a dev container's page", () => {
  it("points at the mistake in its devcontainer.json, with a caret under the spot, and keeps Rebuild off", async () => {
    const lines = ['  "portsAttributes": {', '    "4321": { "label": "Astro dev server" }', "  },", '  "postCreateCommand": "pnpm install"', '  "postAttachCommand": "pnpm dev"'];
    const docs = devApp({
      key: "0d0c5e1f2a3b",
      name: "docs-site",
      folder: "C:\\src\\docs-site",
      containers: [],
      config: null,
      openedMs: 1,
      problem: { message: "A comma is missing at the end of this line.", line: 8, column: 38, excerpt: lines.map((text, i) => ({ number: i + 5, text })) },
    });
    answer("devcontainers_list", () => [docs]);
    renderAt("/apps/devcontainer/0d0c5e1f2a3b");
    expect(await screen.findByText("devcontainer.json has a mistake on line 8", {}, { timeout: 10_000 })).toBeTruthy();
    expect(screen.getByText("Line 8, column 38: A comma is missing at the end of this line.")).toBeTruthy();
    const marked = document.querySelector(".devc-excerpt-row[data-mark]")!;
    expect(marked.textContent).toContain('"postCreateCommand": "pnpm install"');
    expect(marked.querySelector(".devc-excerpt-caret")!.textContent).toBe(`\n${" ".repeat(37)}^`);
    expect(screen.getByText("Config error")).toBeTruthy();
    expect((screen.getByRole("button", { name: "Rebuild…" }) as HTMLButtonElement).disabled).toBe(true);
    // Not built and opened here: Forget rather than Remove.
    expect(screen.getByRole("button", { name: "Forget docs-site" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Remove docs-site" })).toBeNull();
  }, 30_000);

  it("says how to install the Dev Container CLI, and turns Rebuild on once it's there", async () => {
    answer("devcontainers_list", () => [STOREFRONT]);
    let tools: DevTools = { ...TOOLS, cli: null };
    answer("devcontainer_tools", () => tools);
    renderAt("/apps/devcontainer/5f0a1b2c3d4e?rebuild=1");
    const dialog = await screen.findByRole("dialog", {}, { timeout: 10_000 });
    expect(await within(dialog).findByText("Rebuild needs the Dev Container CLI")).toBeTruthy();
    expect(within(dialog).getByText("npm install -g @devcontainers/cli")).toBeTruthy();
    expect(within(dialog).getByText("Version 22.21.1, so npm can install the CLI.")).toBeTruthy();
    const rebuild = within(dialog).getByRole("button", { name: "Rebuild" }) as HTMLButtonElement;
    expect(rebuild.disabled).toBe(true);
    // The link's ?rebuild=1 is used once, so going back doesn't open the dialog again.
    expect(where).toBe("/apps/devcontainer/5f0a1b2c3d4e");

    tools = TOOLS;
    await userEvent.setup().click(within(dialog).getByRole("button", { name: "Check Again" }));
    await waitFor(() => expect((within(dialog).getByRole("button", { name: "Rebuild" }) as HTMLButtonElement).disabled).toBe(false));
    expect(within(dialog).queryByText("Rebuild needs the Dev Container CLI")).toBeNull();
  }, 30_000);

  it("rebuilds with the Dev Container CLI, step by step, and says so in the dialog rather than a toast", async () => {
    answer("devcontainers_list", () => [STOREFRONT]);
    answer("devcontainer_tools", () => TOOLS);
    const job = answer("devcontainer_job", (a) => {
      const send = sender<JobEvent>(a.onEvent);
      send({ kind: "steps", steps: [{ id: "remove", title: "Remove the old container" }, { id: "image", title: "Build the image with its features" }, { id: "hook:postCreateCommand", title: "Run postCreateCommand" }] });
      send({ kind: "step", id: "remove", status: "done", summary: null, elapsedMs: 640 });
      send({ kind: "step", id: "image", status: "done", summary: null, elapsedMs: 21_400 });
      send({ kind: "log", lines: ["added 812 packages in 18s"] });
      send({ kind: "step", id: "hook:postCreateCommand", status: "done", summary: null, elapsedMs: 18_700 });
      return Promise.resolve(null);
    });
    renderAt("/apps/devcontainer/5f0a1b2c3d4e");
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: "Rebuild…" }, { timeout: 10_000 }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText(/Removes its container, with anything changed inside it outside \/workspaces\/storefront/)).toBeTruthy();
    expect(within(dialog).getByText("Adds 2 features: docker-outside-of-docker and github-cli.")).toBeTruthy();
    expect(within(dialog).getByText("Runs postCreateCommand in the new container.")).toBeTruthy();
    await user.click(within(dialog).getByRole("checkbox", { name: "Build without the cache" }));
    await user.click(await within(dialog).findByRole("button", { name: "Rebuild" }));
    expect(job).toHaveBeenCalledTimes(1);
    expect(job.mock.calls[0][0].op).toEqual({ action: "rebuild", key: "5f0a1b2c3d4e", noCache: true });
    expect(await within(dialog).findByRole("heading", { name: "storefront is rebuilt" })).toBeTruthy();
    const steps = within(dialog).getByRole("list", { name: "Steps rebuilding storefront" });
    const read = (li: HTMLElement) => [li.querySelector(".trace-step-title")?.textContent, li.querySelector(".step-time")?.textContent];
    expect(within(steps).getAllByRole("listitem").map(read)).toEqual([
      ["Remove the old container", "640 ms"],
      ["Build the image with its features", "21.4 s"],
      ["Run postCreateCommand", "18.7 s"],
    ]);
    await user.click(within(dialog).getByRole("button", { name: "Show Output (1 line)" }));
    expect(within(dialog).getByText("added 812 packages in 18s")).toBeTruthy();
    // The dialog shows how it ended, so no toast says it again.
    expect(screen.queryByRole("alertdialog", { name: "Rebuilt storefront" })).toBeNull();
  }, 30_000);

  it("asks before removing its container, then acts on it", async () => {
    answer("devcontainers_list", () => [STOREFRONT]);
    const job = answer("devcontainer_job", () => Promise.resolve(null));
    renderAt("/apps/devcontainer/5f0a1b2c3d4e");
    await userEvent.setup().click(await screen.findByRole("button", { name: "Remove storefront" }, { timeout: 10_000 }));
    expect(confirm).toHaveBeenCalledWith(expect.objectContaining({ title: "Remove storefront's container?", confirmLabel: "Remove Container" }));
    const asked = (confirm.mock.calls[0] as unknown as [{ body: string }])[0];
    expect(asked.body).toContain("Your folder and its devcontainer.json stay");
    await waitFor(() => expect(job).toHaveBeenCalledTimes(1));
    expect(job.mock.calls[0][0].op).toEqual({ action: "remove", key: "5f0a1b2c3d4e", noCache: false });
    // Found only from its container, it's gone once that is, so the page goes back to Apps.
    await waitFor(() => expect(where).toBe("/apps"));
  }, 30_000);
});
