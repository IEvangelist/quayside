// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { emit } from "@tauri-apps/api/event";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers, type Handler } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import { ActivityProvider } from "../lib/activity";
import { EngineProvider, useEngine } from "../lib/engine";
import type { Inspection, NetworkStatus } from "../lib/network";
import { POLICY_EVENT } from "../lib/policy";
import { PreferencesProvider } from "../lib/preferences";
import { UiProvider } from "../lib/ui";
import { UpdatesProvider } from "../lib/updates";
import { SettingsPage } from "../pages/Settings";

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
  installMocks();
});

const original = { ...handlers };
afterEach(() => {
  cleanup();
  Object.assign(handlers, original);
});

/** Replaces a command's demo answer for one test, keeping the calls for assertions. */
function answer(command: string, handler: Handler) {
  const spy = vi.fn(handler);
  handlers[command] = spy;
  return spy;
}

function Connected() {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <SettingsPage /> : null;
}

async function renderNetwork() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={["/settings?group=networking"]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <UpdatesProvider>
                <UiProvider>
                  <main id="main">
                    <Connected />
                  </main>
                </UiProvider>
              </UpdatesProvider>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>,
  );
  await waitFor(() => expect(document.getElementById("settings-network")?.textContent).toMatch(/connect/), { timeout: 10_000 });
  return within(document.getElementById("settings-network")!);
}

const status = () => original.network_status({}) as NetworkStatus;

