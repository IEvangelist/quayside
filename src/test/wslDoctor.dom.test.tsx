// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter, useLocation } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers, type Handler } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import WslDoctor from "../components/WslDoctor";
import { ActivityProvider, toastQueue } from "../lib/activity";
import { EngineProvider, useEngine } from "../lib/engine";
import { PreferencesProvider } from "../lib/preferences";
import { UiProvider } from "../lib/ui";
import { UpdatesProvider } from "../lib/updates";
import type { WslBreakdown } from "../lib/wsldoctor";
import { SCHEDULE_KEY } from "../lib/wsldoctor";
import { SettingsPage } from "../pages/Settings";

// The Windows app, where the WSL sections show; `platform` is read once, as its module loads.
vi.hoisted(() => {
  document.documentElement.dataset.platform = "windows";
});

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
  Element.prototype.scrollTo = () => {};
  installMocks();
});

const original = { ...handlers };
afterEach(() => {
  cleanup();
  Object.assign(handlers, original);
  for (const t of toastQueue.visibleToasts) toastQueue.close(t.key);
  localStorage.removeItem(SCHEDULE_KEY);
});

/** Replaces a command's demo answer for one test, keeping the calls for assertions. */
function answer(command: string, handler: Handler) {
  const spy = vi.fn(handler);
  handlers[command] = spy;
  return spy;
}

const toasts = () => toastQueue.visibleToasts.map((t) => `${t.content.title}${t.content.description ? `: ${t.content.description}` : ""}`);

function Ready({ children }: { children: ReactNode }) {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <>{children}</> : null;
}

async function renderDoctor(at = "/storage", wait: RegExp = /used inside · about 13\.5 GB to free/) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={[at]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <UpdatesProvider>
                <UiProvider>
                  <main id="main">
                    <Ready>
                      <WslDoctor />
                    </Ready>
                  </main>
                </UiProvider>
              </UpdatesProvider>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>,
  );
  await screen.findByText(wait, undefined, { timeout: 10_000 });
}

const disks = () => screen.getByRole("list", { name: "WSL disks" });
/** The row whose title and kind match: "WSL Containers", "Session disk". */
function row(title: string, kind: string) {
  const li = within(disks())
    .getAllByRole("listitem")
    .find((l) => l.querySelector(".storage-row-title")?.textContent === title && l.textContent?.includes(kind));
  if (!li) throw new Error(`no row for ${title}, ${kind}`);
  return within(li);
}

