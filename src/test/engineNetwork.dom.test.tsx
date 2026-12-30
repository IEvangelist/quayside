// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers, type Handler } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import { RunDialog } from "../components/RunDialog";
import { ActivityProvider } from "../lib/activity";
import { EngineProvider, useEngine } from "../lib/engine";
import type { ContainersNetwork, EngineChange, EngineNetwork } from "../lib/engineNetwork";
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

const restart: EngineChange = { kind: "restart", target: "systemctl restart docker", detail: "Restarts Docker Engine so it reads them." };
const docker = (more: Partial<EngineNetwork>): EngineNetwork => ({
  engine: "docker",
  name: "Docker Engine in Ubuntu-24.04",
  state: "notApplied",
  summary: "Docker Engine pulls directly; Quayside uses proxy.contoso.com:8080.",
  proxy: null,
  certificates: 0,
  matches: false,
  changes: [
    { kind: "write", target: "/etc/systemd/system/docker.service.d/quayside-proxy.conf", detail: "Gives dockerd the proxy from /etc/quayside/proxy.env." },
    { kind: "write", target: "/etc/quayside/proxy.env", detail: "HTTP_PROXY, HTTPS_PROXY and NO_PROXY, for proxy.contoso.com:8080. Only root can read it." },
    { kind: "run", target: "update-ca-certificates", detail: "Adds them to the distro's trusted certificates." },
    restart,
  ],
  restart: true,
  elsewhere: null,
  notes: [],
  ...more,
});

const containers = (more: Partial<ContainersNetwork>): ContainersNetwork => ({
  proxy: false,
  certificates: false,
  locks: { proxy: false, certificates: false },
  variables: [],
  bundle: null,
  added: 2,
  proxyHost: "proxy.contoso.com:8080",
  loopback: false,
  signInLeftOut: true,
  ...more,
});