describe("Settings > Network", () => {
  it("saves a manual proxy and shows where the usual addresses go", async () => {
    const save = answer("network_save", original.network_save);
    const section = await renderNetwork();
    expect(section.getByText(/Docker Hub, GitHub Container Registry and Quayside updates connect directly/)).toBeTruthy();
    const user = userEvent.setup({ delay: null });
    await user.click(section.getByRole("radio", { name: "Manual" }));
    // Manual needs a proxy first, so nothing is saved yet.
    expect(save).not.toHaveBeenCalled();
    expect((section.getByRole("button", { name: "Save Proxy" }) as HTMLButtonElement).disabled).toBe(true);
    await user.type(section.getByRole("textbox", { name: "HTTP proxy" }), "proxy.contoso.com:8080");
    await user.click(section.getByRole("button", { name: "Save Proxy" }));
    await waitFor(() => expect(section.getByText(/connect through proxy\.contoso\.com:8080/)).toBeTruthy());
    expect(save).toHaveBeenCalledWith(expect.objectContaining({ settings: expect.objectContaining({ mode: "manual", httpProxy: "proxy.contoso.com:8080" }) }));
    // Going back to System needs nothing typed, so it saves at once.
    await user.click(section.getByRole("radio", { name: "System" }));
    await waitFor(() => expect(save).toHaveBeenCalledTimes(2));
  }, 30_000);

  it("tests the connection as a step timeline with a verdict", async () => {
    const test = answer("network_test", original.network_test);
    const section = await renderNetwork();
    const user = userEvent.setup({ delay: null });
    await user.click(section.getByRole("button", { name: "Test" }));
    await waitFor(() => expect(section.getByText(/Connected: Quayside reaches Docker Hub/)).toBeTruthy(), { timeout: 5000 });
    const steps = section.getByRole("list", { name: "Connection test steps" });
    expect(within(steps).getAllByRole("listitem").map((li) => li.textContent)).toEqual([
      expect.stringContaining("Find the proxy"),
      expect.stringContaining("Docker Hub"),
      expect.stringContaining("GitHub Container Registry"),
      expect.stringContaining("Quayside updates"),
    ]);
    expect(test).toHaveBeenCalledWith(expect.objectContaining({ settings: null }));
  }, 30_000);

  it("shows a value the organization locks, and won't let it change", async () => {
    answer("network_status", () => ({ ...status(), settings: { ...status().settings, mode: "manual", httpProxy: "http://proxy.contoso.com:8080" }, locks: { mode: true, httpProxy: true, httpsProxy: false, bypass: false, pacUrl: false } }));
    const section = await renderNetwork();
    expect(section.getAllByText("Set by your organization").length).toBeGreaterThanOrEqual(2);
    for (const radio of section.getAllByRole("radio")) expect((radio as HTMLInputElement).disabled).toBe(true);
    expect((section.getByRole("textbox", { name: /HTTP proxy/ }) as HTMLInputElement).readOnly).toBe(true);
  }, 30_000);

  it("offers to trust the certificate a network inspects HTTPS with", async () => {
    const inspection: Inspection = {
      host: "registry-1.docker.io",
      state: "untrusted",
      issuer: "Contoso TLS Inspection Root",
      certificate: { fingerprint: "88f6af03a968e5825d41ed496aced8e877fe454493675d2811cd22b6a6c9da86", subject: "Contoso TLS Inspection Root", issuer: "Contoso TLS Inspection Root", notBeforeMs: 0, notAfterMs: Date.now() + 1e10, selfSigned: true },
      added: false,
      detail: null,
      checkedMs: Date.now(),
    };
    answer("network_inspect", () => inspection);
    const trust = answer("network_cert_trust", () => ({ ...status(), certificates: [inspection.certificate!] }));
    const section = await renderNetwork();
    await waitFor(() => expect(section.getByText(/signs HTTPS for Docker Hub as Contoso TLS Inspection Root, which this computer doesn't trust/)).toBeTruthy());
    expect(section.getByText("Not trusted")).toBeTruthy();
    await userEvent.setup({ delay: null }).click(section.getByRole("button", { name: "Add This Certificate" }));
    await waitFor(() => expect(trust).toHaveBeenCalledWith({ fingerprint: inspection.certificate!.fingerprint }));
  }, 30_000);

  it("asks before removing a certificate, naming it", async () => {
    const cert = { fingerprint: "ab".repeat(32), subject: "Contoso Build Mirror CA", issuer: "Contoso Enterprise Root", notBeforeMs: 0, notAfterMs: Date.now() + 5 * 86_400_000, selfSigned: false };
    answer("network_status", () => ({ ...status(), certificates: [cert] }));
    const remove = answer("network_cert_remove", () => ({ ...status(), certificates: [] }));
    const section = await renderNetwork();
    expect(section.getByText(/Issued by Contoso Enterprise Root · Expires in 4 days/)).toBeTruthy();
    expect(section.getByText("Expires soon")).toBeTruthy();
    const user = userEvent.setup({ delay: null });
    await user.click(section.getByRole("button", { name: "Remove Contoso Build Mirror CA" }));
    const dialog = await screen.findByRole("alertdialog");
    expect(within(dialog).getByText("Remove Contoso Build Mirror CA?")).toBeTruthy();
    expect(remove).not.toHaveBeenCalled();
    await user.click(within(dialog).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(remove).toHaveBeenCalledWith({ fingerprint: cert.fingerprint }));
  }, 30_000);

  it("lists an organization's certificate with a lock instead of Remove, and reads again when the policy changes", async () => {
    const later = Date.now() + 1e10;
    const org = { fingerprint: "cd".repeat(32), subject: "Contoso TLS Inspection Root", issuer: "Contoso TLS Inspection Root", notBeforeMs: 0, notAfterMs: later, selfSigned: true, managed: true };
    const mine = { fingerprint: "ab".repeat(32), subject: "Contoso Build Mirror CA", issuer: "Contoso Enterprise Root", notBeforeMs: 0, notAfterMs: later, selfSigned: false };
    const read = answer("network_status", () => ({ ...status(), certificates: [org, mine] }));
    const section = await renderNetwork();
    const list = section.getByRole("list", { name: "Added certificates" });
    expect(within(list).getByText("Added by your organization")).toBeTruthy();
    expect(within(list).queryByRole("button", { name: "Remove Contoso TLS Inspection Root" })).toBeNull();
    expect(within(list).getByRole("button", { name: "Remove Contoso Build Mirror CA" })).toBeTruthy();
    const before = read.mock.calls.length;
    await emit(POLICY_EVENT);
    await waitFor(() => expect(read.mock.calls.length).toBeGreaterThan(before));
  }, 30_000);
});