describe("Storage > WSL disks", () => {
  it("lists every WSL disk with what it takes on the drive, holds and could free", async () => {
    await renderDoctor();
    const region = screen.getByRole("region", { name: "WSL disks" });
    expect(region.textContent).toContain("72.5 GB on the drive · about 17.6 GB to free");
    expect(within(disks()).getAllByRole("listitem").map((li) => li.querySelector(".storage-row-title")?.textContent)).toEqual([
      "WSL Containers",
      "Alpine",
      "Debian",
      "Podman",
      "Kubernetes",
      "Docker Engine",
      "Docker Engine",
    ]);
    expect(row("WSL Containers", "Session disk").getByText("18.6 GB")).toBeTruthy();
    expect(row("Debian", "Distro disk").getByText("Start it to see what's used inside")).toBeTruthy();
    expect(row("Podman", "System disk").getByText("2.1 GB used inside when last read, 2 hours ago · about 1.8 GB to free")).toBeTruthy();
    expect(row("Docker Engine", "Data disk").getByText("28.7 GB used inside · little to free")).toBeTruthy();
    // Your own distros are read-only: no Compact, the steps to run instead.
    expect(row("Alpine", "Distro disk").queryByRole("button", { name: "Compact…" })).toBeNull();
    expect(row("Alpine", "Distro disk").getByRole("button", { name: "Shrink It Yourself" })).toBeTruthy();
    expect(within(disks()).getAllByRole("button", { name: "Make Sparse…" })).toHaveLength(3);
  }, 30_000);

  it("shows the sizes on the drive at once, then what's used inside as it's read", async () => {
    let open: () => void = () => {};
    const gate = new Promise<void>((resolve) => (open = resolve));
    // A first look: nothing read inside yet, and the look inside held back until the gate opens.
    answer("wsl_breakdown", async (args) => {
      const b = (await original.wsl_breakdown(args)) as WslBreakdown;
      if (args.inside) return gate.then(() => b);
      return { ...b, running: [], disks: b.disks.map((d) => ({ ...d, usedBytes: null, usedAtMs: null, reclaimableBytes: null })) };
    });
    await renderDoctor("/storage", /18\.6 GB/);
    expect(screen.getByText("Reading what's used inside the running distros…").getAttribute("role")).toBe("status");
    expect(row("WSL Containers", "Session disk").getByText("Reading what's used inside…")).toBeTruthy();
    // Until the look inside says what runs, no stopped-distro advice shows.
    expect(screen.queryByText("Start it to see what's used inside")).toBeNull();
    open();
    await screen.findByText("4.6 GB used inside · about 13.5 GB to free", undefined, { timeout: 10_000 });
    expect(screen.queryByText("Reading what's used inside the running distros…")).toBeNull();
    expect(screen.getByText("Start it to see what's used inside")).toBeTruthy();
  }, 30_000);

  it("previews Make Sparse with every distro WSL's shutdown stops, and runs nothing on Cancel", async () => {
    const sparse = answer("wsl_sparse", original.wsl_sparse);
    await renderDoctor();
    const user = userEvent.setup({ delay: null });
    await user.click(row("Docker Engine", "System disk").getByRole("button", { name: "Make Sparse…" }));
    const dialog = await screen.findByRole("dialog", { name: "Make Docker Engine's system disk sparse?" });
    await within(dialog).findByText(
      "Gives space back on its own from now on. Docker Engine stops, and WSL shuts down while it runs, so quayside-k3s and Alpine stop too.",
      undefined,
      { timeout: 5_000 },
    );
    expect(within(dialog).getByText("Quayside starts quayside-k3s again after. Alpine stays stopped until you start it.")).toBeTruthy();
    const steps = within(dialog).getByRole("list", { name: "What will change" });
    expect(within(steps).getAllByRole("listitem").map((li) => li.querySelector(".engine-change-what")?.textContent)).toEqual([
      "Stop Docker Engine in Ubuntu-24.04",
      "Stop Ubuntu-24.04",
      "Shut WSL down",
      "Make the disk sparse",
      "Start Docker Engine in Ubuntu-24.04",
      "Start Kubernetes",
    ]);
    expect(within(steps).getByText("wsl --manage Ubuntu-24.04 --set-sparse true")).toBeTruthy();
    expect(within(dialog).getByText(/WSL calls sparse disks experimental/)).toBeTruthy();
    expect(document.activeElement).toBe(within(dialog).getByRole("button", { name: "Cancel" }));
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(sparse).not.toHaveBeenCalled();
  }, 30_000);

  it("gives the steps to shrink a disk Quayside leaves alone, without running any", async () => {
    await renderDoctor();
    const user = userEvent.setup({ delay: null });
    const debian = row("Debian", "Distro disk");
    const toggle = debian.getByRole("button", { name: "Shrink It Yourself" });
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    await user.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    expect(debian.getByText("wsl --manage Debian --set-sparse true")).toBeTruthy();
    expect(debian.getByText("Optimize-VHD -Path 'C:\\Users\\you\\AppData\\Local\\wsl\\{9e2f44}\\ext4.vhdx' -Mode Full")).toBeTruthy();
    expect(debian.getByText(/Quayside never runs these: it's yours\./)).toBeTruthy();
  }, 30_000);

  it("schedules Compact When Idle on the engine in use, and takes it back", async () => {
    const compact = answer("wsl_compact", original.wsl_compact);
    await renderDoctor();
    const user = userEvent.setup({ delay: null });
    await user.click(row("WSL Containers", "Session disk").getByRole("button", { name: "Compact…" }));
    const dialog = await screen.findByRole("dialog", { name: "Compact WSL Containers' session disk?" });
    await user.click(await within(dialog).findByRole("button", { name: "Compact When Idle" }, { timeout: 5_000 }));
    expect(await row("WSL Containers", "Session disk").findByText("Compacts when WSL Containers is next idle")).toBeTruthy();
    expect(JSON.parse(localStorage.getItem(SCHEDULE_KEY) ?? "{}")).toMatchObject({ "wslc:wslc-cli-you": { engine: "wslc", name: "WSL Containers' session disk" } });
    await user.click(row("WSL Containers", "Session disk").getByRole("button", { name: "Don't Compact" }));
    expect(row("WSL Containers", "Session disk").queryByText("Compacts when WSL Containers is next idle")).toBeNull();
    expect(compact).not.toHaveBeenCalled();
  }, 30_000);

  it("opens a disk's preview from an insight's link", async () => {
    await renderDoctor("/storage?wsl=compact&disk=wslc%3Awslc-cli-you");
    const dialog = await screen.findByRole("dialog", { name: "Compact WSL Containers' session disk?" });
    expect(await within(dialog).findByText("Frees about 13.5 GB. WSL Containers stops while it runs.", undefined, { timeout: 5_000 })).toBeTruthy();
  }, 30_000);

  it("says when measuring fails, with Try Again, and when WSL has no disks", async () => {
    answer("wsl_breakdown", () => Promise.reject({ code: "command", message: "WSL didn't answer: wsl.exe --list --running timed out after 10 s.", detail: null }));
    await renderDoctor("/storage", /Couldn't measure WSL's disks/);
    expect(screen.getByText("WSL didn't answer: wsl.exe --list --running timed out after 10 s.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Try Again" })).toBeTruthy();
    cleanup();
    answer("wsl_breakdown", async (args) => ({ ...(await (original.wsl_breakdown(args) as Promise<WslBreakdown>)), disks: [], vms: [] }));
    await renderDoctor("/storage", /WSL keeps no disks on this PC yet/);
    expect(screen.getByText("WSL isn't running, so it holds none of this PC's memory.")).toBeTruthy();
  }, 30_000);
});

describe("Storage > WSL memory", () => {
  it("shows what each VM holds, and Reclaim Now gives the cache back", async () => {
    const reclaim = answer("wsl_reclaim", original.wsl_reclaim);
    await renderDoctor();
    const vms = screen.getByRole("list", { name: "WSL's memory" });
    const wsl = within(within(vms).getAllByRole("listitem")[0]);
    expect(wsl.getByText("4.3 GB of it file cache · up to 12 GB")).toBeTruthy();
    expect(wsl.getByText("7.9 GB")).toBeTruthy();
    const running = within(wsl.getByRole("list", { name: "Running in WSL" }));
    expect(running.getAllByRole("listitem").map((li) => li.textContent)).toEqual(["Ubuntu-24.04 2.2 GB", "quayside-k3s 1.3 GB", "Alpine 41 MB"]);
    const user = userEvent.setup({ delay: null });
    await user.click(wsl.getByRole("button", { name: "Reclaim Now" }));
    expect(reclaim).toHaveBeenCalledWith(expect.objectContaining({ vm: "wsl" }));
    await waitFor(() => expect(toasts()).toContain("WSL gave memory back: It held 7.9 GB and holds 3.8 GB now."), { timeout: 5_000 });
  }, 30_000);

  it("saves .wslconfig only after showing the change, then offers the restart it needs", async () => {
    const save = answer("wsl_config_save", original.wsl_config_save);
    const restart = answer("wsl_restart", original.wsl_restart);
    await renderDoctor();
    const user = userEvent.setup({ delay: null });
    const limit = await screen.findByRole("radiogroup", { name: "Up to" });
    await user.click(within(limit).getByRole("radio", { name: "16 GB" }));
    expect(screen.getByText("Not saved yet")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Review and Save…" }));
    const review = await screen.findByRole("dialog", { name: "Save .wslconfig?" });
    expect(await within(review).findByText("memory=16GB", undefined, { timeout: 5_000 })).toBeTruthy();
    expect(within(review).getByText("memory=12GB")).toBeTruthy();
    expect(within(review).getByText("# Leave room for Visual Studio")).toBeTruthy();
    expect(save).not.toHaveBeenCalled();
    await user.click(within(review).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({ change: { memoryBytes: 16 * 2 ** 30 } })));
    await waitFor(() => expect(toasts()).toContain("Saved .wslconfig: It applies after WSL restarts."));

    await user.click(await screen.findByRole("button", { name: "Restart WSL…" }));
    const confirm = await screen.findByRole("alertdialog", { name: "Restart WSL?" });
    expect(await within(confirm).findByText("WSL shuts down, so Ubuntu-24.04, quayside-k3s and Alpine stop, with everything running in them.", undefined, { timeout: 5_000 })).toBeTruthy();
    expect(within(confirm).getByText("Quayside starts Ubuntu-24.04 and quayside-k3s again after, with the new settings.")).toBeTruthy();
    expect(within(confirm).getByText("Alpine stays stopped until you start it.")).toBeTruthy();
    expect(document.activeElement).toBe(within(confirm).getByRole("button", { name: "Cancel" }));
    await user.click(within(confirm).getByRole("button", { name: "Cancel" }));
    expect(restart).not.toHaveBeenCalled();
  }, 30_000);
});

/** Where the router is, for a test to read after a click. */
function At() {
  const at = useLocation();
  return <output data-testid="at">{at.pathname + at.search}</output>;
}

describe("Settings > WSL memory", () => {
  it("has .wslconfig's memory rows, and links to what WSL holds now", async () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <PreferencesProvider>
        <QueryClientProvider client={client}>
          <MemoryRouter initialEntries={["/settings?section=wsl-memory"]}>
            <At />
            <ActivityProvider>
              <EngineProvider onDisconnect={() => {}}>
                <UpdatesProvider>
                  <UiProvider>
                    <main id="main">
                      <Ready>
                        <SettingsPage />
                      </Ready>
                    </main>
                  </UiProvider>
                </UpdatesProvider>
              </EngineProvider>
            </ActivityProvider>
          </MemoryRouter>
        </QueryClientProvider>
      </PreferencesProvider>,
    );
    await waitFor(() => expect(document.getElementById("settings-wsl-memory")?.textContent).toContain("Give memory back to Windows"), { timeout: 20_000 });
    const section = within(document.getElementById("settings-wsl-memory")!);
    expect(section.getByRole("radiogroup", { name: "Up to" })).toBeTruthy();
    expect(section.getByRole("switch", { name: "Give memory back to Windows" })).toHaveProperty("checked", true);
    expect(section.getByRole("radiogroup", { name: "How WSL gives memory back" })).toBeTruthy();
    await userEvent.setup({ delay: null }).click(section.getByRole("button", { name: "Open Storage" }));
    await waitFor(() => expect(screen.getByTestId("at").textContent).toBe("/storage?wsl=memory"));
  }, 30_000);
});

