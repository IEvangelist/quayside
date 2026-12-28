// @vitest-environment jsdom
/**
 * Bake, builders and BuildKit history over the demo's fixtures (docs/specs/w2-builds-bake.md): the
 * Bake page reads a definition, chooses a group and runs it; the Build dialog's Advanced section
 * sends a builder and cache options; Create a Builder shows its commands and its steps; builder rows
 * offer only what a builder can do; and BuildKit's records open, export and leave the history.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers, type Handler } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import { sender } from "../../demo/fixtures/plumbing";
import { engines } from "../../demo/fixtures/world";
import { BuildDialog } from "../components/BuildDialog";
import { Builders } from "../components/Builders";
import { BuildkitHistory } from "../components/BuildkitHistory";
import type { Builder, BuildStep, EngineKind } from "../lib/api";
import { ActivityProvider } from "../lib/activity";
import type { HistoryDetail, HistoryList, RunReport, SetupReport } from "../lib/buildkit";
import { EngineProvider, useEngine } from "../lib/engine";
import { PreferencesProvider } from "../lib/preferences";
import { UiProvider } from "../lib/ui";
import { UpdatesProvider } from "../lib/updates";
import { BakePage } from "../pages/Bake";

beforeAll(() => {
  class Inert {
    observe() {}
    unobserve() {}
    disconnect() {}
  }
  vi.stubGlobal("ResizeObserver", Inert);
  vi.stubGlobal("IntersectionObserver", Inert);
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
  HTMLCanvasElement.prototype.getContext = (() => null) as typeof HTMLCanvasElement.prototype.getContext;
  Element.prototype.scrollTo = () => {};
  Element.prototype.scrollIntoView = () => {};
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 1600 });
  installMocks();
});

const original = { ...handlers };
afterEach(() => {
  cleanup();
  Object.assign(handlers, original);
});

function answer(command: string, handler: Handler) {
  const spy = vi.fn(handler);
  handlers[command] = spy;
  return spy;
}

/** Makes `kind` the active engine, ready. */
function activeEngine(kind: EngineKind) {
  answer("engines_bootstrap", () => ({
    engines: engines.map((e) => (e.kind === kind ? { ...e, state: { kind: "ready", version: "version" in e.state && e.state.version ? e.state.version : "5.6.2" } } : e)),
    active: { kind, generation: 1 },
  }));
}

function Connected({ children }: { children: ReactNode }) {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <>{children}</> : null;
}

function show(at: string, children: ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={[at]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <UpdatesProvider>
                <UiProvider>
                  <main id="main">
                    <Connected>{children}</Connected>
                  </main>
                </UiProvider>
              </UpdatesProvider>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>,
  );
  return userEvent.setup({ delay: null });
}

const SHOP = "C:\\src\\shop";
const bakeAt = (extra = "") => `/builds/bake?folder=${encodeURIComponent(SHOP)}${extra}`;
const done = (n: number, status: BuildStep["status"] = "done"): BuildStep[] => Array.from({ length: n }, (_, i) => ({ index: i + 1, total: n, instruction: `RUN step ${i + 1}`, status, output: [] }));

