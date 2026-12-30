// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers, type Handler } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import { OpenInBrowser } from "../components/OpenInBrowser";
import { ActivityProvider } from "../lib/activity";
import { EngineProvider, useEngine } from "../lib/engine";
import { PreferencesProvider } from "../lib/preferences";
import { UiProvider } from "../lib/ui";
import { UpdatesProvider } from "../lib/updates";
import { PortsPage } from "../pages/Ports";
import { useSection } from "../settings/sections/local-domains";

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
  HTMLCanvasElement.prototype.getContext = (() => null) as typeof HTMLCanvasElement.prototype.getContext;
  Element.prototype.scrollIntoView = () => {};
  // Wide enough that every column shows; jsdom lays nothing out.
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

/** Turns the Labs flag on or off, as Settings > Labs does, which tells the window as the backend does. */
const turn = (on: boolean) =>
  act(async () => {
    await handlers.features_set({ id: "local-domains", on });
  });

function Providers({ children, route }: { children: ReactNode; route: string }) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return (
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={[route]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <UpdatesProvider>
                <UiProvider>
                  <main id="main">{children}</main>
                </UiProvider>
              </UpdatesProvider>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>
  );
}

function Connected({ children }: { children: ReactNode }) {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <>{children}</> : null;
}

/** Settings > Local domains as the page lays a section out: each row's label, hint, preview and control. */
function Section() {
  const section = useSection();
  if (!section) return null;
  return (
    <section aria-label={section.title}>
      {section.rows.map((row) => (
        <div key={row.id} role="group" aria-label={row.label}>
          <span>{row.tag}</span>
          <p>{row.hint}</p>
          {row.preview?.()}
          {!row.note && row.render()}
        </div>
      ))}
    </section>
  );
}

describe("Settings > Local domains", () => {
  it("shows nothing while off with nothing made, then trusts the certificate authority only after What will change, and stays to remove it once off again", async () => {
    const flags = answer("features_list", original.features_list);
    const status = answer("local_domains_status", original.local_domains_status);
    render(
      <Providers route="/settings">
        <Section />
      </Providers>,
    );
    // Off, with no certificate authority made, Labs lists the flag and the section has nothing to show.
    await waitFor(() => expect([flags.mock.calls.length > 0, status.mock.calls.length > 0]).toEqual([true, true]));
    await act(async () => {});
    expect(screen.queryByRole("region", { name: "Local domains" })).toBeNull();
    expect(screen.queryByRole("group", { name: "Certificate authority" })).toBeNull();

    await turn(true);
    const steps = await screen.findByRole("list", { name: "Setting up local domains" }, { timeout: 5_000 });
    expect(within(steps).getAllByRole("listitem")).toHaveLength(4);
    expect(steps.textContent).toContain("HTTP on port 80 and HTTPS on port 443, at 127.0.0.1 and ::1");
    expect(screen.getByText("Trust the certificate authority to open them over HTTPS without a warning.")).toBeTruthy();
    expect(screen.getByRole("group", { name: "Names" }).textContent).toContain("web.shop.localhost");

    const trust = answer("local_domains_trust", original.local_domains_trust);
    const user = userEvent.setup({ delay: null });
    await user.click(screen.getByRole("button", { name: "Trust…" }));
    let dialog = await screen.findByRole("dialog", { name: "Trust Quayside's certificate authority?" });
    expect(dialog.textContent).toContain("Cert:\\CurrentUser\\Root");
    expect(dialog.textContent).toContain("Trusted Root Certification Authorities, for your account only");
    expect(dialog.textContent).toContain("Windows shows a security warning and asks whether to install it.");
    expect(document.activeElement).toBe(within(dialog).getByRole("button", { name: "Cancel" }));
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(trust).not.toHaveBeenCalled();

    await user.click(screen.getByRole("button", { name: "Trust…" }));
    dialog = await screen.findByRole("dialog", { name: "Trust Quayside's certificate authority?" });
    await user.click(within(dialog).getByRole("button", { name: "Trust" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull(), { timeout: 5_000 });
    expect(trust).toHaveBeenCalledTimes(1);
    expect(screen.getByText("Names open over HTTPS without a warning")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Trust…" })).toBeNull();

    // Off again: the authority stays, so it can still be removed.
    await turn(false);
    await waitFor(() => expect(screen.getByRole("group", { name: "Local domains" })).toBeTruthy());
    const kept = await screen.findByRole("group", { name: "Certificate authority" });
    expect(kept.textContent).toContain("Turn on Local domains to use it");
    expect(within(kept).getByRole("button", { name: "Remove…" })).toBeTruthy();
  }, 30_000);
});

describe("names on the Ports page", () => {
  it("names each container port, opens it by name, and drops the names and Quayside's own rows once local domains are off", async () => {
    await turn(true);
    await handlers.local_domains_trust({});
    const opened = answer("plugin:opener|open_url", () => null);
    render(
      <Providers route="/ports">
        <Connected>
          <PortsPage />
        </Connected>
      </Providers>,
    );
    const table = await screen.findByRole("grid", { name: "Published ports" }, { timeout: 10_000 });
    const row = (address: string) => within(table).getAllByRole("row").find((r) => r.querySelector("[role=rowheader]")?.textContent?.includes(address));
    await waitFor(() => expect(row("localhost:8080")?.textContent).toContain("web.shop.localhost"));
    expect(within(table).getByRole("columnheader", { name: /Name/ })).toBeTruthy();
    expect(row("localhost:443")?.textContent).toContain("Every name");
    expect(row("localhost:443")?.textContent).toContain("Local domains");

    const user = userEvent.setup({ delay: null });
    await user.click(within(row("localhost:8080")!).getByRole("button", { name: "Open web.shop.localhost in your browser" }));
    await waitFor(() => expect(opened).toHaveBeenCalledWith(expect.objectContaining({ url: "https://web.shop.localhost/" })));

    await turn(false);
    await waitFor(() => expect(row("localhost:443")).toBeUndefined(), { timeout: 5_000 });
    expect(within(table).queryByText("web.shop.localhost")).toBeNull();
    expect(within(table).queryByRole("columnheader", { name: /^Name/ })).toBeNull();
  }, 30_000);

  it("opens a container at its name from Open in Browser", async () => {
    await turn(true);
    await handlers.local_domains_trust({});
    const opened = answer("plugin:opener|open_url", () => null);
    const ports = [
      { hostIp: "0.0.0.0", hostPort: 8080, containerPort: 80, protocol: "tcp" },
      { hostIp: "0.0.0.0", hostPort: 3001, containerPort: 3000, protocol: "tcp" },
    ];
    render(
      <Providers route="/containers">
        <OpenInBrowser name="shop-web-1" ports={ports} />
      </Providers>,
    );
    const user = userEvent.setup({ delay: null });
    await user.click(screen.getByRole("button", { name: "Open in Browser…" }));
    // The port with a name shows the name, with the address it also answers at.
    const named = await screen.findByRole("menuitem", { name: /web\.shop\.localhost/ }, { timeout: 5_000 });
    expect(named.textContent).toContain("localhost:8080");
    expect(screen.getByRole("menuitem", { name: /localhost:3001/ })).toBeTruthy();
    await user.click(named);
    await waitFor(() => expect(opened).toHaveBeenCalledWith(expect.objectContaining({ url: "https://web.shop.localhost/" })));
    await turn(false);
  }, 30_000);
});
