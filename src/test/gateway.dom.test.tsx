// @vitest-environment jsdom
/**
 * The MCP gateway's screens over the demo's fixtures (Labs flag mcp-gateway): the AI page's MCP
 * servers, Add Server's catalog and review, a server's page with each tool's level, its settings,
 * and the approval that names the server. Nothing is asked while the flag is off.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter, Route, Routes } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import type { Handler } from "../../demo/fixtures/plumbing";
import type { McpPrompt } from "../lib/api";
import type { FeaturesView } from "../lib/features";

let handlers: Record<string, Handler>;
let original: Record<string, Handler>;

beforeAll(async () => {
  // The fixture reads its flags and engine as it loads, so the address is set before it does.
  window.history.replaceState(null, "", "/?flags=mcp-gateway&engine=docker");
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
  Element.prototype.scrollTo = () => {};
  ({ handlers } = await import("../../demo/fixtures/handlers"));
  (await import("../../demo/fixtures/mock")).installMocks();
  original = { ...handlers };
  // Loaded once here, under beforeAll's timeout, so a busy run doesn't spend the first test's on them.
  await Promise.all([
    import("../lib/activity"),
    import("../lib/engine"),
    import("../lib/preferences"),
    import("../lib/ui"),
    import("../components/gateway/McpServers"),
    import("../components/gateway/AddServerDialog"),
    import("../pages/McpServer"),
  ]);
}, 120_000);

afterEach(() => {
  cleanup();
  Object.assign(handlers, original);
});

function spy(command: string, handler: Handler = original[command]) {
  const fn = vi.fn(handler);
  handlers[command] = fn;
  return fn;
}

async function renderAt(route: string, children: ReactNode) {
  const [{ ActivityProvider }, { EngineProvider }, { PreferencesProvider }, { UiProvider }] = await Promise.all([
    import("../lib/activity"),
    import("../lib/engine"),
    import("../lib/preferences"),
    import("../lib/ui"),
  ]);
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={[route]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <UiProvider>
                <main id="main">{children}</main>
              </UiProvider>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>,
  );
}

async function renderPane() {
  const { default: McpServers } = await import("../components/gateway/McpServers");
  await renderAt("/ai", <McpServers />);
  return screen.findByRole("list", { name: "MCP servers" }, { timeout: 10_000 });
}

async function renderServer(route: string) {
  const { McpServerPage } = await import("../pages/McpServer");
  await renderAt(
    route,
    <Routes>
      <Route path="/ai/mcp/:id" element={<McpServerPage />} />
      <Route path="/ai" element={<p>AI page</p>} />
    </Routes>,
  );
}

const rowOf = (list: HTMLElement, name: string) => within(list).getAllByRole("listitem").find((li) => within(li).queryByRole("link", { name }))!;

describe("the MCP gateway", () => {
  it("lists each server with its lamp, its tools and what it still needs", async () => {
    const list = await renderPane();
    expect(within(list).getAllByRole("listitem")).toHaveLength(4);

    const github = within(rowOf(list, "GitHub"));
    expect(github.getByText("Running")).toBeTruthy();
    expect(github.getByText("Sandbox")).toBeTruthy();
    expect(github.getByText(/15 of 16 tools offered · \d+(\.\d)? kB of tools · 128 calls/)).toBeTruthy();
    expect(github.getByRole("button", { name: "Stop github" })).toBeTruthy();

    const brave = within(rowOf(list, "Brave Search"));
    expect(brave.getByText("Needs a Secret")).toBeTruthy();
    expect(brave.getByText("Needs BRAVE_API_KEY before it can start.")).toBeTruthy();
    expect(brave.getByRole("link", { name: "Add Secret" }).getAttribute("href")).toContain("/ai/mcp/d2c95e17?tab=settings");

    const notion = within(rowOf(list, "Notion"));
    expect(notion.getByText("Needs Sign In")).toBeTruthy();
    expect(notion.getByText("Remote")).toBeTruthy();
    expect(notion.getByRole("button", { name: "Sign In" })).toBeTruthy();

    const playwright = within(rowOf(list, "Playwright"));
    expect(playwright.getByText("Stopped")).toBeTruthy();
    expect(playwright.getByText(/browser_navigate: Executable doesn't exist/)).toBeTruthy();
  });

  it("turns a server off for agents with its switch", async () => {
    const update = spy("gateway_update");
    const list = await renderPane();
    await userEvent.click(within(rowOf(list, "Playwright")).getByRole("switch", { name: "Offer playwright to agents" }));
    await waitFor(() => expect(update).toHaveBeenCalledWith({ id: "b47e9d10", change: { enabled: false } }));
  });

  it("adds a server after its review shows what it can reach and the secret it needs", async () => {
    const add = spy("gateway_add");
    const user = userEvent.setup();
    await renderPane();
    await user.click(screen.getByRole("button", { name: "Add Server…" }));
    const dialog = await screen.findByRole("dialog");
    const recommended = await within(dialog).findByRole("list", { name: "Recommended servers" });
    for (const name of ["GitHub", "Playwright", "Filesystem", "Fetch"]) expect(within(recommended).getByText(name)).toBeTruthy();
    expect(within(recommended).getByText("Added as github")).toBeTruthy();

    await user.type(within(dialog).getByRole("searchbox", { name: "Search the MCP Registry" }), "postgres");
    const found = await within(dialog).findByRole("list", { name: "Servers found" }, { timeout: 3_000 });
    await user.click(within(found).getByRole("button", { name: "Postgres" }));

    await within(dialog).findByRole("heading", { name: "Add Postgres" });
    expect((within(dialog).getByRole("textbox", { name: "Toolset name" }) as HTMLInputElement).value).toBe("postgres");
    expect(within(dialog).getByText("Quayside makes a sandbox for it on Docker Engine, with its own kernel through gVisor (runsc).")).toBeTruthy();
    expect(within(dialog).getByText("It can reach registry.npmjs.org and nothing else.")).toBeTruthy();
    expect(within(dialog).getByText("Every tool starts at Ask First, so nothing runs until you allow it.")).toBeTruthy();

    await user.click(within(dialog).getByRole("button", { name: "Add Server" }));
    expect(await within(dialog).findByText("Fill in DATABASE_URL first.")).toBeTruthy();
    expect(add).not.toHaveBeenCalled();

    await user.type(within(dialog).getByLabelText(/DATABASE_URL/), "postgres://reader@db:5432/shop");
    await user.click(within(dialog).getByRole("button", { name: "Add Server" }));
    await waitFor(() =>
      expect(add).toHaveBeenCalledWith({
        server: { registry: "io.github.contoso/postgres-mcp", way: 0, name: "postgres", values: {}, secrets: { "env:DATABASE_URL": "postgres://reader@db:5432/shop" }, hosts: ["registry.npmjs.org"] },
      }),
    );
  });

  it("says why a server can't run here, and doesn't offer to add it", async () => {
    const user = userEvent.setup();
    await renderPane();
    await user.click(screen.getByRole("button", { name: "Add Server…" }));
    const dialog = await screen.findByRole("dialog");
    await user.type(within(dialog).getByRole("searchbox", { name: "Search the MCP Registry" }), "dotnet");
    const found = await within(dialog).findByRole("list", { name: "Servers found" }, { timeout: 3_000 });
    await user.click(within(found).getByRole("button", { name: ".NET tools", description: /Can't run here/ }));
    expect(await within(dialog).findByText("Quayside can't run .NET tools")).toBeTruthy();
    expect(within(dialog).getByText(/This is a NuGet package, which needs .NET's dnx/)).toBeTruthy();
    expect((within(dialog).getByRole("button", { name: "Add Server" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("doesn't offer a server whose secrets the engine can't take", async () => {
    const reason = "Apple's containers take environment values only as arguments, where other programs can read them, so Quayside doesn't give a server its secrets there.";
    spy("gateway_preview", async (a) => {
      const preview = (await original.gateway_preview(a)) as { isolating: object };
      return { ...preview, isolating: { engine: "apple", isolation: "appleVm", runtime: null, plain: null, unsupported: null, secrets: reason } };
    });
    const add = spy("gateway_add");
    const user = userEvent.setup();
    await renderPane();
    await user.click(screen.getByRole("button", { name: "Add Server…" }));
    const dialog = await screen.findByRole("dialog");
    await user.type(within(dialog).getByRole("searchbox", { name: "Search the MCP Registry" }), "postgres");
    const found = await within(dialog).findByRole("list", { name: "Servers found" }, { timeout: 3_000 });
    await user.click(within(found).getByRole("button", { name: "Postgres" }));
    expect(await within(dialog).findByText(reason)).toBeTruthy();
    expect((within(dialog).getByRole("button", { name: "Add Server" }) as HTMLButtonElement).disabled).toBe(true);
    expect(add).not.toHaveBeenCalled();
  });

  it("sets each tool Off, Ask First or Allow, and every tool at once", async () => {
    const setTool = spy("gateway_set_tool");
    const user = userEvent.setup();
    await renderServer("/ai/mcp/5c1d9e02");
    const tools = await screen.findByRole("list", { name: "github's tools" }, { timeout: 10_000 });
    const off = within(tools).getByRole("radiogroup", { name: "github.delete_file" });
    expect((within(off).getByRole("radio", { name: "Off" }) as HTMLElement).getAttribute("aria-checked")).toBe("true");
    expect(within(tools).getByText("Destructive, it says")).toBeTruthy();

    await user.click(within(within(tools).getByRole("radiogroup", { name: "github.create_issue" })).getByRole("radio", { name: "Allow" }));
    await waitFor(() => expect(setTool).toHaveBeenCalledWith({ id: "5c1d9e02", tool: "create_issue", level: "allow" }));

    await user.click(screen.getByRole("button", { name: "Set Every Tool…" }));
    await user.click(await screen.findByRole("menuitem", { name: "Set Every Tool to Ask First" }));
    await waitFor(() => expect(setTool).toHaveBeenCalledWith({ id: "5c1d9e02", tool: "", level: "ask" }));
    expect(screen.getAllByText(/\d kB of tools/).length).toBeGreaterThan(0);
  });

  it("takes a missing secret in Settings", async () => {
    const update = spy("gateway_update");
    const user = userEvent.setup();
    await renderServer("/ai/mcp/d2c95e17?tab=settings");
    expect(await screen.findByText("Needs BRAVE_API_KEY before it can start.", {}, { timeout: 10_000 })).toBeTruthy();
    await user.type(screen.getByLabelText(/^BRAVE_API_KEY/), "BSA-demo-key");
    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(update).toHaveBeenCalledWith({ id: "d2c95e17", change: { secrets: { "env:BRAVE_API_KEY": "BSA-demo-key" } } }));
  });

  it("changes the hosts a server's sandbox reaches, and refuses one that isn't a host", async () => {
    const update = spy("gateway_update");
    const user = userEvent.setup();
    await renderServer("/ai/mcp/5c1d9e02?tab=settings");
    const field = await screen.findByLabelText("Hosts it can reach", {}, { timeout: 10_000 });
    expect((field as HTMLInputElement).value).toBe("api.github.com, github.com, uploads.github.com");

    await user.clear(field);
    await user.type(field, "api.github.com:443");
    expect(await screen.findByText("api.github.com:443 isn't a host name, *.domain or address.")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(update).not.toHaveBeenCalled();

    await user.clear(field);
    await user.type(field, "api.github.com, *.githubusercontent.com");
    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(update).toHaveBeenCalledWith({ id: "5c1d9e02", change: { hosts: ["api.github.com", "*.githubusercontent.com"] } }));
  });

  it("asks nothing while the flag is off, and says how to turn it on", async () => {
    spy("features_list", () => {
      const view = original.features_list({}) as FeaturesView;
      return { ...view, features: view.features.map((f) => (f.id === "mcp-gateway" ? { ...f, on: false, active: false } : f)) };
    });
    const server = spy("gateway_server");
    await renderServer("/ai/mcp/5c1d9e02");
    expect(await screen.findByText("The MCP gateway is off", {}, { timeout: 10_000 })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Turn On in Labs" })).toBeTruthy();
    expect(server).not.toHaveBeenCalled();
  });

  it("shows which server's tool an agent wants, and exactly what it will be sent", async () => {
    const prompt: McpPrompt = {
      id: 41,
      client: "Visual Studio Code",
      tool: "github.create_issue",
      title: "Run create_issue on GitHub?",
      detail: "GitHub (github.com/github) gets the arguments below and does what its tool does. It runs in its sandbox on Docker Engine.",
      destructive: false,
      engine: "docker",
      expiresMs: Date.now() + 600_000,
      server: { name: "github", title: "GitHub", publisher: "github.com/github", arguments: '{\n  "title": "Checkout fails when the cart is empty"\n}', local: true },
    };
    spy("mcp_prompts", () => [prompt]);
    const { McpConfirm } = await import("../components/McpConfirm");
    await renderAt("/ai", <McpConfirm />);
    const dialog = await screen.findByRole("alertdialog", {}, { timeout: 10_000 });
    expect(within(dialog).getByText("github.create_issue")).toBeTruthy();
    expect(within(dialog).getByText(/from GitHub, published by/)).toBeTruthy();
    expect(within(dialog).getByLabelText("Arguments it will be sent").textContent).toContain("Checkout fails when the cart is empty");
    expect(within(dialog).getByText(/Set github.create_issue to Allow or Off on the server's page/)).toBeTruthy();
  });
});
