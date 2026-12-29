// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, configure, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import type { UpdateSource } from "../lib/api";
import type { FlatpakStartup } from "../lib/flatpakStartup";
import type { SettingsSection } from "../settings/types";

// A busy machine (several builds at once) can take longer than Testing Library's 1 s default.
configure({ asyncUtilTimeout: 5000 });

// Start at sign-in in a Flatpak asks the desktop's Background portal (docs/specs/linux-desktop.md);
// everywhere else the autostart plugin writes the entry itself.
const autostart = vi.hoisted(() => ({ isEnabled: vi.fn(async () => false), enable: vi.fn(async () => {}), disable: vi.fn(async () => {}) }));
vi.mock("@tauri-apps/plugin-autostart", () => autostart);
const notify = vi.fn();
vi.mock("../lib/activity", async () => ({ ...(await vi.importActual<typeof import("../lib/activity")>("../lib/activity")), useActivity: () => ({ notify }) }));

const FLATPAK: UpdateSource = { kind: "flatpak-bundle", selfUpdates: false, appId: "io.github.ievangelist.Quayside", arch: "x86_64" };
const INSTALLER: UpdateSource = { kind: "installer", selfUpdates: true, appId: null, arch: null };
let source: UpdateSource = FLATPAK;
vi.mock("../lib/updates", async () => ({ ...(await vi.importActual<typeof import("../lib/updates")>("../lib/updates")), useUpdates: () => ({ source }) }));

const { flatpakStartupApi } = await import("../lib/flatpakStartup");
const { PreferencesProvider } = await import("../lib/preferences");
const startup = await import("../settings/sections/startup");

beforeAll(() => {
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  notify.mockClear();
  autostart.enable.mockClear();
  source = FLATPAK;
});

/** The desktop the portal stands in for: what it says now, and what it answers each request. */
function desktop(now: FlatpakStartup, answer: (enabled: boolean) => FlatpakStartup | Error) {
  let state = now;
  const status = vi.spyOn(flatpakStartupApi, "status").mockImplementation(async () => state);
  const set = vi.spyOn(flatpakStartupApi, "set").mockImplementation(async (enabled) => {
    const next = answer(enabled);
    if (next instanceof Error) throw { code: "command", message: next.message, detail: null };
    state = next;
    return next;
  });
  return { status, set };
}

/** The Startup section's first row as the page lays it out: label, hint and switch. */
function Row({ children }: { children?: ReactNode }) {
  const section: SettingsSection = startup.useSection();
  const row = section.rows[0];
  return (
    <section aria-label={row.label}>
      <p>{row.hint}</p>
      {row.render()}
      {children}
    </section>
  );
}

function show() {
  render(
    <PreferencesProvider>
      <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
        <Row />
      </QueryClientProvider>
    </PreferencesProvider>,
  );
  const row = screen.getByRole("region", { name: "Start Quayside when you sign in" });
  return { row, toggle: within(row).getByRole("switch", { name: "Start Quayside when you sign in" }) as HTMLInputElement };
}

describe("Start at sign-in in a Flatpak", () => {
  it("asks the desktop's portal when the switch is used, and shows what it answered", async () => {
    const { set } = desktop({ available: true, signIn: "off" }, (enabled) => ({ available: true, signIn: enabled ? "on" : "off" }));
    const { row, toggle } = show();
    await waitFor(() => expect(toggle.disabled).toBe(false));
    expect(toggle.checked).toBe(false);
    expect(within(row).getByText(/Your desktop may ask you first\./)).toBeTruthy();
    fireEvent.click(toggle);
    await waitFor(() => expect(set).toHaveBeenLastCalledWith(true));
    await waitFor(() => expect(toggle.checked).toBe(true));
    fireEvent.click(toggle);
    await waitFor(() => expect(set).toHaveBeenLastCalledWith(false));
    await waitFor(() => expect(toggle.checked).toBe(false));
    expect(set).toHaveBeenCalledTimes(2);
    expect(notify).not.toHaveBeenCalled();
  });

  it("shows the last answer the desktop gave, which the portal can't be asked for", async () => {
    desktop({ available: true, signIn: "on" }, () => new Error("not asked"));
    const { toggle } = show();
    await waitFor(() => expect(toggle.checked).toBe(true));
  });

  it("stays off with what to do instead when the desktop has no Background portal", async () => {
    const { set } = desktop({ available: false, signIn: "off" }, () => new Error("not asked"));
    const { row, toggle } = show();
    await waitFor(() => expect(within(row).getByText(/^Not available in the Flatpak\. Add Quayside to your desktop's startup applications instead/)).toBeTruthy());
    expect(toggle.disabled).toBe(true);
    expect(toggle.checked).toBe(false);
    fireEvent.click(toggle);
    expect(set).not.toHaveBeenCalled();
  });

  it("goes back off after a refusal, says the desktop didn't allow it, and can ask again", async () => {
    const { set } = desktop({ available: true, signIn: "off" }, () => ({ available: true, signIn: "refused" }));
    const { row, toggle } = show();
    await waitFor(() => expect(toggle.disabled).toBe(false));
    fireEvent.click(toggle);
    await waitFor(() => expect(within(row).getByText(/^Your desktop didn't allow it\./)).toBeTruthy());
    expect(toggle.checked).toBe(false);
    expect(toggle.disabled).toBe(false);
    expect(notify).toHaveBeenCalledWith(expect.objectContaining({ tone: "warn", title: "Quayside won't start when you sign in" }), "info");
    fireEvent.click(toggle);
    await waitFor(() => expect(set).toHaveBeenCalledTimes(2));
  });

  it("says why when the portal fails the request, and leaves the switch as it was", async () => {
    const { status } = desktop({ available: true, signIn: "off" }, () => new Error("Your desktop couldn't change its startup applications."));
    const { toggle } = show();
    await waitFor(() => expect(toggle.disabled).toBe(false));
    fireEvent.click(toggle);
    await waitFor(() => expect(notify).toHaveBeenCalledWith({ tone: "danger", title: "Couldn't change startup", description: "Your desktop couldn't change its startup applications." }, "failure"));
    await waitFor(() => expect(toggle.checked).toBe(false));
    expect(status).toHaveBeenCalledTimes(2);
  });
});

describe("Start at sign-in elsewhere", () => {
  it("writes the entry with the autostart plugin and never asks the portal", async () => {
    source = INSTALLER;
    const { status, set } = desktop({ available: true, signIn: "off" }, () => new Error("not asked"));
    const { toggle } = show();
    expect(toggle.disabled).toBe(false);
    fireEvent.click(toggle);
    await waitFor(() => expect(autostart.enable).toHaveBeenCalledOnce());
    expect(status).not.toHaveBeenCalled();
    expect(set).not.toHaveBeenCalled();
  });
});