describe("the Bake page", () => {
  it("reads the definition, bakes a group and says how it went", async () => {
    activeEngine("docker");
    const read = answer("bake_read", original.bake_read);
    const ran = answer("bake_run", (a) => {
      const send = sender<RunReport>(a.onProgress);
      const report: RunReport = {
        run: "r1",
        finished: true,
        error: null,
        targets: ["node-base", "api", "worker", "web", "api-test"].map((name, i) => ({ name, build: `b${i}`, status: "succeeded", progress: { steps: name === "node-base" ? done(3, "cached") : done(4), exporting: false, error: null } })),
      };
      send(report);
      return Promise.resolve(report);
    });
    const user = show(bakeAt(), <BakePage />);
    expect(await screen.findByRole("heading", { name: "Bake shop" }, { timeout: 10_000 })).toBeTruthy();
    await screen.findByRole("group", { name: "api-test" }, { timeout: 10_000 });
    expect(read).toHaveBeenCalledWith(expect.objectContaining({ engine: "docker", source: { folder: SHOP, files: [] } }));
    expect(screen.getByRole("status").textContent).toBe("Builds node-base, api, worker and web, with what they build on first.");

    await user.click(screen.getByRole("button", { name: "ci · 4: api, worker, web, api-test" }));
    expect(screen.getByRole("status").textContent).toBe("Builds node-base, api, worker, web and api-test, with what they build on first.");
    await user.click(screen.getByRole("button", { name: "Bake ci" }));
    await waitFor(() => expect(ran).toHaveBeenCalledTimes(1));
    expect(ran.mock.calls[0][0]).toMatchObject({ engine: "docker", request: { source: { folder: SHOP, files: [] }, targets: ["ci"], options: { builder: null, noCache: false, pull: false } } });
    expect(await screen.findByText("Baked node-base, api, worker, web and api-test")).toBeTruthy();
    expect(screen.getByText(/3 of 19 steps came from the cache/)).toBeTruthy();
    expect(screen.getAllByRole("link", { name: /^Cached\. View the build of node-base|View the build of node-base/ }).length).toBeGreaterThan(0);
  }, 30_000);

  it("shows why Bake can't read a file, with what Bake said", async () => {
    activeEngine("docker");
    answer("bake_read", () => Promise.reject({ code: "command", message: 'docker-bake.hcl:14,25-33: Unknown variable; There is no variable named "REGISTRY".', detail: "ERROR: docker-bake.hcl:14,25-33: Unknown variable" }));
    show(bakeAt(`&file=${encodeURIComponent(`${SHOP}\\docker-bake.hcl`)}`), <BakePage />);
    expect(await screen.findByText("Bake couldn't read docker-bake.hcl", {}, { timeout: 10_000 })).toBeTruthy();
    expect(screen.getByText(/There is no variable named "REGISTRY"/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Read Again" })).toBeTruthy();
  }, 30_000);

  it("says why Bake isn't there on WSL Containers, without asking it", async () => {
    activeEngine("wslc");
    const read = answer("bake_read", original.bake_read);
    show(bakeAt(), <BakePage />);
    expect(await screen.findByText("Bake isn't available on WSL Containers", {}, { timeout: 10_000 })).toBeTruthy();
    expect(screen.getByText(/can't read the files on this PC/)).toBeTruthy();
    expect(read).not.toHaveBeenCalled();
  }, 30_000);
});

describe("the Build dialog's Advanced section", () => {
  it("sends the builder and the cache options", async () => {
    activeEngine("docker");
    const built = answer("image_build", () => new Promise(() => {}));
    const user = show("/builds", <BuildDialog isOpen onClose={() => {}} onStarted={() => {}} />);
    const dialog = await screen.findByRole("dialog", { name: "Build an Image" }, { timeout: 10_000 });
    await user.type(within(dialog).getByRole("textbox", { name: "Folder" }), "C:\\src\\shop\\api");
    await user.click(within(dialog).getByRole("button", { name: /^Advanced/ }));
    await user.click(await within(dialog).findByRole("button", { name: /^The one in use/ }));
    await user.click(await screen.findByRole("option", { name: "multiarch" }));
    await user.click(within(dialog).getByRole("button", { name: "Add Cache Source" }));
    await user.click(within(within(dialog).getByRole("radiogroup", { name: "Where the cache is" })).getByRole("radio", { name: "Registry" }));
    await user.type(within(dialog).getByRole("textbox", { name: "Cache image reference" }), "ghcr.io/contoso/shop-api:cache");
    await user.click(within(within(dialog).getByRole("radiogroup", { name: "Save the cache to" })).getByRole("radio", { name: "Folder" }));
    await user.type(within(dialog).getByRole("textbox", { name: "Folder to save the cache in" }), "C:\\cache\\shop");
    await user.click(within(dialog).getByRole("checkbox", { name: /Every stage/ }));
    expect(within(dialog).getByRole("button", { name: /^Advanced/ }).textContent).toContain("Builder multiarch, reads a cache from 1 place and saves its cache to a folder");
    await user.click(within(dialog).getByRole("button", { name: "Build" }));
    await waitFor(() => expect(built).toHaveBeenCalledTimes(1));
    expect(built.mock.calls[0][0].spec).toMatchObject({
      context: "C:\\src\\shop\\api",
      builder: "multiarch",
      cacheFrom: [{ kind: "registry", location: "ghcr.io/contoso/shop-api:cache", allStages: false }],
      cacheTo: { kind: "local", location: "C:\\cache\\shop", allStages: true },
    });
  }, 30_000);

  it("holds a build back on a cache problem and opens Advanced to show it", async () => {
    activeEngine("docker");
    const built = answer("image_build", () => new Promise(() => {}));
    const user = show("/builds", <BuildDialog isOpen onClose={() => {}} onStarted={() => {}} />);
    const dialog = await screen.findByRole("dialog", { name: "Build an Image" }, { timeout: 10_000 });
    await user.type(within(dialog).getByRole("textbox", { name: "Folder" }), "C:\\src\\shop\\api");
    await user.click(within(dialog).getByRole("button", { name: /^Advanced/ }));
    await user.click(within(dialog).getByRole("button", { name: "Add Cache Source" }));
    await user.click(within(dialog).getByRole("button", { name: /^Advanced/ }));
    await user.click(within(dialog).getByRole("button", { name: "Build" }));
    expect(await within(dialog).findByText("Choose a folder for the cache.")).toBeTruthy();
    expect(built).not.toHaveBeenCalled();
  }, 30_000);

  it("keeps each cache kind in view on WSL Containers, disabled, with the reason", async () => {
    activeEngine("wslc");
    const user = show("/builds", <BuildDialog isOpen onClose={() => {}} />);
    const dialog = await screen.findByRole("dialog", { name: "Build an Image" }, { timeout: 10_000 });
    await user.click(within(dialog).getByRole("button", { name: /^Advanced/ }));
    const saveTo = within(dialog).getByRole("radiogroup", { name: "Save the cache to" });
    for (const name of ["Folder", "Registry", "Inside the image"]) expect((within(saveTo).getByRole("radio", { name }) as HTMLInputElement).disabled).toBe(true);
    expect(within(dialog).getByText("Folder, Registry and Inside the image: WSL Containers' build has no cache options. Use Docker Engine to read or save a build cache.")).toBeTruthy();
    expect(within(dialog).getByText(/wslc build can't use another/)).toBeTruthy();
    expect((within(dialog).getByRole("button", { name: "Add Cache Source" }) as HTMLButtonElement).disabled).toBe(true);
  }, 30_000);
});

const builders: Builder[] = [
  { name: "default", driver: "docker", current: true, status: "running", buildkit: "v0.35.2", platforms: ["linux/amd64"], nodes: 1, error: null, details: [] },
  { name: "multiarch", driver: "docker-container", current: false, status: "running", buildkit: "v0.35.2", platforms: ["linux/amd64", "linux/arm64"], nodes: 1, error: null, details: [] },
];

describe("builders", () => {
  it("shows the commands a new builder runs, then its steps and verdict", async () => {
    activeEngine("docker");
    answer("buildx_builders", () => builders);
    const plan = answer("builder_plan", original.builder_plan);
    const created = answer("builder_create", (a) => {
      const send = sender<SetupReport>(a.onReport);
      const step = (id: string, title: string, summary: string) => ({ id, title, status: "pass" as const, summary, explanation: null, evidence: [], elapsedMs: 120 });
      const report: SetupReport = {
        name: "arm",
        steps: [step("create", "Make the builder", "Made arm with the docker-container driver."), step("start", "Start BuildKit", "BuildKit is running."), step("platforms", "Read what it builds", "BuildKit v0.35.2. Builds linux/arm64.")],
        verdict: { status: "pass", summary: "arm is ready", fix: null, snippet: null },
        created: true,
        builder: null,
      };
      send(report);
      return Promise.resolve(report);
    });
    const user = show("/builds?create=builder", <Builders />);
    const dialog = await screen.findByRole("dialog", { name: "Create a Builder" }, { timeout: 10_000 });
    await user.type(within(dialog).getByRole("textbox", { name: "Name" }), "multiarch");
    await user.click(within(dialog).getByRole("button", { name: "Create Builder" }));
    expect(within(dialog).getByText("There's already a builder called multiarch. Choose another name.")).toBeTruthy();
    await user.clear(within(dialog).getByRole("textbox", { name: "Name" }));
    await user.type(within(dialog).getByRole("textbox", { name: "Name" }), "arm");
    await user.click(within(dialog).getByRole("button", { name: "linux/arm64" }));
    expect(await within(dialog).findByText("docker buildx create --name arm --driver docker-container --platform linux/arm64 --driver-opt default-load=true", {}, { timeout: 5_000 })).toBeTruthy();
    expect(within(dialog).getByText("docker buildx inspect --bootstrap arm")).toBeTruthy();
    expect(plan).toHaveBeenCalled();
    await user.click(within(dialog).getByRole("button", { name: "Create Builder" }));
    await waitFor(() => expect(created).toHaveBeenCalledTimes(1));
    expect(created.mock.calls[0][0].spec).toEqual({ name: "arm", driver: { kind: "dockerContainer", image: null }, platforms: ["linux/arm64"], load: true, makeDefault: false });
    await waitFor(() => expect(within(dialog).getByRole("status").textContent).toBe("arm is ready"));
    expect(within(dialog).getByRole("list", { name: "Steps making arm" }).querySelectorAll("li")).toHaveLength(3);
    expect(within(dialog).getByRole("button", { name: "Done" })).toBeTruthy();
  }, 30_000);

  it("offers only what each builder can do, and removes one after asking", async () => {
    activeEngine("docker");
    answer("buildx_builders", () => builders);
    const removed = answer("builder_remove", () => null);
    const user = show("/builds", <Builders />);
    await user.click(await screen.findByRole("button", { name: "More actions for default" }, { timeout: 10_000 }));
    const own = (await screen.findByRole("menu")).textContent;
    expect(own).toContain("Inspect…");
    expect(own).not.toContain("Remove…");
    expect(own).not.toContain("Stop");
    expect(own).not.toContain("Use for Builds");
    await user.keyboard("{Escape}");
    await user.click(screen.getByRole("button", { name: "More actions for multiarch" }));
    const menu = await screen.findByRole("menu");
    expect(within(menu).getByRole("menuitem", { name: "Use for Builds" })).toBeTruthy();
    expect(within(menu).getByRole("menuitem", { name: "Stop" })).toBeTruthy();
    await user.click(within(menu).getByRole("menuitem", { name: "Remove…" }));
    const confirm = await screen.findByRole("alertdialog", { name: "Remove multiarch?" });
    expect(confirm.textContent).toContain("Images it put into the engine stay.");
    await user.click(within(confirm).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(removed).toHaveBeenCalledWith(expect.objectContaining({ engine: "docker", name: "multiarch" })));
  }, 30_000);

  it("says why there's nothing to make on WSL Containers", async () => {
    activeEngine("wslc");
    show("/builds", <Builders />);
    expect(await screen.findByText(/wslc build can't use another, so Quayside doesn't make or choose builders there/, {}, { timeout: 10_000 })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Create Builder…" })).toBeNull();
  }, 30_000);
});

describe("BuildKit history", () => {
  const list: HistoryList = {
    ability: { list: true, inspect: true, export: true, remove: true, import: false, reason: null, importReason: "Import loads a build into Docker Desktop's Builds view, and Docker Desktop isn't the engine here." },
    records: [
      { reference: "default/default/aaa", id: "aaa", name: "web", status: "completed", createdMs: Date.now() - 60_000, completedMs: Date.now() - 50_000, totalSteps: 7, completedSteps: 7, cachedSteps: 3 },
      { reference: "default/default/bbb", id: "bbb", name: "api", status: "error", createdMs: Date.now() - 90_000, completedMs: Date.now() - 80_000, totalSteps: 8, completedSteps: 6, cachedSteps: 3 },
    ],
    more: false,
  };
  const failed: HistoryDetail = {
    id: "bbb",
    name: "api",
    context: "C:\\src\\shop\\api",
    dockerfile: "Dockerfile",
    target: null,
    platforms: ["linux/amd64"],
    namedContexts: [{ key: "base", value: "target:node-base" }],
    buildArgs: [{ key: "NODE_ENV", value: "production" }],
    labels: [],
    status: "failed",
    startedMs: Date.now() - 90_000,
    completedMs: Date.now() - 80_000,
    durationMs: 10_000,
    totalSteps: 8,
    completedSteps: 6,
    cachedSteps: 3,
    imageResolveMode: "local",
    vcsRepository: null,
    vcsRevision: null,
    materials: [{ uri: "pkg:docker/node@22-alpine", digests: ["sha256:abc"] }],
    attachments: [],
    error: { message: 'process "/bin/sh -c npm ci" did not complete successfully: exit code: 1', step: "[build 3/6] RUN npm ci", logs: ["npm error Missing: zod@4.1.12 from lock file"], source: "Dockerfile:5\n   4 | >>> RUN npm ci" },
  };

  it("lists what BuildKit recorded, opens a record and removes one after asking", async () => {
    activeEngine("docker");
    answer("buildx_builders", () => builders);
    answer("buildkit_history", () => list);
    const inspected = answer("buildkit_history_inspect", () => failed);
    const removed = answer("buildkit_history_remove", () => null);
    const user = show("/builds", <BuildkitHistory />);
    const table = await screen.findByRole("grid", { name: "BuildKit history" }, { timeout: 10_000 });
    expect(within(table).getByText("web")).toBeTruthy();
    expect(screen.getByText(/Docker Desktop isn't the engine here/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Import…" })).toBeNull();

    await user.click(screen.getByRole("button", { name: "More actions for api" }));
    await user.click(await screen.findByRole("menuitem", { name: "Inspect…" }));
    const detail = await screen.findByRole("dialog", { name: "api" });
    expect(inspected).toHaveBeenCalledWith(expect.objectContaining({ engine: "docker", builder: null, id: "bbb" }));
    expect(await within(detail).findByText("[build 3/6] RUN npm ci failed")).toBeTruthy();
    expect(within(detail).getByText("npm error Missing: zod@4.1.12 from lock file")).toBeTruthy();
    expect(within(detail).getByText("NODE_ENV")).toBeTruthy();
    await user.click(within(detail).getByRole("button", { name: "Close" }));

    await user.click(screen.getByRole("button", { name: "More actions for api" }));
    await user.click(await screen.findByRole("menuitem", { name: "Remove from History…" }));
    const confirm = await screen.findByRole("alertdialog", { name: "Remove api from BuildKit's history?" });
    await user.click(within(confirm).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(removed).toHaveBeenCalledWith(expect.objectContaining({ engine: "docker", builder: null, id: "bbb" })));
  }, 30_000);

  it("says why there's no history when Buildx is too old", async () => {
    activeEngine("docker");
    answer("buildx_builders", () => builders);
    answer("buildkit_history", () => ({ ability: { list: false, inspect: false, export: false, remove: false, import: false, reason: "This Buildx has no history command. Buildx 0.23 or later has it.", importReason: null }, records: [], more: false }));
    show("/builds", <BuildkitHistory />);
    expect(await screen.findByText("This Buildx has no history command. Buildx 0.23 or later has it.", {}, { timeout: 10_000 })).toBeTruthy();
  }, 30_000);
});
