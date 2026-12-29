// @vitest-environment jsdom
/**
 * The Machines page and Settings > Linux machines over the demo's w3-linux-machines world: every
 * kind of machine with what can't be done and why, New Machine's plan before its step timeline,
 * restoring a snapshot, and the page with the flag off or the list failing.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter, Route, Routes } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import type { Handler } from "../../demo/fixtures/plumbing";
import type { MachineReport, MachinesOverview } from "../lib/machines";

let handlers: Record<string, Handler>;
let original: Record<string, Handler>;
let sender: <T>(channel: unknown) => (message: T) => void;

beforeAll(async () => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
  Element.prototype.scrollIntoView = () => {};
  HTMLCanvasElement.prototype.getContext = (() => null) as typeof HTMLCanvasElement.prototype.getContext;
  window.history.replaceState(null, "", "/?flags=linux-machines");
  const { installMocks } = await import("../../demo/fixtures/mock");
  installMocks();
  ({ handlers } = await import("../../demo/fixtures/handlers"));
  ({ sender } = await import("../../demo/fixtures/plumbing"));
  original = { ...handlers };
  await import("../pages/Machines");
}, 60_000);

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

async function show(path: string, children?: ReactNode) {
  const { ActivityProvider } = await import("../lib/activity");
  const { EngineProvider } = await import("../lib/engine");
  const { PreferencesProvider } = await import("../lib/preferences");
  const { UiProvider } = await import("../lib/ui");
  const { UpdatesProvider } = await import("../lib/updates");
  const { MachinesPage, MachineDetailPage } = await import("../pages/Machines");
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={[path]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <UpdatesProvider>
                <UiProvider>
                  {children ?? (
                    <Routes>
                      <Route path="/machines" element={<MachinesPage />} />
                      <Route path="/machines/:provider/:name" element={<MachineDetailPage />} />
                    </Routes>
                  )}
                </UiProvider>
              </UpdatesProvider>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>,
  );
}

const user = () => userEvent.setup({ delay: null });

describe("the Machines page", () => {
  it("lists each kind of machine, says what this computer lacks, and disables what can't be done with the reason", async () => {
    await show("/machines");
    const wsl = await screen.findByRole("grid", { name: /^WSL distros/ });
    const names = within(wsl)
      .getAllByRole("rowheader")
      .map((c) => c.textContent);
    expect(names).toEqual(["Ubuntu-24.04DefaultDocker", "Alpine", "Debian", "quayside-k3sKubernetes"]);
    const k3s = within(wsl).getByRole("row", { name: /quayside-k3s/ });
    const stop = within(k3s).getByRole("button", { name: "Stop quayside-k3s" });
    expect(stop.hasAttribute("disabled")).toBe(true);
    expect(stop.closest(".machine-action-off")?.getAttribute("title")).toMatch(/^Quayside's Kubernetes cluster runs in this distro/);
    expect(within(k3s).getByRole("button", { name: "Open a terminal in quayside-k3s" }).closest(".machine-action-off")).toBeNull();
    expect(within(k3s).getByText("Quayside's Kubernetes cluster")).toBeTruthy();
    expect(screen.getByRole("grid", { name: /^Podman machines/ })).toBeTruthy();
    const elsewhere = screen.getByRole("region", { name: "Not on this computer" });
    expect(within(elsewhere).getByText("Lima runs on macOS and Linux.")).toBeTruthy();
    expect(within(elsewhere).getByText("Apple's container machines run on a Mac with Apple silicon.")).toBeTruthy();
  });

  it("makes a distro: what it will do first, then each step, and a verdict with where to go next", async () => {
    const report = (done: boolean): MachineReport => ({
      action: "create",
      provider: "wsl",
      machine: "alpine-2",
      startedMs: 0,
      steps: [
        { id: "download", title: "Download Alpine 3.25", status: "pass", summary: "Downloaded before", elapsedMs: 3 },
        { id: "verify", title: "Check its SHA-256", status: "pass", summary: "Matches the pinned b1382140c8e6c1b8…", elapsedMs: 40 },
        { id: "import", title: "Import it as alpine-2", status: done ? "pass" : "running", summary: done ? "Imported: 9 MB on the drive" : "", elapsedMs: done ? 2100 : null },
      ],
      transfer: null,
      verdict: done ? { status: "pass", summary: "alpine-2 is ready: Alpine 3.25, starting as dev." } : null,
    });
    const create = answer("machine_create", (a) => {
      const send = sender<MachineReport>(a.onReport);
      send(report(false));
      send(report(true));
      return report(true);
    });
    const u = user();
    await show("/machines");
    await u.click(await screen.findByRole("button", { name: "New Machine…" }));
    const dialog = await screen.findByRole("dialog", { name: "New Linux machine" });
    await u.click(within(dialog).getByRole("radio", { name: /Alpine 3\.25/ }));
    expect((within(dialog).getByRole("textbox", { name: "Name" }) as HTMLInputElement).value).toBe("alpine-2");
    expect((within(dialog).getByRole("textbox", { name: "Your user in it" }) as HTMLInputElement).value).toBe("dev");
    await u.click(within(dialog).getByRole("button", { name: "Review…" }));

    const review = await screen.findByRole("dialog", { name: "Create alpine-2?" });
    const plan = within(review).getByRole("list", { name: "What creating alpine-2 does" });
    expect(within(plan).getAllByRole("listitem").map((li) => li.querySelector(".wsl-plan-title")?.textContent)).toEqual([
      "Download Alpine 3.25",
      "Check its SHA-256",
      "Import it as alpine-2",
      "Make the user dev",
      "Start as dev",
    ]);
    expect(within(review).getByText(/The file is downloaded already, so this starts at once\./)).toBeTruthy();
    expect(create).not.toHaveBeenCalled();
    await u.click(within(review).getByRole("button", { name: "Create Distro" }));

    const run = await screen.findByRole("dialog", { name: "Creating alpine-2" });
    await waitFor(() => expect(within(run).getByText("alpine-2 is ready: Alpine 3.25, starting as dev.")).toBeTruthy());
    expect(create.mock.calls[0][0].request).toEqual({ provider: "wsl", image: "alpine-3.25", name: "alpine-2", user: "dev", location: `C:\\Users\\dev\\AppData\\Roaming\\dev.quayside.app\\machines\\wsl\\alpine-2` });
    const steps = within(run).getByRole("list", { name: "Steps creating alpine-2" });
    expect(within(steps).getAllByRole("listitem")).toHaveLength(3);
    for (const name of ["Open alpine-2", "Open Terminal", "Turn On Docker", "Close"]) expect(within(run).getByRole("button", { name })).toBeTruthy();
  });

  it("names the problem with the name before planning anything", async () => {
    const planned = answer("machine_create_plan", original.machine_create_plan);
    const u = user();
    await show("/machines");
    await u.click(await screen.findByRole("button", { name: "New Machine…" }));
    const dialog = await screen.findByRole("dialog", { name: "New Linux machine" });
    const name = within(dialog).getByRole("textbox", { name: "Name" });
    await u.clear(name);
    await u.type(name, "Debian");
    expect(within(dialog).getByText("There's already a machine called Debian.")).toBeTruthy();
    await u.click(within(dialog).getByRole("button", { name: "Review…" }));
    expect(planned).not.toHaveBeenCalled();
  });

  it("says when the list can't be read, with Try Again", async () => {
    answer("machines_list", () => Promise.reject({ code: "timeout", message: "wsl.exe didn't answer within 10 seconds.", detail: null }));
    await show("/machines");
    expect(await screen.findByText("Couldn't list Linux machines")).toBeTruthy();
    expect(screen.getByText("wsl.exe didn't answer within 10 seconds.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Try Again" })).toBeTruthy();
  });

  it("with the flag off, says what turning it on does and reads nothing", async () => {
    const features = await (original.features_list({}) as Promise<{ features: { id: string; on: boolean; active: boolean }[] }>);
    answer("features_list", () => ({ ...features, features: features.features.map((f) => (f.id === "linux-machines" ? { ...f, on: false, active: false } : f)) }));
    const list = answer("machines_list", original.machines_list);
    await show("/machines");
    expect(await screen.findByText("Linux machines is off")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Turn On in Labs" })).toBeTruthy();
    expect(list).not.toHaveBeenCalled();
  });
});

describe("a machine's page", () => {
  it("restores in place only after saying what it replaces, keeping a snapshot of now unless told not to", async () => {
    const restore = answer("machine_snapshot_restore", (a) => {
      const done: MachineReport = { action: "restore", provider: "wsl", machine: "Ubuntu-24.04", startedMs: 0, steps: [], transfer: null, verdict: { status: "pass", summary: "Ubuntu-24.04 is back as it was in the snapshot." } };
      sender<MachineReport>(a.onReport)(done);
      return done;
    });
    const u = user();
    await show("/machines/wsl/Ubuntu-24.04");
    const rail = await screen.findByRole("list", { name: "Snapshots of Ubuntu-24.04, newest first" });
    expect(within(rail).getAllByRole("listitem")).toHaveLength(3);
    await u.click(within(rail).getAllByRole("button", { name: /^Restore the snapshot from/ })[0]);
    const dialog = await screen.findByRole("dialog", { name: /^Restore Ubuntu-24\.04 from/ });
    expect(within(dialog).getByText("“Before upgrading Node to 24”")).toBeTruthy();
    await u.click(within(dialog).getByRole("radio", { name: /In place of Ubuntu-24\.04/ }));
    expect(within(dialog).getByText(/removes Ubuntu-24\.04's disk, 8\.4\sGB, and puts the snapshot back/)).toBeTruthy();
    const keep = within(dialog).getByRole("checkbox", { name: "Keep a snapshot of Ubuntu-24.04 as it is now" }) as HTMLInputElement;
    expect(keep.checked).toBe(true);
    await u.click(within(dialog).getByRole("button", { name: "Replace Ubuntu-24.04" }));
    await screen.findByText("Ubuntu-24.04 is back as it was in the snapshot.");
    expect(restore.mock.calls[0][0]).toMatchObject({ provider: "wsl", name: "Ubuntu-24.04", mode: { mode: "inPlace", keepCurrent: true } });
  });

  it("restores the engine's own distro only as a new one, and says why", async () => {
    const overview = (await original.machines_list({})) as MachinesOverview;
    const engine = overview.machines.map((m) =>
      m.name === "Ubuntu-24.04"
        ? {
            ...m,
            engine: "docker" as const,
            can: { ...m.can, restore: { available: false, reason: "Docker Engine runs in this distro, so Quayside restores its snapshots as new distros. Choose another engine first to restore it in place." } },
          }
        : m,
    );
    answer("machines_list", () => ({ ...overview, machines: engine }));
    const snapshots = await (original.machine_snapshots({ provider: "wsl", name: "Ubuntu-24.04" }) as Promise<Record<string, unknown>>);
    answer("machine_snapshots", () => ({ ...snapshots, canRestore: engine.find((m) => m.name === "Ubuntu-24.04")!.can.restore }));
    const u = user();
    await show("/machines/wsl/Ubuntu-24.04");
    const rail = await screen.findByRole("list", { name: "Snapshots of Ubuntu-24.04, newest first" });
    await u.click(within(rail).getAllByRole("button", { name: /^Restore the snapshot from/ })[0]);
    const dialog = await screen.findByRole("dialog", { name: /^Restore Ubuntu-24\.04 from/ });
    const inPlace = within(dialog).getByRole("radio", { name: /In place of Ubuntu-24\.04/ }) as HTMLInputElement;
    expect(inPlace.disabled).toBe(true);
    expect(within(dialog).getByText(/Docker Engine runs in this distro, so Quayside restores its snapshots as new distros/)).toBeTruthy();
    expect((within(dialog).getByRole("radio", { name: /As a new WSL distro/ }) as HTMLInputElement).checked).toBe(true);
    expect((within(dialog).getByRole("textbox", { name: "Name" }) as HTMLInputElement).value).toBe("Ubuntu-24.04-restored");
  });

  it("says why a machine has no snapshots, and that Kubernetes' distro is Quayside's own", async () => {
    await show("/machines/wsl/quayside-k3s");
    expect(await screen.findByText("Quayside's Kubernetes cluster runs quayside-k3s")).toBeTruthy();
    const limits = screen.getByRole("region", { name: "Not available here" });
    expect(within(limits).getAllByRole("listitem").map((li) => li.textContent)).toEqual([
      "Not availableStart, Stop, Make Default, Duplicate, Delete Quayside's Kubernetes cluster runs in this distro. Start, stop and remove it on the Kubernetes page.",
    ]);
    expect(screen.getByText("Quayside can't take snapshots of quayside-k3s")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Take Snapshot…" }).hasAttribute("disabled")).toBe(true);
  });
});

describe("Settings > Linux machines", () => {
  it("saves how many snapshots each machine keeps", async () => {
    const set = answer("machines_settings_set", original.machines_settings_set);
    const { useSection } = await import("../settings/sections/machines");
    function Section() {
      const section = useSection();
      return section ? (
        <>
          {section.rows.map((r) => (
            <div key={r.id}>
              <p>{r.label}</p>
              <p>{r.hint}</p>
              {r.render()}
            </div>
          ))}
        </>
      ) : null;
    }
    await show("/settings", <Section />);
    const keep = await screen.findByRole("radiogroup", { name: "Snapshots to keep" });
    expect((within(keep).getByRole("radio", { name: "5" }) as HTMLInputElement).checked).toBe(true);
    expect(screen.getByText(/^4 snapshots, .* in C:\\Users\\dev\\AppData\\Roaming\\dev\.quayside\.app\\snapshots\. Lima keeps its own inside each instance\.$/)).toBeTruthy();
    await user().click(within(keep).getByRole("radio", { name: "10" }));
    await waitFor(() => expect(set).toHaveBeenCalledWith({ keep: 10 }));
  });
});