describe("Compact Now", () => {
  it("says so when Windows' administrator prompt is declined", async () => {
    answer("wsl_compact", () => Promise.reject({ code: "command", message: "Windows didn't get administrator approval, so nothing changed.", detail: null }));
    await renderDoctor();
    const user = userEvent.setup({ delay: null });
    await user.click(row("WSL Containers", "Session disk").getByRole("button", { name: "Compact…" }));
    const dialog = await screen.findByRole("dialog", { name: "Compact WSL Containers' session disk?" });
    await within(dialog).findByText("Frees about 13.5 GB. WSL Containers stops while it runs.", undefined, { timeout: 5_000 });
    await user.click(within(dialog).getByRole("button", { name: "Compact Now" }));
    await waitFor(() => expect(toasts()).toContain("Compact WSL Containers' session disk failed: Windows didn't get administrator approval, so nothing changed."));
  }, 30_000);

  it("runs the plan it showed, then says what it freed", async () => {
    const compact = answer("wsl_compact", original.wsl_compact);
    await renderDoctor();
    const user = userEvent.setup({ delay: null });
    await user.click(row("WSL Containers", "Session disk").getByRole("button", { name: "Compact…" }));
    const dialog = await screen.findByRole("dialog", { name: "Compact WSL Containers' session disk?" });
    expect(await within(dialog).findByText("Needs administrator rights", undefined, { timeout: 5_000 })).toBeTruthy();
    const steps = within(dialog).getByRole("list", { name: "What will change" });
    expect(within(steps).getAllByRole("listitem").map((li) => li.querySelector(".engine-change-what")?.textContent)).toEqual([
      "Ask Windows for administrator approval",
      "Trim /var/lib/docker",
      "Stop WSL Containers' session",
      "Compact storage.vhdx",
      "Start WSL Containers",
    ]);
    expect(compact).not.toHaveBeenCalled();
    await user.click(within(dialog).getByRole("button", { name: "Compact Now" }));
    expect(compact).toHaveBeenCalledWith(expect.objectContaining({ disk: "wslc:wslc-cli-you" }));
    await waitFor(() => expect(toasts()).toContain("Freed 13.4 GB: WSL Containers' session disk takes 5.2 GB on the drive now."), { timeout: 10_000 });
    await waitFor(() => expect(row("WSL Containers", "Session disk").getByText("5.2 GB")).toBeTruthy(), { timeout: 10_000 });
  }, 30_000);
});
