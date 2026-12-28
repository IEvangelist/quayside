// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useEffect } from "react";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers, type Handler } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import { containerId } from "../../demo/fixtures/world";
import { ActivityPanel } from "../components/Activity";
import { RunDoctorButton } from "../components/DoctorButton";
import { ContainerNetworkPanel } from "../components/NetDiag";
import NetworkDoctorPanel from "../components/NetworkDoctor";
import { ActivityProvider, useActivity } from "../lib/activity";
import { resetDoctorRuns, type DoctorReport, type DoctorRequest } from "../lib/doctor";
import { EngineProvider, useEngine } from "../lib/engine";
import type { EngineNetwork } from "../lib/engineNetwork";
import type { TraceReport } from "../lib/netdiag";
import { PreferencesProvider } from "../lib/preferences";
import { UiProvider } from "../lib/ui";
import { UpdatesProvider } from "../lib/updates";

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
  resetDoctorRuns();
});

function answer(command: string, handler: Handler) {
  const spy = vi.fn(handler);
  handlers[command] = spy;
  return spy;
}

/** Records each run's request and still answers with the demo's run. */
function watchRuns() {
  return answer("netdiag_doctor", (a) => original.netdiag_doctor(a));
}

function Providers({ children, at = "/diagnostics?tab=network" }: { children: React.ReactNode; at?: string }) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return (
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={[at]}>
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

function renderDoctor(props: Partial<React.ComponentProps<typeof NetworkDoctorPanel>> = {}) {
  render(
    <Providers>
      <Connected>
        <NetworkDoctorPanel panelKey="test" href="/diagnostics?tab=network" {...props} />
      </Connected>
    </Providers>,
  );
}

/** The run button once the engine has said whether it has the helper image. */
const runButton = () =>
  waitFor(
    () => {
      const button = screen.getByRole("button", { name: /Run Network Doctor|Pull Helper and Run/ });
      expect(button.hasAttribute("disabled")).toBe(false);
      return button;
    },
    { timeout: 10_000 },
  );
const requestOf = (spy: ReturnType<typeof vi.fn>, call = 0) => spy.mock.calls[call][0].request as DoctorRequest;

/** An intercepted network on Docker Engine: the chain ends at a root nothing public signs. */
const intercepted: DoctorReport = {
  engine: "docker",
  source: null,
  sourceLabel: "a new container",
  target: "registry-1.docker.io",
  host: "registry-1.docker.io",
  port: 443,
  tls: true,
  url: "https://registry-1.docker.io/",
  helperImage: "busybox:1.37",
  proxy: null,
  hops: [
    { hop: "container", label: "New container", status: "warn" },
    { hop: "engine", label: "Docker Engine", status: "pass" },
    { hop: "host", label: "This PC", status: "warn" },
    { hop: "proxy", label: "No proxy", status: "skipped" },
    { hop: "target", label: "registry-1.docker.io", status: "pass" },
  ],
  startedMs: Date.UTC(2026, 11, 28, 9, 30),
  elapsedMs: 6120,
  steps: [
    {
      id: "containerTls",
      hop: "container",
      title: "Check TLS from a new container",
      status: "warn",
      summary: "TLS 1.3, signed by Contoso TLS Inspection Root, which isn't a public authority",
      explanation: "Something between a new container and registry-1.docker.io reads HTTPS and signs it again with its own authority, as company firewalls do.",
      evidence: [{ command: "docker exec -i quayside-helper-doctor-1 nc registry-1.docker.io 443", output: "0 registry-1.docker.io\n  issued by Contoso TLS Inspection CA 2" }],
      elapsedMs: 212,
    },
    { id: "target", hop: "target", title: "Request https://registry-1.docker.io/", status: "pass", summary: "registry-1.docker.io answered 401 to Quayside", explanation: null, evidence: [], elapsedMs: 286 },
  ],
  verdict: {
    status: "fail",
    summary: "Your network signs HTTPS for registry-1.docker.io as Contoso TLS Inspection Root, which isn't a public authority.",
    hop: "container",
    fixes: [
      {
        kind: "trustCertificate",
        title: "Trust Contoso TLS Inspection Root in engines and containers",
        detail: "Adds Contoso TLS Inspection Root to Quayside's certificates, applies it to Docker Engine, and turns on Trust added certificates in new containers.",
        snippet: null,
        engine: "docker",
        certificate: { fingerprint: "ab".repeat(32), subject: "Contoso TLS Inspection Root", issuer: "Contoso TLS Inspection Root", notBeforeMs: 0, notAfterMs: Date.UTC(2035, 0, 1), selfSigned: true },
        network: null,
        subnet: null,
        avoid: [],
        href: "/settings?section=network",
      },
    ],
  },
};

const notApplied: EngineNetwork = {
  engine: "docker",
  name: "Docker Engine in Ubuntu-24.04",
  state: "notApplied",
  summary: "Docker Engine doesn't have Quayside's 1 added certificate yet.",
  proxy: null,
  certificates: 0,
  matches: false,
  changes: [
    { kind: "write", target: "/usr/local/share/ca-certificates/quayside/", detail: "Contoso TLS Inspection Root" },
    { kind: "run", target: "update-ca-certificates", detail: "Adds them to the distro's trusted certificates." },
  ],
  restart: false,
  elsewhere: null,
  notes: [],
};

describe("Network Doctor", () => {
  it("follows the way out from a new container, hop by hop, and says it works", async () => {
    const runs = watchRuns();
    renderDoctor();
    const user = userEvent.setup();
    await user.click(await runButton());
    await waitFor(() => expect(runs).toHaveBeenCalledTimes(1));
    expect(requestOf(runs)).toEqual({ source: null, target: "registry-1.docker.io", allowPull: false });
    await screen.findByText(/^The way out works: A new container reaches registry-1\.docker\.io\./, { selector: ".banner-title" }, { timeout: 10_000 });
    const path = screen.getByRole("list", { name: "The way out" });
    expect(within(path).getAllByRole("listitem").map((li) => li.textContent)).toEqual([
      expect.stringContaining("New container"),
      expect.stringContaining("WSL Containers"),
      expect.stringContaining("This PC"),
      expect.stringContaining("No proxy"),
      expect.stringContaining("registry-1.docker.io"),
    ]);
    // Each hop's steps sit under its own heading, and a hop's station jumps to them.
    for (const heading of ["A new container", "Where WSL Containers runs", "This PC", "The proxy", "registry-1.docker.io"]) {
      expect(screen.getByRole("heading", { name: new RegExp(heading.replace(".", "\\.")) })).toBeTruthy();
    }
    await user.click(within(path).getByRole("button", { name: /Where WSL Containers runs/ }));
    expect(document.activeElement?.textContent).toContain("Where WSL Containers runs");
    expect(screen.getByRole("list", { name: "Steps for This PC" })).toBeTruthy();
    expect(screen.getAllByRole("status").some((s) => s.textContent?.startsWith("The way out works"))).toBe(true);
  }, 20_000);

  it("trusts the network's authority only after showing what will change, then opens the engine's Apply", async () => {
    answer("netdiag_doctor", () => intercepted);
    const trust = answer("netdiag_doctor_trust", () => null);
    const save = answer("network_containers_save", (a) => original.network_containers_save(a));
    answer("network_engine_status", (a) => (a.engine === "docker" ? notApplied : original.network_engine_status(a)));
    renderDoctor();
    const user = userEvent.setup();
    await user.click(await runButton());
    await screen.findByText(/^The way out is broken: Your network signs HTTPS/, { selector: ".banner-title" });
    expect(within(screen.getByRole("list", { name: "The way out" })).getByText("Breaks here")).toBeTruthy();

    await user.click(screen.getByRole("button", { name: "Trust…" }));
    const dialog = await screen.findByRole("dialog", { name: "Trust Contoso TLS Inspection Root?" });
    const changes = within(dialog).getByRole("list", { name: "What will change" });
    expect(within(changes).getAllByRole("listitem").map((li) => li.textContent)).toEqual([
      expect.stringContaining("Adds Contoso TLS Inspection Root"),
      expect.stringContaining("Turns on Trust added certificates in new containers"),
      expect.stringContaining("Then shows Apply to Docker Engine"),
    ]);
    expect(within(dialog).getByText(/abab abab/)).toBeTruthy();
    expect(trust).not.toHaveBeenCalled();
    await user.click(within(dialog).getByRole("button", { name: "Trust" }));
    await waitFor(() => expect(trust).toHaveBeenCalledWith(expect.objectContaining({ fingerprint: "ab".repeat(32) })));
    expect(save).toHaveBeenCalledWith(expect.objectContaining({ proxy: null, certificates: true }));
    const apply = await screen.findByRole("dialog", { name: "Apply to Docker Engine in Ubuntu-24.04?" });
    expect(within(apply).getByText("update-ca-certificates")).toBeTruthy();
  }, 20_000);

  it("asks to pull its helper first when the engine doesn't have it", async () => {
    answer("netdiag_doctor_context", () => ({ helperImage: "busybox:1.37", helperInstalled: false, defaultTarget: "registry-1.docker.io" }));
    const runs = answer("netdiag_doctor", () => intercepted);
    renderDoctor();
    const user = userEvent.setup();
    const button = await runButton();
    expect(button.textContent).toBe("Pull Helper and Run");
    expect(screen.getByText(/The first run pulls/).textContent).toContain("busybox:1.37");
    await user.click(button);
    await waitFor(() => expect(runs).toHaveBeenCalledTimes(1));
    expect(requestOf(runs).allowPull).toBe(true);
  }, 20_000);

  it("checks the way out only, never something on this computer", async () => {
    const runs = watchRuns();
    renderDoctor();
    const user = userEvent.setup();
    await runButton();
    await user.type(screen.getByRole("combobox", { name: "To" }), "localhost:8080");
    // The suggestions' popover hides the rest of the panel from assistive tech while it's open.
    await user.keyboard("{Escape}");
    await user.click(await runButton());
    expect((await screen.findByRole("alert")).textContent).toContain("the way out of this computer");
    expect(runs).not.toHaveBeenCalled();
  }, 20_000);

  it("starts at once from a link, once", async () => {
    const runs = watchRuns();
    const ran = vi.fn();
    renderDoctor({ initialTarget: "ghcr.io", autoRun: true, onAutoRun: ran });
    await waitFor(() => expect(runs).toHaveBeenCalledTimes(1), { timeout: 10_000 });
    expect(requestOf(runs).target).toBe("ghcr.io");
    expect(ran).toHaveBeenCalledTimes(1);
    await screen.findByText(/^The way out works: A new container reaches ghcr\.io\./, { selector: ".banner-title" }, { timeout: 10_000 });
    expect(runs).toHaveBeenCalledTimes(1);
  }, 20_000);

  it("cancels a run, and says its helpers were removed", async () => {
    const cancel = answer("job_cancel", (a) => original.job_cancel(a));
    renderDoctor();
    const user = userEvent.setup();
    await user.click(await runButton());
    await user.click(await screen.findByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(cancel).toHaveBeenCalled());
    await screen.findByText("Network Doctor stopped. Its helpers were removed.");
  }, 20_000);

  it("shows why it couldn't run", async () => {
    answer("netdiag_doctor", () => Promise.reject({ code: "notReady", message: "WSL Containers stopped answering.", detail: null }));
    renderDoctor();
    const user = userEvent.setup();
    await user.click(await runButton());
    expect((await screen.findByText("Couldn't run Network Doctor")).closest(".banner")?.textContent).toContain("WSL Containers stopped answering.");
  }, 20_000);
});

describe("Run Network Doctor elsewhere", () => {
  it("is offered on a pull that failed on the way to its registry", async () => {
    answer("image_pull", () => Promise.reject({ code: "command", message: "Get \"https://registry-1.docker.io/v2/\": tls: failed to verify certificate: x509: certificate signed by unknown authority", detail: null }));
    function Pull() {
      const { pull } = useActivity();
      const { active } = useEngine();
      useEffect(() => {
        if (active) pull(active.kind, "nginx:1.29");
      }, [active, pull]);
      return <ActivityPanel />;
    }
    render(
      <Providers>
        <Connected>
          <Pull />
        </Connected>
      </Providers>,
    );
    const link = await screen.findByRole("link", { name: "Run Network Doctor" }, { timeout: 10_000 });
    expect(link.getAttribute("href")).toBe("/diagnostics?tab=network&target=registry-1.docker.io&run=1");
  }, 20_000);

  it("is offered on Explore's errors only when the network can explain them", () => {
    render(
      <MemoryRouter>
        <RunDoctorButton target="quay.io" message="Get &quot;https://quay.io/api/v1/find&quot;: dial tcp: i/o timeout" />
        <RunDoctorButton target="quay.io" message="manifest unknown" />
        <RunDoctorButton target={null} message="i/o timeout" />
      </MemoryRouter>,
    );
    expect(screen.getAllByRole("button", { name: "Run Network Doctor" })).toHaveLength(1);
  });

  it("is a mode of a container's Trace a Request, and follows a failed trace to a host outside", async () => {
    const id = containerId("shop-api-1");
    const runs = watchRuns();
    const failed: TraceReport = {
      engine: "wslc",
      source: "shop-api-1",
      target: "https://registry.contoso.com/v2/",
      host: "registry.contoso.com",
      port: 443,
      protocol: "tcp",
      url: "https://registry.contoso.com/v2/",
      targetContainer: null,
      helperImage: "busybox:1.37",
      startedMs: Date.now(),
      steps: [],
      verdict: { status: "fail", summary: "registry.contoso.com didn't answer on port 443.", fix: null, snippet: null },
    };
    answer("netdiag_trace", () => failed);
    render(
      <Providers at={`/containers/${id}?tab=network`}>
        <Connected>
          <ContainerNetworkPanel id={id} name="shop-api-1" running />
        </Connected>
      </Providers>,
    );
    const user = userEvent.setup();
    const target = await screen.findByRole("combobox", { name: "To" }, { timeout: 10_000 });
    await user.type(target, "https://registry.contoso.com/v2/");
    await user.keyboard("{Escape}");
    await user.click(screen.getByRole("button", { name: /^(Trace|Pull Helper and Trace)$/ }));
    await user.click(await screen.findByRole("button", { name: "Run Network Doctor" }));

    expect(screen.getByRole("radio", { name: "Through the Host" }).getAttribute("aria-checked")).toBe("true");
    await waitFor(() => expect(runs).toHaveBeenCalledTimes(1), { timeout: 10_000 });
    expect(requestOf(runs)).toEqual({ source: id, target: "https://registry.contoso.com/v2/", allowPull: false });
    // The source is the container whose tab this is, so there's nothing to choose.
    expect(screen.queryByRole("button", { name: /A new container/ })).toBeNull();
    await screen.findByText(/shop-api-1 reaches registry\.contoso\.com/, { selector: ".banner-title" }, { timeout: 10_000 });
    await act(async () => {});
  }, 20_000);
});
