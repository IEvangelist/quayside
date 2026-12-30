// @vitest-environment jsdom
// Callers that show text from lib helpers follow a language change while they're on screen
// (docs/specs/w5-i18n-sweep.md, mop-up of the callers): text kept in memos and in module
// constants, hints that Settings' sections build, a job found by what it acts on after its title's
// language has gone, and a summary hidden by its verdict rather than by comparing English.
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter, Route, Routes } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers, type Handler } from "../../demo/fixtures/handlers";
import { images } from "../../demo/fixtures/images";
import { installMocks } from "../../demo/fixtures/mock";
import { jobs } from "../../demo/fixtures/plumbing";
import { supportLamp } from "../components/KubeClusterSetup";
import { stepLamp } from "../components/NetDiag";
import { signInHint } from "../components/Registries";
import { ShortcutsSheet } from "../components/ShortcutsSheet";
import { Lamp } from "../components/status";
import { ActivityProvider } from "../lib/activity";
import type { Registry } from "../lib/api";
import { ROLE_LABEL } from "../lib/apps";
import { EngineProvider, useEngine } from "../lib/engine";
import { switchLanguage, useT } from "../lib/i18n";
import type { ImageUpdates, UpdateCheck } from "../lib/imageUpdates";
import { providerNoun } from "../lib/machines";
import { PreferencesProvider } from "../lib/preferences";
import { pseudo } from "../lib/pseudo";
import { UiProvider } from "../lib/ui";
import { UpdatesProvider } from "../lib/updates";
import { AppsPage } from "../pages/Apps";
import { ImageDetailPage } from "../pages/ImageDetail";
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
  Element.prototype.scrollIntoView = () => {};
  // jsdom lays nothing out; a wide table frame keeps every column showing.
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 1600 });
  installMocks();
});

const original = { ...handlers };
afterEach(async () => {
  cleanup();
  for (const cancel of [...jobs.values()]) cancel();
  Object.assign(handlers, original);
  await act(() => switchLanguage("en"));
});

/** A message as the pseudo-locale shows it, placeholders filled. */
const inPseudo = (english: string, values: Record<string, string> = {}) => pseudo(english).replace(/\{\{(\w+)\}\}/g, (_, name: string) => values[name]);
/** What a pseudo-locale message starts with, up to its first placeholder. */
const pseudoStart = (english: string) => pseudo(english).split("{{")[0];
/** The page connects to the demo engine before it shows anything, which takes longer on a busy machine. */
const MOUNTED = { timeout: 10_000 };

function Connected({ children }: { children: ReactNode }) {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <>{children}</> : null;
}

