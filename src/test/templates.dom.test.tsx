// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, useLocation } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers, type Handler } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import { ActivityProvider } from "../lib/activity";
import type { EngineErrorPayload } from "../lib/api";
import { EngineProvider, useEngine } from "../lib/engine";
import { PreferencesProvider } from "../lib/preferences";
import { flightStore, type Catalog, type Launch, type LaunchEvent, type LaunchRequest } from "../lib/templates";
import { TemplatesPage } from "../pages/Templates";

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
  flightStore.clearFinished();
});

function answer(command: string, handler: Handler) {
  const spy = vi.fn(handler);
  handlers[command] = spy;
  return spy;
}

function Connected() {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <TemplatesPage /> : null;
}

/** The page's query string as the router has it now. */
let search = new URLSearchParams();
function UrlProbe() {
  search = new URLSearchParams(useLocation().search);
  return null;
}

async function renderTemplates(route = "/templates", ready: { name: string | RegExp } = { name: "Databases" }) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={[route]}>
          <UrlProbe />
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <main id="main">
                <Connected />
              </main>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>,
  );
  // `hidden`: a dialog a link opened hides the page behind it from the accessibility tree.
  await screen.findByRole("list", { name: ready.name, hidden: true }, { timeout: 10_000 });
}

const row = (name: string) => screen.getAllByRole("listitem").find((li) => li.querySelector(".tpl-row-title")?.firstChild?.textContent === name)!;
const dialog = () => screen.getByRole("dialog");

/** A launch that reports each step at once, for tests that aren't about timing. */
function quickLaunch(result: (request: LaunchRequest) => Launch | EngineErrorPayload) {
  return (a: Record<string, unknown>) => {
    const request = a.request as LaunchRequest;
    const ch = a.onEvent as { id: number };
    const send = (message: LaunchEvent, index: number) => (window as unknown as { __TAURI_INTERNALS__: { runCallback: (id: number, data: unknown) => void } }).__TAURI_INTERNALS__.runCallback(ch.id, { index, message });
    send({ kind: "steps", steps: [{ id: "start", title: `Start ${request.name}` }] }, 0);
    send({ kind: "step", id: "start", status: "running", summary: null, elapsedMs: null }, 1);
    const out = result(request);
    if ("code" in out) {
      send({ kind: "step", id: "start", status: "failed", summary: null, elapsedMs: 40 }, 2);
      return Promise.reject(out);
    }
    send({ kind: "step", id: "start", status: "done", summary: null, elapsedMs: 40 }, 2);
    return Promise.resolve(out);
  };
}

