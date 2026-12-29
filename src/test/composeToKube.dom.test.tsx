// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers, type Handler } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import { jobs } from "../../demo/fixtures/plumbing";
import { ActivityProvider } from "../lib/activity";
import type { DeployPlan } from "../lib/convert";
import { EngineProvider, useEngine } from "../lib/engine";
import { PreferencesProvider } from "../lib/preferences";
import { UiProvider } from "../lib/ui";
import { UpdatesProvider } from "../lib/updates";
import { ComposeToKubePage } from "../pages/ComposeToKube";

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

/** Answers a command with `handler`, the demo's own unless given, and records each call. */
function answer(command: string, handler: Handler = original[command]) {
  const spy = vi.fn(handler);
  handlers[command] = spy;
  return spy;
}

function Connected({ children }: { children: React.ReactNode }) {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <>{children}</> : null;
}

function renderPage(app = "shop") {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={[`/apps/${app}/kubernetes`]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <UpdatesProvider>
                <UiProvider>
                  <main id="main">
                    <Connected>
                      <Routes>
                        <Route path="/apps/:name/kubernetes" element={<ComposeToKubePage />} />
                      </Routes>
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

/** The full suite runs files side by side, so waits get more room than the 1 s default. */
const slow = { timeout: 5000 };
const ready = () => screen.findByText("Ready to deploy", {}, slow);
const item = (title: string) => screen.getByRole("listitem", { name: title });

// Each test renders the whole page over the demo, which takes a few seconds when the suite runs alongside other work.
describe("Preview for Kubernetes", { timeout: 30_000 }, () => {
  it("reads the report by verdict, each item with a lamp, a word, why and a choice", async () => {
    renderPage();
    await ready();
    expect(screen.getByRole("heading", { name: "shop for Kubernetes", level: 1 })).toBeTruthy();
    expect(screen.getByText("17 objects")).toBeTruthy();
    expect(screen.getByRole("heading", { name: /Works differently/ }).textContent).toContain("13");
    expect(screen.getByRole("heading", { name: /Left out/ }).textContent).toContain("1");
    const order = item("Start order");
    expect(order.textContent).toContain("Changes");
    expect(order.textContent).toContain("init containers that wait until api:3000, db:5432 and cache:6379 accept connections");
    expect(within(order).getByRole("button", { name: /What to do: Start order/ }).textContent).toContain("Wait in init containers");
    expect(item("Watch rules").textContent).toContain("Left out");
    expect(within(item("Watch rules")).queryByRole("button", { name: /What to do/ })).toBeNull();
  });

  it("converts again with a pick, and Use Quayside's Choices puts every pick back", async () => {
    const preview = answer("kube_convert_preview");
    renderPage();
    await ready();
    await userEvent.click(within(item("Published ports")).getByRole("button", { name: /What to do/ }));
    await userEvent.click(await screen.findByRole("option", { name: /LoadBalancer on the same ports/ }, slow));
    await waitFor(() => expect(preview).toHaveBeenLastCalledWith(expect.objectContaining({ context: "quayside", choices: { namespace: null, picks: { ports: "load-balancer" }, registry: null } })), slow);
    expect(await screen.findByText("21 objects", {}, slow)).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Use Quayside's Choices" }));
    expect(await screen.findByText("17 objects", {}, slow)).toBeTruthy();
    expect(within(item("Published ports")).getByRole("button", { name: /What to do/ }).textContent).toContain("Inside the cluster only");
    expect(screen.queryByRole("button", { name: "Use Quayside's Choices" })).toBeNull();
  });

  it("never sends a namespace Kubernetes won't take, and holds Deploy and Save until it's fixed", async () => {
    const preview = answer("kube_convert_preview");
    renderPage();
    await ready();
    const field = screen.getByRole("textbox", { name: "Namespace" });
    await userEvent.clear(field);
    await userEvent.type(field, "Shop Staging");
    expect(await screen.findByText("Lowercase letters, digits and dashes, starting and ending with a letter or digit.", {}, slow)).toBeTruthy();
    expect(field.getAttribute("aria-invalid")).toBe("true");
    expect((screen.getByRole("button", { name: "Deploy to Quayside's cluster…" }) as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByRole("button", { name: "Save as Kustomize Folder…" }) as HTMLButtonElement).disabled).toBe(true);
    await new Promise((r) => setTimeout(r, 600));
    expect(preview.mock.calls.some(([a]) => (a.choices as { namespace: string | null }).namespace !== null)).toBe(false);
    await userEvent.clear(field);
    await userEvent.type(field, "shop-staging");
    await waitFor(() => expect(preview).toHaveBeenLastCalledWith(expect.objectContaining({ choices: expect.objectContaining({ namespace: "shop-staging" }) })), slow);
  });

  it("deploys nothing until the dry run is on screen, then deploys exactly the plan it showed", async () => {
    const plan = answer("kube_convert_plan");
    const deploy = answer("kube_convert_deploy");
    renderPage();
    await ready();
    await userEvent.click(screen.getByRole("button", { name: "Deploy to Quayside's cluster…" }));
    const dialog = await screen.findByRole("dialog", { name: "Deploy shop to Quayside's cluster" }, slow);
    expect(plan).toHaveBeenCalledWith(expect.objectContaining({ context: "quayside", file: "C:\\Users\\dev\\src\\shop\\compose.yaml" }));
    const go = within(dialog).getByRole("button", { name: "Deploy to Quayside's cluster" }) as HTMLButtonElement;
    expect(go.disabled).toBe(true);
    expect(await within(dialog).findByText("17 added", {}, slow)).toBeTruthy();
    expect(within(dialog).getByText(/Copy shop-api:latest and shop-worker:latest from the engine into Quayside's cluster/)).toBeTruthy();
    expect(deploy).not.toHaveBeenCalled();
    const shown = (await plan.mock.results[0].value) as DeployPlan;
    await userEvent.click(go);
    await waitFor(() => expect(deploy).toHaveBeenCalledWith(expect.objectContaining({ planId: shown.id })), slow);
    expect(screen.queryByRole("dialog")).toBeNull();
    // The demo streams the deploy on a timer that would outlive this file's window; stop it as Stop does.
    jobs.get((deploy.mock.calls[0][0] as { jobId: string }).jobId)?.();
  });

  it("asks before saving over files that differ, and Cancel writes nothing", async () => {
    const save = answer("kube_convert_save", (a) =>
      a.overwrite ? { folder: a.folder, written: ["web.yaml"], held: [], same: [] } : { folder: a.folder, written: [], held: ["web.yaml"], same: ["kustomization.yaml"] },
    );
    renderPage();
    await ready();
    await userEvent.click(screen.getByRole("button", { name: "Save as Kustomize Folder…" }));
    const ask = await screen.findByRole("alertdialog", { name: "Replace 1 file in k8s?" }, slow);
    expect(within(ask).getByText("web.yaml")).toBeTruthy();
    expect(save).toHaveBeenCalledWith(expect.objectContaining({ folder: "C:\\Users\\dev\\src\\shop\\k8s", overwrite: false }));
    await userEvent.click(within(ask).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog", { name: /Replace/ })).toBeNull(), slow);
    expect(save).toHaveBeenCalledTimes(1);
    await userEvent.click(screen.getByRole("button", { name: "Save as Kustomize Folder…" }));
    await userEvent.click(within(await screen.findByRole("alertdialog", { name: /Replace/ }, slow)).getByRole("button", { name: "Replace Files" }));
    await waitFor(() => expect(save).toHaveBeenLastCalledWith(expect.objectContaining({ overwrite: true })), slow);
  });

  it("with no cluster to deploy to, says why, keeps Deploy off and still previews", async () => {
    answer("kube_status", () => ({ kubectl: null, version: null, contexts: [], current: null, context: null, namespace: null, problem: "Quayside works with Kubernetes through kubectl, and it isn't on PATH." }));
    answer("kube_cluster_status", () => ({ ...(original.kube_cluster_status({}) as object), state: "notInstalled", kind: null }));
    renderPage();
    expect(await screen.findByText("No cluster to deploy to", {}, slow)).toBeTruthy();
    expect(screen.getByText(/isn't on PATH/)).toBeTruthy();
    expect((screen.getByRole("button", { name: "Deploy…" }) as HTMLButtonElement).disabled).toBe(true);
    expect(await screen.findByRole("listitem", { name: "Images built on this PC" }, slow)).toBeTruthy();
    expect(screen.queryByText("Cluster", { selector: "label" })).toBeNull();
  });

  it("jumps from a service's notes to the report item that explains it", async () => {
    renderPage();
    await ready();
    await userEvent.click(screen.getByRole("tab", { name: "db" }));
    await userEvent.click(screen.getByRole("button", { name: "The pgdata volume" }));
    const target = item("The pgdata volume");
    await waitFor(() => expect(document.activeElement).toBe(target), slow);
    expect(target.dataset.flash).toBe("true");
  });

  it("converts the demo's other app too", async () => {
    renderPage("blog");
    expect(await screen.findByText("1 to check", {}, slow)).toBeTruthy();
    expect(item("Credentials").textContent).toContain("MYSQL_PASSWORD");
    expect(item("mysql's port").textContent).toContain("Check");
  });
});