function renderAt(path: string, routes: ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={[path]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <UpdatesProvider>
                <UiProvider>
                  <main id="main">
                    <Connected>
                      <Routes>{routes}</Routes>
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

describe("text kept in memos and module constants", () => {
  it("the shortcuts sheet's groups take new titles and stay labelled by them, keyed on ids", async () => {
    render(
      <MemoryRouter initialEntries={["/containers"]}>
        <ShortcutsSheet isOpen onClose={() => {}} />
      </MemoryRouter>,
    );
    expect(screen.getByRole("heading", { name: "Go to" }).id).toBe("shortcuts-group-goTo");
    expect(screen.getByRole("region", { name: "Lists" })).toBeTruthy();

    await act(() => switchLanguage("pseudo"));
    expect(screen.getByRole("heading", { name: pseudo("Go to") }).id).toBe("shortcuts-group-goTo");
    expect(screen.getByRole("region", { name: pseudo("Lists") })).toBeTruthy();
    expect(screen.getByRole("region", { name: pseudo("Anywhere") })).toBeTruthy();
    expect(screen.queryByRole("heading", { name: "Go to" })).toBeNull();
  });

  it("lamps and nouns read from module constants show the language they're shown in", async () => {
    function Shown() {
      useT();
      return (
        <ul>
          <li>
            <Lamp spec={supportLamp("endsSoon")} />
          </li>
          <li>
            <Lamp spec={stepLamp.fail} />
          </li>
          <li>{ROLE_LABEL.sidecar}</li>
          <li>{providerNoun.podman}</li>
        </ul>
      );
    }
    render(<Shown />);
    for (const english of ["Support ends soon", "Failed", "Sidecar", "Podman machine"]) expect(screen.getByText(english)).toBeTruthy();

    await act(() => switchLanguage("pseudo"));
    for (const english of ["Support ends soon", "Failed", "Sidecar", "Podman machine"]) {
      expect(screen.queryByText(english)).toBeNull();
      expect(screen.getByText(pseudo(english))).toBeTruthy();
    }
  });
});

describe("hints Settings' sections build from helpers", () => {
  it("say each engine's version and the docker CLI's state in the new language", async () => {
    renderAt("/settings?group=engines", <Route path="/settings" element={<SettingsPage />} />);
    const hints = (section: string) => [...document.querySelectorAll(`#settings-${section} .setting-hint`)].map((el) => el.textContent ?? "");
    const user = userEvent.setup({ delay: null });
    // Group names change with the language, so the side list's buttons are found by their group's id.
    const group = (id: string) => user.click(document.querySelector<HTMLElement>(`.settings-group-link[data-group="${id}"]`)!);
    // Engines and Docker API are in different groups, and Settings shows one group at a time.
    await waitFor(() => expect(hints("engines").filter((h) => h.startsWith("Version ")).length).toBeGreaterThan(0), MOUNTED);
    const engines = hints("engines").filter((h) => h.startsWith("Version "));
    await group("networking");
    await waitFor(() => expect(hints("docker-api").some((h) => /docker CLI|docker, /.test(h))).toBe(true), MOUNTED);
    const docker = hints("docker-api").filter((h) => /docker CLI|docker, /.test(h));

    await act(() => switchLanguage("pseudo"));
    await waitFor(() => expect(hints("docker-api").some((h) => docker.includes(h))).toBe(false));
    await group("engines");
    await waitFor(() => expect(hints("engines").some((h) => h.startsWith(pseudoStart("Version {{version}}.")))).toBe(true));
    for (const hint of engines) expect(hints("engines")).not.toContain(hint);
  }, 30_000);
});

describe("an app's lamp while a job runs on it", () => {
  it("keeps saying what the job does after the language changes under it", async () => {
    handlers.app_job = () => new Promise(() => {});
    renderAt("/apps", <Route path="/apps" element={<AppsPage />} />);
    const user = userEvent.setup();
    const row = await screen.findByRole("row", { name: /shop/ }, MOUNTED);
    await user.click(within(row).getByRole("button", { name: "More actions for shop" }));
    await user.click(await screen.findByRole("menuitem", { name: "Pull Images" }));
    expect(await within(row).findByText("Pull images for…")).toBeTruthy();

    // The job's title stays in English, the language it started in; the lamp finds the job by what it acts on.
    await act(() => switchLanguage("pseudo"));
    expect(await within(row).findByText(pseudo("Pull images for…"))).toBeTruthy();
  }, 30_000);
});

describe("an image's signature", () => {
  const postgres = images.find((i) => i.reference === "postgres:17-alpine")!;
  const update: UpdateCheck = {
    reference: "postgres:17-alpine",
    imageId: postgres.id,
    status: "updateAvailable",
    current: `sha256:${"0c".repeat(32)}`,
    latest: `sha256:${"4f".repeat(32)}`,
    published: new Date(Date.now() - 3 * 86_400_000).toISOString(),
    message: null,
    registry: "docker.io",
    checkedMs: Date.now() - 3_600_000,
  };

  it("says an unsigned image isn't signed once, in English and in another language", async () => {
    handlers.image_updates = ((() => ({ checks: [update], checkedMs: Date.now() - 3_600_000, undoable: [] }) satisfies ImageUpdates) as Handler);
    renderAt("/images/postgres%3A17-alpine?tab=updates", <Route path="/images/:ref" element={<ImageDetailPage />} />);
    await screen.findByText("Not signed", undefined, MOUNTED);
    expect(screen.getAllByText("Not signed")).toHaveLength(1);

    await act(() => switchLanguage("pseudo"));
    expect(await screen.findByText(pseudo("Not signed"))).toBeTruthy();
    // The backend's English summary says the same as the lamp, so it stays out.
    expect(screen.queryByText("Not signed")).toBeNull();
  }, 30_000);
});

describe("a registry's sign-in", () => {
  const registry = (over: Partial<Registry>): Registry => ({ engine: "docker", server: "ghcr.io", username: "ana", source: "gh", ...over });

  it("is one sentence for each way of signing in", async () => {
    expect(signInHint(registry({}))).toBe("Signed in as ana with the GitHub CLI.");
    expect(signInHint(registry({ source: "docker-config" }))).toBe("Signed in with the docker CLI.");
    expect(signInHint(registry({ server: "contoso.azurecr.io", source: "az", username: "00000000-0000-0000-0000-000000000000" }))).toMatch(/^Signed in with the Azure CLI\. The token expires after a few hours;/);
    expect(signInHint(registry({ source: "quayside", username: "" }))).toBe("Signed in.");

    await act(() => switchLanguage("pseudo"));
    expect(signInHint(registry({}))).toBe(inPseudo("Signed in as {{username}} with the {{cli}}.", { username: "ana", cli: "GitHub CLI" }));
  });
});
