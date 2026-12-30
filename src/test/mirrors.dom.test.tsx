// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers, type Handler } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import { job, sender } from "../../demo/fixtures/plumbing";
import { ActivityProvider } from "../lib/activity";
import { EngineProvider, useEngine } from "../lib/engine";
import type { EngineChange } from "../lib/engineNetwork";
import type { EngineMirrors, Mirror, MirrorReport, MirrorsView, SavedRegistry } from "../lib/mirrors";
import type { TestStep } from "../lib/network";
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

function answer(command: string, handler: Handler) {
  const spy = vi.fn(handler);
  handlers[command] = spy;
  return spy;
}

function Providers({ children }: { children: React.ReactNode }) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return (
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={["/settings?group=images"]}>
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

function Connected({ children }: { children: React.ReactNode }) {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <>{children}</> : null;
}

const POLICY = "HKLM\\SOFTWARE\\Policies\\Quayside";

function mirrorOf(url: string): Mirror {
  const u = new URL(url);
  const namespace = u.pathname.replace(/^\/+|\/+$/g, "") || null;
  return { url, scheme: u.protocol === "http:" ? "http" : "https", host: u.host, namespace, usage: { served: 0, passed: 0, lastServedMs: null, problem: null, problemMs: null, skippedUntilMs: null } };
}

function viewOf(list: SavedRegistry[], locked: string[] = []): MirrorsView {
  return {
    registries: list.map((r) => ({
      upstream: r.upstream,
      label: r.upstream === "docker.io" ? "Docker Hub" : r.upstream,
      mirrors: r.mirrors.map(mirrorOf),
      locked: locked.includes(r.upstream),
      source: locked.includes(r.upstream) ? POLICY : null,
    })),
    policy: locked.length ? { locked: true, source: POLICY } : null,
  };
}

/** Answers the list from memory, the way the backend keeps it: Save replaces it. */
function keep(initial: SavedRegistry[]) {
  let list = initial;
  answer("registry_mirrors_get", () => viewOf(list));
  answer("registry_mirrors_health", () => []);
  return answer("registry_mirrors_save", (a) => {
    list = (a.registries as SavedRegistry[]).filter((r) => r.mirrors.length > 0);
    return viewOf(list);
  });
}

async function renderRegistries() {
  render(
    <Providers>
      <Connected>
        <SettingsPage />
      </Connected>
    </Providers>,
  );
  await waitFor(() => expect(document.getElementById("settings-registries")?.textContent).toMatch(/Mirrors in engines/), { timeout: 10_000 });
  return within(document.getElementById("settings-registries")!);
}

const rowOf = async (url: string) => within(await waitFor(() => document.querySelector<HTMLElement>(`[data-mirror="${url}"]`) ?? Promise.reject(new Error(`No row for ${url}`))));

describe("Settings > Registries: mirrors", () => {
  it("moves a mirror and keeps focus on it, so the keys can keep moving it", async () => {
    const save = keep([{ upstream: "docker.io", mirrors: ["https://mirror.gcr.io", "https://harbor.contoso.com/dockerhub-proxy"] }]);
    const section = await renderRegistries();
    const user = userEvent.setup({ delay: null });
    await user.click(await section.findByRole("button", { name: "Move harbor.contoso.com/dockerhub-proxy up" }));
    await waitFor(() => expect(save).toHaveBeenCalledWith({ registries: [{ upstream: "docker.io", mirrors: ["https://harbor.contoso.com/dockerhub-proxy", "https://mirror.gcr.io"] }] }));
    // Move Up is off at the top of the list, so focus goes to Move Down on the same mirror.
    await waitFor(() => expect(document.activeElement?.getAttribute("aria-label")).toBe("Move harbor.contoso.com/dockerhub-proxy down"));
    const list = section.getByRole("list", { name: "Docker Hub's mirrors, in the order Quayside tries them" });
    expect(within(list).getAllByRole("listitem")[0].textContent).toContain("harbor.contoso.com/dockerhub-proxy");
  }, 30_000);

  it("keeps the organization's mirrors as they are, and leaves other registries editable", async () => {
    answer("registry_mirrors_get", () =>
      viewOf(
        [
          { upstream: "docker.io", mirrors: ["https://mirror.contoso.com"] },
          { upstream: "ghcr.io", mirrors: ["https://harbor.contoso.com/ghcr-proxy"] },
        ],
        ["docker.io"],
      ),
    );
    answer("registry_mirrors_health", () => []);
    const section = await renderRegistries();
    const hub = await section.findByRole("group", { name: "Docker Hub" });
    expect(within(hub).getByText("Set by your organization")).toBeTruthy();
    expect(within(hub).queryByRole("button", { name: /^(Remove|Move) / })).toBeNull();
    expect(within(hub).queryByLabelText("Add a mirror for Docker Hub")).toBeNull();
    expect(within(hub).getByRole("button", { name: "Test mirror.contoso.com" })).toBeTruthy();
    const ghcr = section.getByRole("group", { name: "ghcr.io" });
    expect(within(ghcr).getByRole("button", { name: "Remove harbor.contoso.com/ghcr-proxy" })).toBeTruthy();
    expect(within(ghcr).getByLabelText("Add a mirror for ghcr.io")).toBeTruthy();
  }, 30_000);

  it("tests a mirror step by step, then adds the certificate it shows and tests again", async () => {
    const url = "https://registry.corp.contoso.com";
    keep([{ upstream: "docker.io", mirrors: [url] }]);
    const certificate = { fingerprint: "ab".repeat(32), subject: "Contoso Registry CA", issuer: "Contoso Registry CA", notBeforeMs: 0, notAfterMs: 4_102_444_800_000, selfSigned: true };
    const step = (status: TestStep["status"], summary: string): TestStep => ({ id: "connect", title: "Connect to registry.corp.contoso.com", status, summary, detail: null, elapsedMs: null });
    let trusted = false;
    const test = answer("registry_mirror_test", (a): MirrorReport => {
      sender<MirrorReport>(a.onReport)({ url, upstream: "docker.io", steps: [step("running", "")], verdict: null });
      return trusted
        ? {
            url,
            upstream: "docker.io",
            steps: [step("pass", "Connected over HTTPS directly, and the certificate checks out.")],
            verdict: { status: "pass", summary: "registry.corp.contoso.com works as a mirror of Docker Hub, 38 ms away.", fix: null, action: null, certificate: null },
          }
        : {
            url,
            upstream: "docker.io",
            steps: [step("fail", "Its certificate was signed by an authority this computer doesn't trust.")],
            verdict: { status: "fail", summary: "registry.corp.contoso.com's certificate was signed by an authority this computer doesn't trust.", fix: "Add it.", action: "trustCertificate", certificate },
          };
    });
    const trust = answer("registry_mirror_trust", () => {
      trusted = true;
      return viewOf([{ upstream: "docker.io", mirrors: [url] }]);
    });
    await renderRegistries();
    const user = userEvent.setup({ delay: null });
    const row = await rowOf(url);
    await user.click(row.getByRole("button", { name: "Test registry.corp.contoso.com" }));
    await row.findByText(/^Doesn't work: registry\.corp\.contoso\.com's certificate/);
    expect(row.getByRole("list", { name: "Steps of the test of registry.corp.contoso.com" })).toBeTruthy();
    expect(row.getByText(/Contoso Registry CA, SHA-256/)).toBeTruthy();
    await user.click(row.getByRole("button", { name: "Add This Certificate" }));
    await waitFor(() => expect(trust).toHaveBeenCalledWith({ fingerprint: certificate.fingerprint }));
    await row.findByText("Works: registry.corp.contoso.com works as a mirror of Docker Hub, 38 ms away.");
    expect(test).toHaveBeenCalledTimes(2);
  }, 30_000);

  it("stops a test when its mirror is removed mid-test", async () => {
    const save = keep([{ upstream: "docker.io", mirrors: ["https://cache.contoso.com", "https://mirror.gcr.io"] }]);
    let started: string | undefined;
    answer("registry_mirror_test", (a) => {
      started = a.jobId as string;
      return job(started, () => () => undefined);
    });
    const cancel = answer("job_cancel", original.job_cancel);
    await renderRegistries();
    const user = userEvent.setup({ delay: null });
    const row = await rowOf("https://cache.contoso.com");
    await user.click(row.getByRole("button", { name: "Test cache.contoso.com" }));
    await row.findByRole("button", { name: "Cancel Test" });
    await user.click(row.getByRole("button", { name: "Remove cache.contoso.com" }));
    await waitFor(() => expect(save).toHaveBeenCalledWith({ registries: [{ upstream: "docker.io", mirrors: ["https://mirror.gcr.io"] }] }));
    await waitFor(() => expect(cancel).toHaveBeenCalledWith({ jobId: started }));
  }, 30_000);
});

describe("Settings > Registries: mirrors in engines", () => {
  const reload: EngineChange = { kind: "restart", target: "systemctl reload docker", detail: "Docker Engine reads its mirrors again. Running containers keep running." };
  const docker = (more: Partial<EngineMirrors>): EngineMirrors => ({
    engine: "docker",
    name: "Docker Engine in Ubuntu-24.04",
    state: "notApplied",
    summary: "Docker Engine pulls from Docker Hub directly; Quayside uses mirror.gcr.io.",
    mirrors: [],
    matches: false,
    changes: [{ kind: "write", target: "/etc/docker/daemon.json", detail: "Sets registry-mirrors to https://mirror.gcr.io." }, reload],
    restart: false,
    elsewhere: null,
    snippet: null,
    diff: { path: "/etc/docker/daemon.json", lines: [{ kind: "add", old: null, new: 1, text: '{ "registry-mirrors": ["https://mirror.gcr.io"] }' }] },
    notes: [],
    ...more,
  });

  async function renderEngines(row: () => EngineMirrors) {
    answer("registry_mirrors_engine_status", (a) => (a.engine === "docker" ? row() : original.registry_mirrors_engine_status(a)));
    const section = await renderRegistries();
    return section.getByRole("list", { name: "Engine mirrors" });
  }

  it("previews daemon.json, then applies it with a reload and no restart to choose", async () => {
    let row = docker({});
    const apply = answer("registry_mirrors_engine_apply", () => {
      row = docker({ state: "applied", summary: "Docker Engine pulls Docker Hub images through mirror.gcr.io, then from Docker Hub itself.", changes: [], diff: null, matches: true });
      return row;
    });
    const engines = await renderEngines(() => row);
    const user = userEvent.setup({ delay: null });
    await user.click(await within(engines).findByRole("button", { name: "Apply…" }));
    const dialog = await screen.findByRole("dialog", { name: "Apply to Docker Engine in Ubuntu-24.04?" });
    expect(within(dialog).getByRole("figure", { name: "Change to daemon.json" }).textContent).toContain('"registry-mirrors"');
    expect(within(dialog).getByRole("list", { name: "Then" }).textContent).toContain("Runs systemctl reload docker");
    expect(within(dialog).queryByRole("button", { name: "Apply and Restart" })).toBeNull();
    await user.click(within(dialog).getByRole("button", { name: "Apply" }));
    await waitFor(() => expect(apply).toHaveBeenCalledWith({ engine: "docker", restart: false }));
    await within(engines).findByText("Docker Engine pulls Docker Hub images through mirror.gcr.io, then from Docker Hub itself.");
  }, 30_000);

  it("has Docker Engine read its settings again without asking, since nothing stops", async () => {
    let row = docker({ state: "needsRestart", summary: "Quayside wrote the mirrors into /etc/docker/daemon.json.", changes: [reload], diff: null });
    const apply = answer("registry_mirrors_engine_apply", () => {
      row = docker({ state: "applied", summary: "Docker Engine pulls Docker Hub images through mirror.gcr.io, then from Docker Hub itself.", changes: [], diff: null, matches: true });
      return row;
    });
    const engines = await renderEngines(() => row);
    // Network settings' Engines list has its own Check Again button for the same engine.
    expect(await within(engines).findByRole("button", { name: "Check Docker Engine in Ubuntu-24.04's mirrors again" })).toBeTruthy();
    await userEvent.setup({ delay: null }).click(await within(engines).findByRole("button", { name: "Reload Docker Engine" }));
    await waitFor(() => expect(apply).toHaveBeenCalledWith({ engine: "docker", restart: true }));
    expect(screen.queryByRole("alertdialog")).toBeNull();
    await within(engines).findByText("Applied");
  }, 30_000);

  it("gives an engine Quayside only reads the setting to paste into it", async () => {
    const snippet = '"registry-mirrors": [\n  "https://mirror.gcr.io"\n]';
    const engines = await renderEngines(() =>
      docker({ name: "Docker Desktop", state: "readOnly", summary: "Docker Desktop pulls from Docker Hub directly.", changes: [], diff: null, elsewhere: "Docker Desktop's Settings > Docker Engine", snippet }),
    );
    await within(engines).findByText("Change it in Docker Desktop's Settings > Docker Engine.");
    expect(within(engines).getByLabelText("The setting to add for Docker Desktop").textContent).toBe(snippet);
    expect(within(engines).getByRole("button", { name: "Copy the setting for Docker Desktop" })).toBeTruthy();
    expect(within(engines).queryByRole("button", { name: "Apply…" })).toBeNull();
  }, 30_000);
});
