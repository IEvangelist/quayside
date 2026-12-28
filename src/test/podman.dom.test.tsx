// @vitest-environment jsdom
/**
 * Podman's pages over the demo's Podman world (`?engine=podman`, demo/fixtures/features/w2-podman-extras.ts).
 * A secret's value is typed once and goes to `podman_secret_create` alone: no other call carries it,
 * nothing stores it, and the page doesn't show it once the dialog closes.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import type { Handler } from "../../demo/fixtures/plumbing";
import { PodmanHost } from "../components/podman/Host";
import { ActivityProvider } from "../lib/activity";
import { EngineProvider, useEngine } from "../lib/engine";
import { closePodmanDialog, openPodmanDialog } from "../lib/podmanOpen";
import { PreferencesProvider } from "../lib/preferences";
import { UiProvider } from "../lib/ui";
import { UpdatesProvider } from "../lib/updates";
import { PodsPage } from "../pages/Pods";

let handlers: Record<string, Handler>;
let original: Record<string, Handler>;
const VALUE = "correct-horse-battery-staple-quayside";

beforeAll(async () => {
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
  // The demo reads its switches once, as it loads.
  window.history.replaceState(null, "", "/?engine=podman");
  ({ handlers } = await import("../../demo/fixtures/handlers"));
  original = { ...handlers };
  const { installMocks } = await import("../../demo/fixtures/mock");
  installMocks({ log: true });
});

afterEach(() => {
  act(() => closePodmanDialog());
  cleanup();
  Object.assign(handlers, original);
});

function Connected({ children }: { children: ReactNode }) {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <>{children}</> : null;
}

function show(children: ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={["/pods"]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <UpdatesProvider>
                <UiProvider>
                  <Connected>
                    <main id="main">{children}</main>
                    <PodmanHost />
                  </Connected>
                </UiProvider>
              </UpdatesProvider>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>,
  );
}

const calls = () => window.__quaysideIpc ?? [];

describe("a secret's value", () => {
  it("goes to Podman once and nowhere else", async () => {
    const user = userEvent.setup();
    show(<PodsPage />);
    await screen.findByRole("heading", { name: "Pods", level: 1 });
    act(() => openPodmanDialog({ kind: "secret" }));
    const dialog = await screen.findByRole("dialog", { name: "New Secret" });
    await user.type(within(dialog).getByRole("textbox", { name: "Name" }), "stripe-key");
    const value = within(dialog).getByLabelText("Value");
    expect(value.getAttribute("type")).toBe("password");
    await user.type(value, VALUE);
    const from = calls().length;
    await user.click(within(dialog).getByRole("button", { name: "Create Secret" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "New Secret" })).toBeNull());

    const carrying = calls()
      .slice(from)
      .filter((c) => JSON.stringify(c.args).includes(VALUE));
    expect(carrying.map((c) => c.cmd)).toEqual(["podman_secret_create"]);
    expect(carrying[0].args).toMatchObject({ engine: "podman", name: "stripe-key", value: VALUE });
    // Nothing kept it: not the page, not storage, not the calls that followed.
    await new Promise((r) => setTimeout(r, 500));
    expect(calls().filter((c) => c.cmd !== "podman_secret_create" && JSON.stringify(c.args).includes(VALUE))).toEqual([]);
    expect(document.body.innerHTML).not.toContain(VALUE);
    for (const store of [localStorage, sessionStorage]) {
      for (let i = 0; i < store.length; i++) expect(store.getItem(store.key(i)!) ?? "").not.toContain(VALUE);
    }

    act(() => openPodmanDialog({ kind: "secret" }));
    const again = await screen.findByRole("dialog", { name: "New Secret" });
    expect((within(again).getByLabelText("Value") as HTMLInputElement).value).toBe("");
  }, 15_000);

  it("stays out of what Podman's refusal shows", async () => {
    const user = userEvent.setup();
    handlers.podman_secret_create = (a) => {
      throw { code: "command", message: `Error: ${a.name}: secret name in use`, detail: null };
    };
    show(<PodsPage />);
    await screen.findByRole("heading", { name: "Pods", level: 1 });
    act(() => openPodmanDialog({ kind: "secret" }));
    const dialog = await screen.findByRole("dialog", { name: "New Secret" });
    await user.type(within(dialog).getByRole("textbox", { name: "Name" }), "grafana-admin2");
    await user.type(within(dialog).getByLabelText("Value"), VALUE);
    await user.click(within(dialog).getByRole("button", { name: "Create Secret" }));
    const alert = await within(dialog).findByRole("alert");
    expect(alert.textContent).toContain("Couldn't create the secret");
    expect(alert.textContent).toContain("secret name in use");
    expect(dialog.textContent).not.toContain(VALUE);
  }, 15_000);
});

describe("the Pods page", () => {
  it("lists pods with what runs in each", async () => {
    show(<PodsPage />);
    const table = await screen.findByRole("grid", { name: "Pods" });
    await within(table).findByRole("rowheader", { name: /ledger/ });
    expect(within(table).getByRole("row", { name: /metrics/ }).textContent).toContain("1 of 2 running");
    expect(calls().some((c) => c.cmd === "podman_pods" && c.args.engine === "podman")).toBe(true);
  });

  it("on another engine says why, and asks it for nothing", async () => {
    const { engines } = await import("../../demo/fixtures/world");
    handlers.engines_bootstrap = () => ({ engines, active: { kind: "docker", generation: 1 } });
    const from = calls().length;
    show(<PodsPage />);
    await screen.findByRole("heading", { name: "Pods are Podman's" });
    expect(screen.getByText(/Docker Engine has no pods/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Switch to Podman" })).toBeTruthy();
    expect(calls().slice(from).filter((c) => c.cmd.startsWith("podman_"))).toEqual([]);
  });
});
