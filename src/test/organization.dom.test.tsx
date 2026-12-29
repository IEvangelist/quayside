// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

// The demo's policy that limits registries, requires signatures and names a collector, with reporting on.
window.history.replaceState({}, "", "/?policy=org-signed&flags=org-reporting");
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn(), revealItemInDir: vi.fn() }));

const { installMocks } = await import("../../demo/fixtures/mock");
const { ActivityProvider } = await import("../lib/activity");
const { EngineProvider, useEngine } = await import("../lib/engine");
const { PreferencesProvider } = await import("../lib/preferences");
const { UiProvider } = await import("../lib/ui");
const { UpdatesProvider } = await import("../lib/updates");
const { SettingsPage } = await import("../pages/Settings");
const { ExplorePage } = await import("../pages/Explore");
const { PullDialog } = await import("../components/PullDialog");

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
  // Settings scrolls to the section the link names; jsdom has no scrolling.
  HTMLElement.prototype.scrollTo = () => {};
  installMocks();
});

afterEach(cleanup);

function Connected({ children }: { children: ReactNode }) {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <>{children}</> : null;
}

function app(page: ReactNode, at: string) {
  return render(
    <PreferencesProvider>
      <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
        <MemoryRouter initialEntries={[at]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <UpdatesProvider>
                <UiProvider>
                  <main id="main">
                    <Connected>{page}</Connected>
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

describe("Settings > Organization", () => {
  it("lists the registries, checks an image as you type, and shows what each report sent", async () => {
    app(<SettingsPage />, "/settings?section=organization");
    await waitFor(() => expect(document.getElementById("settings-organization")?.textContent).toContain("ghcr.io/contoso"), { timeout: 10_000 });
    const org = within(document.getElementById("settings-organization")!);
    const user = userEvent.setup({ delay: null });

    const allowed = org.getByRole("list", { name: "Registries registries.allow allows" });
    expect(within(allowed).getAllByRole("listitem").map((li) => li.textContent)).toEqual(["mcr.microsoft.com", "ghcr.io/contoso", "*.azurecr.io"]);
    expect(org.getAllByText("Set by your organization").length).toBeGreaterThan(0);

    const field = org.getByRole("textbox", { name: "Check an image" });
    await user.type(field, "redis:7");
    expect(org.getByText("Your organization doesn't allow images from docker.io (registries.allow).")).toBeTruthy();
    await user.clear(field);
    await user.type(field, "ghcr.io/contoso/api:1.4");
    expect(org.getByText(/Containers from it start once cosign verifies its signature/)).toBeTruthy();

    expect(org.getByText("https://github.com/contoso/*")).toBeTruthy();
    expect(org.getByText("ghcr.io/contoso/api:1.4.2")).toBeTruthy();

    // Reporting: the history, each report opening to its body exactly as it went, names left out.
    const reports = await org.findAllByRole("button", { expanded: false, name: /On schedule|Sent by you/ });
    expect(reports.length).toBe(4);
    await user.click(reports[0]);
    const body = org.getByLabelText(/^Report sent/).textContent ?? "";
    expect(body).toContain("resourceMetrics");
    expect(body).toContain("quayside.image.vulnerabilities");
    expect(body).not.toContain("host.name");

    await user.click(org.getByRole("button", { name: "Send Now" }));
    await waitFor(() => expect(org.getAllByRole("button", { name: /Sent by you/ }).length).toBe(2), { timeout: 5_000 });

    expect(org.getByRole("button", { name: "Create Offline Bundle…" })).toBeTruthy();
    expect(org.getByRole("button", { name: "Export Templates…" })).toBeTruthy();
    expect(org.getByText("Quayside downloads the docker CLI, the scanners, cosign and Kubernetes' tools from https://tools.contoso.com/quayside, and checks each against the checksum it ships with.")).toBeTruthy();
  }, 30_000);
});

describe("Registries the policy leaves out", () => {
  it("marks Docker Hub's tab and cards in Explore, and says why", async () => {
    app(<ExplorePage />, "/explore?registry=hub");
    const tab = await screen.findByRole("tab", { name: "Docker Hub (not allowed by your organization)" }, { timeout: 10_000 });
    expect(tab.getAttribute("aria-selected")).toBe("true");
    expect(screen.getByRole("tab", { name: "Microsoft" })).toBeTruthy();
    expect(await screen.findByText("Your organization doesn't allow images from docker.io (registries.allow).")).toBeTruthy();
    expect(screen.getAllByText("Not allowed").length).toBeGreaterThan(3);
  }, 30_000);

  it("keeps Pull off in the Pull dialog, with the reason under the field", async () => {
    app(<PullDialog isOpen initial="" onClose={() => {}} onPull={() => {}} />, "/images");
    const field = await screen.findByRole("textbox", { name: "Image" }, { timeout: 10_000 });
    const user = userEvent.setup({ delay: null });
    await user.type(field, "quay.io/keycloak/keycloak:26.4");
    await waitFor(() => expect(screen.getByText("Your organization doesn't allow images from quay.io (registries.allow).")).toBeTruthy());
    expect(screen.getByRole("button", { name: /^Pull/ }).hasAttribute("disabled") || screen.getByRole("button", { name: /^Pull/ }).getAttribute("aria-disabled") === "true").toBe(true);
  }, 30_000);
});
