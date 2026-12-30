// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { RouterProvider } from "react-aria-components";
import { MemoryRouter, Route, Routes, useHref, useNavigate } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import { ActivityProvider } from "../lib/activity";
import { EngineProvider, useEngine } from "../lib/engine";
import { PreferencesProvider } from "../lib/preferences";

const noop = () => {};
vi.mock("../lib/ui", async (original) => ({
  ...(await original<typeof import("../lib/ui")>()),
  useUi: () => ({ confirm: async () => true, openPull: noop, setPaletteOpen: noop, setActivityOpen: noop, toggleSidebar: noop, openSignIn: noop, openBuild: noop, setShortcutsOpen: noop }),
}));

const { ExtensionsPage, MarketplaceExtensionPage } = await import("../pages/Extensions");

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
});

function Pages() {
  const navigate = useNavigate();
  const { phase, active } = useEngine();
  if (phase !== "ready" || !active) return null;
  return (
    <RouterProvider navigate={navigate} useHref={useHref}>
      <Routes>
        <Route path="/extensions" element={<ExtensionsPage />} />
        <Route path="/extensions/marketplace/:namespace/:name" element={<MarketplaceExtensionPage />} />
      </Routes>
    </RouterProvider>
  );
}

function renderAt(path: string) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={[path]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <main id="main">
                <Pages />
              </main>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>,
  );
}

describe("a Marketplace extension's details", () => {
  it("opens from its card and shows what the image's labels say, as text", async () => {
    handlers.extension_listing = () => ({
      tag: "latest",
      title: "Aqua Trivy",
      vendor: "Aqua Security",
      summary: null,
      details: [
        { kind: "paragraph", text: "Scans <b>images</b> for vulnerabilities." },
        { kind: "heading", text: "What it finds" },
        { kind: "item", text: "CVEs" },
        { kind: "item", text: "Secrets" },
      ],
      changelog: [{ kind: "item", text: "Scans faster." }],
      screenshots: [{ url: "https://desktop.docker.com/extensions/a.png", alt: "Scan results" }],
      links: [{ title: "Documentation", url: "https://aquasecurity.github.io/trivy" }],
      publisherUrl: "https://www.aquasec.com",
      source: "https://github.com/aquasecurity/trivy-docker-extension",
      apiVersion: ">= 0.3.0",
      categories: [],
    });
    renderAt("/extensions?tab=marketplace");
    const user = userEvent.setup();
    const card = await screen.findByRole("article", { name: "Aqua Trivy" }, { timeout: 5000 });
    await user.click(within(card).getByRole("link", { name: "Aqua Trivy" }));

    expect(await screen.findByRole("heading", { level: 1, name: /^Aqua Trivy/ })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Install" })).toBeTruthy();
    // The label's markup stays text: nothing in it becomes an element.
    expect(await screen.findByText("Scans <b>images</b> for vulnerabilities.")).toBeTruthy();
    expect(screen.getByRole("heading", { level: 3, name: "What it finds" })).toBeTruthy();
    expect(within(screen.getByRole("heading", { level: 3, name: "What it finds" }).nextElementSibling as HTMLElement).getAllByRole("listitem").map((li) => li.textContent)).toEqual(["CVEs", "Secrets"]);
    expect(screen.getByRole("img", { name: "Scan results" }).getAttribute("src")).toBe("https://desktop.docker.com/extensions/a.png");
    expect(screen.getByRole("button", { name: "Documentation" })).toBeTruthy();
    expect(screen.getByText(">= 0.3.0")).toBeTruthy();

    await user.click(screen.getByRole("tab", { name: "What's New" }));
    expect(await screen.findByText("Scans faster.")).toBeTruthy();
  });

  it("keeps the catalog's facts and says why when the labels can't be read", async () => {
    handlers.extension_listing = () => {
      throw { code: "command", message: "Docker Hub is limiting requests right now. Try again in a few minutes.", detail: null };
    };
    renderAt("/extensions/marketplace/docker/disk-usage-extension");
    expect(await screen.findByRole("heading", { level: 1, name: /^Disk Usage/ }, { timeout: 5000 })).toBeTruthy();
    expect(await screen.findByText("Couldn't read this extension's details")).toBeTruthy();
    expect(screen.getByText("Docker Hub is limiting requests right now. Try again in a few minutes.")).toBeTruthy();
    expect(screen.getByText("Optimize disk space by removing what you don't need.")).toBeTruthy();
    // Disk Usage is installed in the demo, so the page opens it rather than installing it again.
    expect(screen.getByRole("button", { name: "Open" })).toBeTruthy();
  });
});