function Providers({ children }: { children: React.ReactNode }) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return (
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={["/settings?group=networking"]}>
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

async function renderNetwork() {
  render(
    <Providers>
      <Connected>
        <SettingsPage />
      </Connected>
    </Providers>,
  );
  await waitFor(() => expect(document.getElementById("settings-network")?.textContent).toMatch(/Engines/), { timeout: 10_000 });
  return within(document.getElementById("settings-network")!);
}

describe("Settings > Network: engines", () => {
  it("previews what Apply changes, then applies and restarts Docker Engine", async () => {
    let row = docker({});
    answer("network_engine_status", (a) => (a.engine === "docker" ? row : original.network_engine_status(a)));
    const apply = answer("network_engine_apply", (a) => {
      row = docker({ state: "applied", summary: "Pulls go through proxy.contoso.com:8080 and 2 added certificates, as Quayside's do.", changes: [], restart: false, matches: true });
      return a.restart ? row : null;
    });
    const section = await renderNetwork();
    const engines = section.getByRole("list", { name: "Engines" });
    await waitFor(() => expect(within(engines).getByText("Not applied")).toBeTruthy());
    expect(within(engines).getByText("Not supported")).toBeTruthy();
    const user = userEvent.setup({ delay: null });
    await user.click(within(engines).getByRole("button", { name: "Apply…" }));
    const dialog = await screen.findByRole("dialog", { name: "Apply to Docker Engine in Ubuntu-24.04?" });
    const changes = within(dialog).getByRole("list", { name: "What will change" });
    expect(within(changes).getAllByRole("listitem").map((li) => li.textContent)).toEqual([
      expect.stringContaining("Writes /etc/systemd/system/docker.service.d/quayside-proxy.conf"),
      expect.stringContaining("Writes /etc/quayside/proxy.env"),
      expect.stringContaining("Runs update-ca-certificates"),
    ]);
    expect(within(dialog).getByText("Docker Engine restarts to read them")).toBeTruthy();
    expect(within(dialog).getByText(/stop; ones with a restart policy start again|nothing stops/)).toBeTruthy();
    expect(document.activeElement?.textContent).toBe("Cancel");
    expect(apply).not.toHaveBeenCalled();
    await user.click(within(dialog).getByRole("button", { name: "Apply and Restart" }));
    await waitFor(() => expect(apply).toHaveBeenCalledWith({ engine: "docker", restart: true }));
    await waitFor(() => expect(within(engines).getByText("Applied")).toBeTruthy());
    expect(screen.queryByRole("dialog", { name: /Apply to/ })).toBeNull();
  }, 30_000);

  it("leaves an engine waiting for a restart, and restarts it after asking", async () => {
    let row = docker({ state: "needsRestart", summary: "Quayside wrote proxy.contoso.com:8080 into Ubuntu-24.04. Docker Engine uses them once it restarts.", changes: [restart] });
    answer("network_engine_status", (a) => (a.engine === "docker" ? row : original.network_engine_status(a)));
    const apply = answer("network_engine_apply", () => {
      row = docker({ state: "applied", summary: "Pulls go through proxy.contoso.com:8080, as Quayside's do.", changes: [], restart: false });
      return row;
    });
    const section = await renderNetwork();
    const engines = section.getByRole("list", { name: "Engines" });
    await waitFor(() => expect(within(engines).getByText("Needs restart")).toBeTruthy());
    const user = userEvent.setup({ delay: null });
    await user.click(within(engines).getByRole("button", { name: "Restart Docker Engine…" }));
    const confirm = await screen.findByRole("alertdialog");
    expect(within(confirm).getByText("Restart Docker Engine?")).toBeTruthy();
    expect(apply).not.toHaveBeenCalled();
    await user.click(within(confirm).getByRole("button", { name: "Restart" }));
    await waitFor(() => expect(apply).toHaveBeenCalledWith({ engine: "docker", restart: true }));
    await waitFor(() => expect(within(engines).getByText("Applied")).toBeTruthy());
  }, 30_000);

  it("says where to change an engine Quayside only reads", async () => {
    answer("network_engine_status", (a) =>
      a.engine === "docker"
        ? docker({ name: "Docker Desktop", state: "readOnly", summary: "Docker Desktop sets its own proxy and pulls directly.", changes: [], restart: false, elsewhere: "Docker Desktop's Settings > Resources > Proxies" })
        : original.network_engine_status(a),
    );
    const section = await renderNetwork();
    const engines = section.getByRole("list", { name: "Engines" });
    await waitFor(() => expect(within(engines).getByText("Differs")).toBeTruthy());
    expect(within(engines).getByText("Change it in Docker Desktop's Settings > Resources > Proxies.")).toBeTruthy();
    expect(within(engines).queryByRole("button", { name: "Apply…" })).toBeNull();
  }, 30_000);
});

describe("Settings > Network: new containers", () => {
  it("passes the proxy to new containers and lists what they get", async () => {
    let view = containers({});
    answer("network_containers_status", () => view);
    const save = answer("network_containers_save", (a) => {
      view = containers({
        proxy: a.proxy === true,
        variables: ["HTTP_PROXY", "http_proxy", "HTTPS_PROXY", "https_proxy", "NO_PROXY", "no_proxy"].map((name) => ({ name, value: name.toLowerCase().startsWith("no") ? "localhost" : "http://proxy.contoso.com:8080" })),
      });
      return view;
    });
    const section = await renderNetwork();
    await waitFor(() => expect(section.getByText(/Your proxy sign-in stays out/)).toBeTruthy());
    expect(section.queryByRole("definition")).toBeNull();
    const user = userEvent.setup({ delay: null });
    await user.click(section.getByRole("switch", { name: "Pass the proxy to new containers" }));
    await waitFor(() => expect(save).toHaveBeenCalledWith({ proxy: true, certificates: null }));
    const manifest = await section.findByRole("group", { name: "What new containers get" });
    expect(within(manifest).getAllByRole("term").map((t) => t.textContent)).toEqual(["HTTP_PROXY", "HTTPS_PROXY", "NO_PROXY"]);
  }, 30_000);

  it("shows a switch the organization locks, and can't change it", async () => {
    answer("network_containers_status", () => containers({ certificates: true, locks: { proxy: false, certificates: true } }));
    const save = answer("network_containers_save", () => containers({}));
    const section = await renderNetwork();
    const locked = await section.findByRole("switch", { name: "Trust added certificates in new containers" });
    await waitFor(() => expect((locked as HTMLInputElement).disabled).toBe(true));
    expect((locked as HTMLInputElement).checked).toBe(true);
    expect(section.getAllByText("Set by your organization").length).toBeGreaterThanOrEqual(1);
    await userEvent.setup({ delay: null }).click(locked);
    expect(save).not.toHaveBeenCalled();
  }, 30_000);
});

describe("Run a Container", () => {
  async function renderRun(edit = false) {
    render(
      <Providers>
        <Connected>
          <RunDialog
            image="nginx:1.29"
            edit={edit ? { containerId: "abc", spec: { image: "nginx:1.29", name: "web", ports: [], env: [], volumes: [] }, running: true } : null}
            onClose={() => {}}
          />
        </Connected>
      </Providers>,
    );
    return screen.findByRole("dialog");
  }

  it("says the proxy and certificates are passed in when the switches are on", async () => {
    answer("network_containers_status", () =>
      containers({
        proxy: true,
        certificates: true,
        variables: [{ name: "HTTPS_PROXY", value: "http://proxy.contoso.com:8080" }],
        bundle: "C:\\Users\\you\\.quayside\\container-certificates\\ca-bundle.crt",
      }),
    );
    const dialog = await renderRun();
    await waitFor(() => expect(within(dialog).getByText("Proxy and certificates passed in.")).toBeTruthy());
    expect(within(dialog).getByRole("note").textContent).toContain("/etc/ssl/quayside/ca-bundle.crt");
  }, 30_000);

  it("says nothing when new containers get nothing, or when editing a container", async () => {
    const read = answer("network_containers_status", () => containers({ proxyHost: null, added: 0 }));
    const dialog = await renderRun();
    await waitFor(() => expect(read).toHaveBeenCalled());
    expect(within(dialog).queryByRole("note")).toBeNull();
    cleanup();
    const editing = answer("network_containers_status", () => containers({ proxy: true, variables: [{ name: "HTTPS_PROXY", value: "http://p:1" }] }));
    const edit = await renderRun(true);
    expect(within(edit).queryByText(/passed in/)).toBeNull();
    expect(editing).not.toHaveBeenCalled();
  }, 30_000);
});
