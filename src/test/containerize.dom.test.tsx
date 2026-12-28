// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers, type Handler } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import { ActivityProvider } from "../lib/activity";
import type { Proposal, WriteFile } from "../lib/containerize";
import { EngineProvider, useEngine } from "../lib/engine";
import { PreferencesProvider } from "../lib/preferences";
import { UiProvider } from "../lib/ui";
import { UpdatesProvider } from "../lib/updates";
import { ContainerizePage } from "../pages/Containerize";

beforeAll(() => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
  Element.prototype.scrollIntoView = () => {};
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

const FOLDER = "C:\\src\\catalog";

function Connected({ children }: { children: React.ReactNode }) {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <>{children}</> : null;
}

function renderPage() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={[`/builds/containerize?${new URLSearchParams({ path: FOLDER })}`]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <UpdatesProvider>
                <UiProvider>
                  <main id="main">
                    <Connected>
                      <ContainerizePage />
                    </Connected>
                  </main>
                </UiProvider>
              </UpdatesProvider>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>,
  );
}

/** The demo's drafts for catalog, with its compose.yaml already in the folder and different. */
function withComposeOfItsOwn(): Proposal {
  const p = original.craft_containerize_propose({ folder: FOLDER, choices: null }) as Proposal;
  const diff = [
    { kind: "remove" as const, old: 2, new: null, text: "  catalog:" },
    { kind: "add" as const, old: null, new: 3, text: "  web:" },
  ];
  return { ...p, files: p.files.map((f) => (f.name === "compose.yaml" ? { ...f, state: "changed" as const, current: "0123456789abcdef", diff } : f)) };
}

describe("Containerize a Folder", () => {
  it("says what it found and where each fact came from, including Quayside's own defaults", async () => {
    renderPage();
    const facts = await screen.findByLabelText("The project");
    const tile = (label: string) => within(facts).getByText(label).closest(".fact") as HTMLElement;
    expect(tile("Stack").textContent).toContain("Express on Node.js");
    expect(tile("Stack").textContent).toContain("from package.json");
    expect(tile("Runtime").textContent).toContain("Node.js 26");
    expect(tile("Runtime").textContent).toContain("Quayside's default");
    expect(tile("Installs with").textContent).toContain("from yarn.lock");
    expect(tile("Port").textContent).toContain("from bin/www");
    expect(screen.getByText("Yarn 1's lockfile")).toBeTruthy();
  });

  it("offers Refine with AI only while AI is on", async () => {
    const view = original.ai_settings({}) as { settings: Record<string, unknown> };
    const settings = answer("ai_settings", () => ({ ...view, settings: { ...view.settings, provider: "off" } }));
    renderPage();
    await screen.findByRole("heading", { name: /The project/ });
    await waitFor(() => expect(settings).toHaveBeenCalled());
    await new Promise((r) => setTimeout(r, 50));
    expect(screen.queryByRole("button", { name: "Refine with AI" })).toBeNull();
    cleanup();
    handlers.ai_settings = original.ai_settings;
    renderPage();
    expect(await screen.findByRole("button", { name: "Refine with AI" })).toBeTruthy();
  });

  it("writes new files, replaces one already there only once ticked with its diff shown, and sends the fingerprint it read", async () => {
    answer("craft_containerize_propose", () => withComposeOfItsOwn());
    const write = answer("craft_containerize_write", (a) => ({ folder: a.folder, files: (a.files as WriteFile[]).map((f) => `${FOLDER}\\${f.name}`), compose: `${FOLDER}\\compose.yaml` }));
    renderPage();
    const replace = await screen.findByRole("checkbox", { name: /Replace compose\.yaml/ });
    expect((replace as HTMLInputElement).checked).toBe(false);
    const plan = replace.closest("li") as HTMLElement;
    expect(within(plan).getByRole("figure", { name: "Change to compose.yaml" })).toBeTruthy();
    expect(screen.getByText("Writes Dockerfile and .dockerignore into catalog.")).toBeTruthy();

    await userEvent.click(screen.getByRole("button", { name: "Write Files" }));
    await waitFor(() => expect(write).toHaveBeenCalledTimes(1));
    const first = write.mock.calls[0][0] as { folder: string; files: WriteFile[] };
    expect(first.folder).toBe(FOLDER);
    expect(first.files.map((f) => [f.name, f.current])).toEqual([
      ["Dockerfile", null],
      [".dockerignore", null],
    ]);
    await screen.findByText("Tick a file to replace it, or keep yours.");

    await userEvent.click(screen.getByRole("checkbox", { name: /Replace compose\.yaml/ }));
    await userEvent.click(screen.getByRole("button", { name: "Write Files" }));
    await waitFor(() => expect(write).toHaveBeenCalledTimes(2));
    const second = write.mock.calls[1][0] as { files: WriteFile[] };
    expect(second.files.map((f) => [f.name, f.current])).toEqual([["compose.yaml", "0123456789abcdef"]]);
    expect(second.files[0].text).toContain("develop:");
  });

  it("builds and runs the app from its compose file once the files are there", async () => {
    const opened = answer("app_open", () => ({ ...(original.app_open({ path: "x" }) as object), name: "catalog", file: `${FOLDER}\\compose.yaml` }));
    const up = answer("app_job", () => new Promise(() => {}));
    renderPage();
    const run = await screen.findByRole("button", { name: "Build and Run" });
    expect((run as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByText("Write the Dockerfile and compose.yaml first.")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Write Files" }));
    await waitFor(() => expect((screen.getByRole("button", { name: "Build and Run" }) as HTMLButtonElement).disabled).toBe(false));
    await userEvent.click(screen.getByRole("button", { name: "Build and Run" }));
    await waitFor(() => expect(opened).toHaveBeenCalledWith(expect.objectContaining({ path: `${FOLDER}\\compose.yaml` })));
    await waitFor(() => expect(up).toHaveBeenCalledWith(expect.objectContaining({ op: expect.objectContaining({ action: "up", name: "catalog", file: `${FOLDER}\\compose.yaml` }) })));
  });
});