describe("the Templates page", () => {
  it("lists templates by category, with where each runs", async () => {
    await renderTemplates();
    expect(screen.getByRole("heading", { level: 1, name: "Templates" })).toBeTruthy();
    for (const category of ["Databases", "Messaging", "Services", "Cloud emulators", "Observability", "Stacks"]) expect(screen.getByRole("list", { name: category })).toBeTruthy();
    const postgres = within(row("PostgreSQL"));
    expect(postgres.getByText("Relational database")).toBeTruthy();
    expect(postgres.getByText("postgres:18.7-alpine")).toBeTruthy();
    expect(postgres.getByText("Runs on WSL Containers")).toBeTruthy();
    expect(postgres.getByText(/x64 and Arm/)).toBeTruthy();
    expect(within(row("PostgreSQL with pgAdmin")).getByText("App")).toBeTruthy();
    // The filter narrows the list and keeps the URL's ?q in step.
    await userEvent.type(screen.getByRole("searchbox", { name: "Filter templates" }), "emulator");
    await waitFor(() => expect(screen.queryByRole("list", { name: "Databases" })).toBeNull());
    expect(screen.getByRole("list", { name: "Cloud emulators" })).toBeTruthy();
  });

  it("launches PostgreSQL with a free name and port, then shows its connection string, masked until asked", async () => {
    const launch = answer("templates_launch", original.templates_launch);
    await renderTemplates();
    const user = userEvent.setup();
    await user.click(within(row("PostgreSQL")).getByRole("button", { name: "Launch PostgreSQL…" }));
    const name = await screen.findByRole("textbox", { name: "Name" });
    expect((name as HTMLInputElement).value).toBe("postgres");
    expect((screen.getByRole("textbox", { name: "PostgreSQL port on this computer" }) as HTMLInputElement).value).toBe("5432");
    expect(within(dialog()).getByText("Only this computer can connect, on 127.0.0.1.")).toBeTruthy();
    expect(within(dialog()).getByText(/Downloads about/)).toBeTruthy();
    await user.click(within(dialog()).getByRole("button", { name: "Launch" }));
    expect(launch).toHaveBeenCalledTimes(1);
    expect(launch.mock.calls[0][0].request).toEqual({ template: "postgres", name: "postgres", ports: { postgres: 5432 }, keepData: true, expose: false, acceptLicenses: false, inputs: {} });
    await screen.findByRole("list", { name: "Steps launching postgres" });
    await screen.findByText("postgres is ready", undefined, { timeout: 10_000 });
    const url = within(dialog()).getByText(/^postgresql:\/\//);
    expect(url.textContent).toBe("postgresql://postgres:••••••••@localhost:5432/app");
    await user.click(within(dialog()).getByRole("button", { name: "Show Passwords" }));
    await waitFor(() => expect(url.textContent).toMatch(/^postgresql:\/\/postgres:[A-Za-z0-9]{24}@localhost:5432\/app$/));
    await user.click(within(dialog()).getByRole("button", { name: "Copy the URL connection string" }));
    await waitFor(async () => expect(await navigator.clipboard.readText()).toBe(url.textContent));
    await user.click(within(dialog()).getByRole("button", { name: "Done" }));
    // It's listed as launched, and the next PostgreSQL gets its own name and port.
    await screen.findByRole("list", { name: "Launched from templates" });
    await user.click(within(row("PostgreSQL")).getByRole("button", { name: "Launch PostgreSQL…" }));
    await waitFor(() => expect((screen.getByRole("textbox", { name: "Name" }) as HTMLInputElement).value).toBe("postgres-2"));
    expect((screen.getByRole("textbox", { name: "PostgreSQL port on this computer" }) as HTMLInputElement).value).toBe("5433");
    expect(within(dialog()).getByText(/5432 is in use/)).toBeTruthy();
  }, 30_000);

  it("keeps Launch off until SQL Server's license is accepted, and sends that it was", async () => {
    const launch = answer(
      "templates_launch",
      quickLaunch((r) => ({
        id: "f00d",
        template: r.template,
        templateName: "SQL Server",
        icon: "server",
        name: r.name,
        engine: "wslc",
        kind: "container",
        containerId: null,
        bind: "127.0.0.1",
        ports: [],
        volumes: [],
        values: [],
        connections: [],
        open: null,
        auth: true,
        createdMs: Date.now(),
        ready: true,
      })),
    );
    await renderTemplates();
    const user = userEvent.setup();
    await user.click(within(row("SQL Server")).getByRole("button", { name: "Launch SQL Server…" }));
    await screen.findByRole("textbox", { name: "Name" });
    const go = within(dialog()).getByRole("button", { name: "Launch" });
    expect((go as HTMLButtonElement).disabled).toBe(true);
    expect(within(dialog()).getByRole("link", { name: "the SQL Server 2025 Developer license" })).toBeTruthy();
    expect(within(dialog()).getByText(/at least 2 GB of memory/)).toBeTruthy();
    await user.click(within(dialog()).getByRole("checkbox", { name: /I accept the SQL Server 2025 Developer license/ }));
    expect((go as HTMLButtonElement).disabled).toBe(false);
    await user.click(go);
    expect(launch.mock.calls[0][0].request).toMatchObject({ template: "sqlserver", acceptLicenses: true });
  });

  it("starts on what runs here when something can't, and says why once the filter is off", async () => {
    answer("templates_catalog", (a) => {
      const real = original.templates_catalog(a) as Catalog;
      return {
        ...real,
        arch: "arm64",
        templates: real.templates.map((t) => (t.id === "sqlserver" ? { ...t, support: "unsupported", reason: "SQL Server runs on x64 only, and this computer is Arm." } : t)),
      };
    });
    await renderTemplates();
    const user = userEvent.setup();
    expect(row("SQL Server")).toBeUndefined();
    expect(screen.getByRole("button", { name: "Filters, 1 on" })).toBeTruthy();
    const on = screen.getByRole("list", { name: "Filters that are on" });
    await user.click(within(on).getByRole("button", { name: "Remove filter: Runs on This Computer" }));
    await waitFor(() => expect(row("SQL Server")).toBeTruthy());
    // The last chip took Clear Filters with it, so focus goes back to the filter box.
    expect(document.activeElement).toBe(screen.getByRole("searchbox", { name: "Filter templates" }));
    expect(search.get("has")).toBe("");
    const sql = within(row("SQL Server"));
    expect(sql.getByText("SQL Server runs on x64 only, and this computer is Arm.")).toBeTruthy();
    expect(sql.getByText("Can't run here")).toBeTruthy();
    expect(sql.getByText("x64 only")).toBeTruthy();
    expect((sql.getByRole("button", { name: "Launch SQL Server…" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("won't take a name or volume that's already here, and warns before opening ports to the network", async () => {
    answer("templates_plan", (a) => ({ ...(original.templates_plan(a) as object), taken: ["postgres", "shop-db-1"], takenVolumes: ["postgres-2-data"] }));
    const launch = answer("templates_launch", original.templates_launch);
    await renderTemplates();
    const user = userEvent.setup();
    await user.click(within(row("Mailpit")).getByRole("button", { name: "Launch Mailpit…" }));
    await screen.findByRole("textbox", { name: "Name" });
    await user.click(within(dialog()).getByRole("switch", { name: "Reachable from other devices" }));
    expect(within(dialog()).getByText("Anyone on your network can reach its ports, and Mailpit doesn't ask for a password.")).toBeTruthy();
    await user.click(within(dialog()).getByRole("button", { name: "Cancel" }));

    await user.click(within(row("PostgreSQL")).getByRole("button", { name: "Launch PostgreSQL…" }));
    const name = await screen.findByRole("textbox", { name: "Name" });
    await user.clear(name);
    await user.type(name, "shop-db-1");
    expect(within(dialog()).getByText("shop-db-1 is already a container or app here. Choose another name.")).toBeTruthy();
    await user.clear(name);
    await user.type(name, "postgres-2");
    await user.click(within(dialog()).getByRole("button", { name: "Launch" }));
    expect(within(dialog()).getByText(/A volume named postgres-2-data is already here/)).toBeTruthy();
    expect(launch).not.toHaveBeenCalled();
    await user.clear(name);
    await user.type(name, "orders-db");
    const port = screen.getByRole("textbox", { name: "PostgreSQL port on this computer" });
    await user.clear(port);
    await user.type(port, "80");
    expect(within(dialog()).getByText("Use a port from 1024 to 65535.")).toBeTruthy();
  });

  it("asks for LocalStack's auth token and passes it on", async () => {
    const launch = answer(
      "templates_launch",
      quickLaunch(() => ({ code: "command", message: "localstack stopped before it was ready (exit code 1).", detail: "License activation failed" })),
    );
    await renderTemplates();
    const user = userEvent.setup();
    await user.click(within(row("LocalStack")).getByRole("button", { name: "Launch LocalStack…" }));
    await screen.findByRole("textbox", { name: "Name" });
    expect(within(dialog()).getByRole("link", { name: "Get one" })).toBeTruthy();
    await user.click(within(dialog()).getByRole("button", { name: "Launch" }));
    expect(within(dialog()).getByText("Enter the auth token.")).toBeTruthy();
    expect(launch).not.toHaveBeenCalled();
    await user.type(within(dialog()).getByLabelText("Auth token"), "ls-AbCd1234");
    await user.click(within(dialog()).getByRole("button", { name: "Launch" }));
    expect(launch.mock.calls[0][0].request).toMatchObject({ template: "localstack", inputs: { token: "ls-AbCd1234" } });
    // A failure says what happened and what Quayside put back; Try Again keeps what was typed.
    await within(dialog()).findByText("localstack stopped before it was ready (exit code 1).");
    expect(within(dialog()).getByText("License activation failed")).toBeTruthy();
    expect(within(dialog()).getByText(/Quayside removed what it had made for localstack/)).toBeTruthy();
    await user.click(within(dialog()).getByRole("button", { name: "Try Again" }));
    await waitFor(() => expect((within(dialog()).getByLabelText("Auth token") as HTMLInputElement).value).toBe("ls-AbCd1234"));
  });

  it("opens a template's Launch dialog from a link, or a launch's connection when one has that name", async () => {
    await renderTemplates("/templates?launch=sqlserver");
    expect(await screen.findByRole("heading", { name: "Launch SQL Server" })).toBeTruthy();
    cleanup();
    await renderTemplates("/templates?template=valkey");
    expect(await screen.findByRole("heading", { name: "Launch Valkey" })).toBeTruthy();
  }, 30_000);

  it("removes a launch with its data when asked", async () => {
    await renderTemplates();
    const user = userEvent.setup();
    // Launch one through the demo, so there's something to remove.
    await user.click(within(row("Valkey")).getByRole("button", { name: "Launch Valkey…" }));
    await user.click(await within(dialog()).findByRole("button", { name: "Launch" }));
    await screen.findByText("valkey is ready", undefined, { timeout: 10_000 });
    await user.click(within(dialog()).getByRole("button", { name: "Done" }));
    cleanup();
    // A link to it opens its connection.
    await renderTemplates("/templates?launch=valkey");
    const launched = await screen.findByRole("list", { name: "Launched from templates" });
    expect(await within(launched).findByRole("heading", { name: "Connect to valkey" })).toBeTruthy();
    expect(within(launched).getByText("redis://:••••••••@localhost:6379")).toBeTruthy();
    const remove = answer("templates_remove", original.templates_remove);
    await user.click(within(launched).getByRole("button", { name: "More actions for valkey" }));
    await user.click(await screen.findByRole("menuitem", { name: "Remove…" }));
    const confirm = await screen.findByRole("alertdialog");
    expect(within(confirm).getByText(/forgets its passwords/)).toBeTruthy();
    await user.click(within(confirm).getByRole("checkbox", { name: /Also delete its data in valkey-data/ }));
    await user.click(within(confirm).getByRole("button", { name: "Remove with Data" }));
    await waitFor(() => expect(remove).toHaveBeenCalledWith(expect.objectContaining({ deleteData: true })));
    await waitFor(() => expect(within(launched).queryByText("valkey")).toBeNull(), { timeout: 5_000 });
  }, 30_000);
});

/** The template names a list shows, in its order. */
const titles = (list: HTMLElement) => within(list).getAllByRole("listitem").map((li) => li.querySelector(".tpl-row-title")?.firstChild?.textContent);
const names = (menu: HTMLElement, role: "menuitemradio" | "menuitemcheckbox") => within(menu).getAllByRole(role).map((item) => item.getAttribute("aria-label"));

async function openMenu(user: ReturnType<typeof userEvent.setup>, button: string) {
  await user.click(screen.getByRole("button", { name: button }));
  // React Aria names a menu after the button that opened it.
  return screen.findByRole("menu", { name: button });
}

describe("the Templates page's filters", () => {
  it("narrows to apps with a web page that need no license, with counts that follow the other filters", async () => {
    await renderTemplates();
    const user = userEvent.setup();
    await user.click(screen.getByRole("radio", { name: "Apps" }));
    await waitFor(() => expect(screen.queryByRole("list", { name: "Databases" })).toBeNull());
    expect(titles(screen.getByRole("list", { name: "Cloud emulators" }))).toEqual(["Azure Service Bus emulator", "Azure Event Hubs emulator"]);
    expect(titles(screen.getByRole("list", { name: "Stacks" }))).toEqual(["PostgreSQL with pgAdmin", "Kafka with a UI"]);

    let menu = await openMenu(user, "Filters");
    expect(names(menu, "menuitemcheckbox")).toEqual([
      "Runs on This Computer, 4 templates",
      "Has a Web Page, 2 templates",
      "No Sign-In, 3 templates",
      "No License to Accept, 2 templates",
      "Launched, 0 templates",
    ]);
    // The menu stays open to pick another, and its counts follow each pick.
    await user.click(within(menu).getByRole("menuitemcheckbox", { name: /^Has a Web Page/ }));
    await within(menu).findByRole("menuitemcheckbox", { name: "No Sign-In, 1 template" });
    await user.click(within(menu).getByRole("menuitemcheckbox", { name: /^No License to Accept/ }));
    await waitFor(() => expect(within(menu).getByRole("menuitemcheckbox", { name: /^No License to Accept/ }).getAttribute("aria-checked")).toBe("true"));
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    expect(screen.getByRole("button", { name: "Filters, 2 on" })).toBeTruthy();
    expect(screen.queryByRole("list", { name: "Cloud emulators" })).toBeNull();
    expect(titles(screen.getByRole("list", { name: "Stacks" }))).toEqual(["PostgreSQL with pgAdmin", "Kafka with a UI"]);
    const on = screen.getByRole("list", { name: "Filters that are on" });
    expect(within(on).getAllByRole("listitem").map((li) => li.textContent)).toEqual(["Apps", "Has a Web Page", "No License to Accept"]);
    expect(Object.fromEntries(search)).toEqual({ kind: "stack", has: "web,no-license" });

    // A category that would show nothing says 0 and can still be picked.
    menu = await openMenu(user, "Category: All Categories");
    expect(names(menu, "menuitemradio")).toEqual([
      "All Categories, 2 templates",
      "Databases, 0 templates",
      "Messaging, 0 templates",
      "Services, 0 templates",
      "Cloud emulators, 0 templates",
      "Observability, 0 templates",
      "Stacks, 2 templates",
    ]);
    await user.click(within(menu).getByRole("menuitemradio", { name: "Databases, 0 templates" }));
    const fact = await screen.findByText("No templates match these filters: Apps, Databases, Has a Web Page, No License to Accept.", undefined, { timeout: 10_000 });
    expect(Object.fromEntries(search)).toEqual({ kind: "stack", category: "databases", has: "web,no-license" });
    expect(screen.getByRole("button", { name: "Category: Databases" })).toBeTruthy();
    await user.click(within(fact.closest(".no-results") as HTMLElement).getByRole("button", { name: "Clear Filters" }));
    await screen.findByRole("list", { name: "Databases" });
    expect(screen.queryByRole("list", { name: "Filters that are on" })).toBeNull();
    expect(search.toString()).toBe("");
    expect(document.activeElement).toBe(screen.getByRole("searchbox", { name: "Filter templates" }));
  }, 30_000);

  it("reads its filters from the URL, and sorts by size or name as one list without sections", async () => {
    await renderTemplates("/templates?kind=stack&has=web,no-license&sort=size", { name: "Templates by download size, smallest first" });
    const user = userEvent.setup();
    const bySize = screen.getByRole("list", { name: "Templates by download size, smallest first" });
    expect(titles(bySize)).toEqual(["PostgreSQL with pgAdmin", "Kafka with a UI"]);
    expect(screen.queryByRole("heading", { name: "Stacks" })).toBeNull();
    // Without its section, a row says its category.
    expect(within(row("Kafka with a UI")).getByText("Stacks · Event streaming with a web UI")).toBeTruthy();
    expect(screen.getByRole("radio", { name: "Apps" }).getAttribute("aria-checked")).toBe("true");
    expect(screen.getByRole("button", { name: "Filters, 2 on" })).toBeTruthy();

    let menu = await openMenu(user, "Sort: By Download Size");
    await user.click(within(menu).getByRole("menuitemradio", { name: "By Name" }));
    expect(titles(await screen.findByRole("list", { name: "Templates by name" }))).toEqual(["Kafka with a UI", "PostgreSQL with pgAdmin"]);
    expect(search.get("sort")).toBe("name");
    menu = await openMenu(user, "Sort: By Name");
    await user.click(within(menu).getByRole("menuitemradio", { name: "By Category" }));
    expect(titles(await screen.findByRole("list", { name: "Stacks" }))).toEqual(["PostgreSQL with pgAdmin", "Kafka with a UI"]);
    expect(search.get("sort")).toBeNull();

    // Removing a chip names it, and moves focus to the next chip.
    const on = screen.getByRole("list", { name: "Filters that are on" });
    await user.click(within(on).getByRole("button", { name: "Remove filter: Apps" }));
    await waitFor(() => expect(document.activeElement).toBe(within(on).getByRole("button", { name: "Remove filter: Has a Web Page" })));
    expect(Object.fromEntries(search)).toEqual({ has: "web,no-license" });
    expect(screen.getByRole("list", { name: "Observability" })).toBeTruthy();
  }, 30_000);

  it("combines the filters with the text, and says which are on when nothing matches", async () => {
    await renderTemplates();
    const user = userEvent.setup();
    await user.type(screen.getByRole("searchbox", { name: "Filter templates" }), "postgres");
    await waitFor(() => expect(screen.queryByRole("list", { name: "Messaging" })).toBeNull());
    const menu = await openMenu(user, "Category: All Categories");
    expect(within(menu).getByRole("menuitemradio", { name: "Databases, 1 template" })).toBeTruthy();
    expect(within(menu).getByRole("menuitemradio", { name: "Stacks, 1 template" })).toBeTruthy();
    expect(within(menu).getByRole("menuitemradio", { name: "Messaging, 0 templates" })).toBeTruthy();
    await user.keyboard("{Escape}");
    await user.click(screen.getByRole("radio", { name: "Containers" }));
    await waitFor(() => expect(screen.queryByRole("list", { name: "Stacks" })).toBeNull());
    expect(titles(screen.getByRole("list", { name: "Databases" }))).toEqual(["PostgreSQL"]);
    const filters = await openMenu(user, "Filters");
    await user.click(within(filters).getByRole("menuitemcheckbox", { name: "No Sign-In, 0 templates" }));
    await user.keyboard("{Escape}");
    const fact = await screen.findByText(/with these filters on: Containers, No Sign-In\.$/, undefined, { timeout: 10_000 });
    expect(fact.textContent).toBe("No templates match “postgres” with these filters on: Containers, No Sign-In.");
    // From an empty result, Clear Filters takes the text away too.
    await user.click(within(fact.closest(".no-results") as HTMLElement).getByRole("button", { name: "Clear Filters" }));
    await screen.findByRole("list", { name: "Messaging" });
    expect((screen.getByRole("searchbox", { name: "Filter templates" }) as HTMLInputElement).value).toBe("");
    expect(search.toString()).toBe("");
  }, 30_000);

  it("narrows to the templates launched on this engine", async () => {
    const launched: Launch = {
      id: "beef",
      template: "valkey",
      templateName: "Valkey",
      icon: "database",
      name: "valkey",
      engine: "wslc",
      kind: "container",
      containerId: null,
      bind: "127.0.0.1",
      ports: [],
      volumes: [],
      values: [],
      connections: [],
      open: null,
      auth: true,
      createdMs: Date.now(),
    };
    answer("templates_launches", () => [launched, { ...launched, id: "f00d", name: "valkey-2" }]);
    await renderTemplates("/templates?has=launched");
    expect(titles(screen.getByRole("list", { name: "Databases" }))).toEqual(["Valkey"]);
    expect(screen.queryByRole("list", { name: "Messaging" })).toBeNull();
    expect(within(row("Valkey")).getByText("2 launched")).toBeTruthy();
    const user = userEvent.setup();
    const menu = await openMenu(user, "Filters, 1 on");
    expect(within(menu).getByRole("menuitemcheckbox", { name: "Launched, 1 template" }).getAttribute("aria-checked")).toBe("true");
  }, 30_000);
});

/** A launch that finishes at once, for tests about the request it's sent. The demo's own takes seconds,
 * and its timers would outlive the test file's window. */
const postgresLaunched = quickLaunch((r) => ({ id: "f00d", template: r.template, templateName: "PostgreSQL", icon: "database", name: r.name, engine: "wslc", kind: "container", containerId: null, bind: "127.0.0.1", ports: [], volumes: [], values: [], connections: [], open: null, auth: true, createdMs: Date.now(), ready: true }));

describe("newer versions of the templates' images", () => {
  const PREFS = "quayside.preferences.v1";
  afterEach(() => localStorage.removeItem(PREFS));
  const found = { checkedMs: Date.now(), templates: [{ template: "postgres", current: "18.7-alpine", newer: "19.0-alpine", image: "postgres:19.0-alpine", major: true }], failed: [] };

  it("reads no registry until asked when automatic checks are off, then marks the card and launches the newer tag", async () => {
    localStorage.setItem(PREFS, JSON.stringify({ imageUpdateChecks: "off" }));
    const check = answer("templates_newer_tags", () => found);
    const launch = answer("templates_launch", postgresLaunched);
    await renderTemplates();
    const user = userEvent.setup();
    expect(check).not.toHaveBeenCalled();
    expect(within(row("PostgreSQL")).queryByText(/available/)).toBeNull();
    await user.click(screen.getByRole("button", { name: "Check for Newer Versions" }));
    expect(check).toHaveBeenCalledWith(expect.objectContaining({ force: true }));
    expect(await within(row("PostgreSQL")).findByText("19.0-alpine available")).toBeTruthy();
    expect(await screen.findByText("1 template has a newer version.")).toBeTruthy();

    await user.click(within(row("PostgreSQL")).getByRole("button", { name: "Launch PostgreSQL…" }));
    await screen.findByRole("textbox", { name: "Name" });
    const tested = within(dialog()).getByRole("radio", { name: /^18\.7-alpine/ }) as HTMLInputElement;
    expect(tested.checked).toBe(true);
    expect(within(dialog()).queryByText(/A new major version can change/)).toBeTruthy();
    await user.click(within(dialog()).getByRole("radio", { name: /^19\.0-alpine/ }));
    expect(within(dialog()).getByText("postgres:19.0-alpine")).toBeTruthy();
    await user.click(within(dialog()).getByRole("button", { name: "Launch" }));
    expect(launch.mock.calls[0][0].request).toMatchObject({ template: "postgres", tag: "19.0-alpine" });
  }, 30_000);

  it("launches the tested tag unless the newer one is picked", async () => {
    answer("templates_newer_tags", () => found);
    const launch = answer("templates_launch", postgresLaunched);
    await renderTemplates();
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Check for Newer Versions" }));
    await within(row("PostgreSQL")).findByText("19.0-alpine available");
    await user.click(within(row("PostgreSQL")).getByRole("button", { name: "Launch PostgreSQL…" }));
    await screen.findByRole("textbox", { name: "Name" });
    await user.click(within(dialog()).getByRole("button", { name: "Launch" }));
    expect(launch.mock.calls[0][0].request).not.toHaveProperty("tag");
  }, 30_000);

  it("checks on its own as the page opens when automatic checks are on", async () => {
    localStorage.setItem(PREFS, JSON.stringify({ imageUpdateChecks: "weekly" }));
    const check = answer("templates_newer_tags", () => found);
    await renderTemplates();
    expect(await within(row("PostgreSQL")).findByText("19.0-alpine available")).toBeTruthy();
    expect(check).toHaveBeenCalledTimes(1);
    expect(check).toHaveBeenCalledWith(expect.objectContaining({ force: false }));
  }, 30_000);

  it("says when no registry could be reached", async () => {
    answer("templates_newer_tags", () => {
      const catalog = original.templates_catalog({ engine: "wslc" }) as Catalog;
      return { checkedMs: Date.now(), templates: [], failed: catalog.templates.filter((t) => t.kind === "container").map((t) => t.id) };
    });
    await renderTemplates();
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Check for Newer Versions" }));
    expect(await screen.findByText("Quayside couldn't reach the registries. Check this computer's connection, then try again.")).toBeTruthy();
    expect(screen.queryByText(/ available$/)).toBeNull();
  }, 30_000);
});
