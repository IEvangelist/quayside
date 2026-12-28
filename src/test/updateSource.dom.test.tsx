// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, configure, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import type { UpdateSource } from "../lib/api";
import type { SettingsSection } from "../settings/types";

// A busy machine (several builds at once) can take longer than Testing Library's 1 s default to
// show the dialog.
configure({ asyncUtilTimeout: 5000 });

const openUrl = vi.fn();
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl }));
vi.mock("@tauri-apps/plugin-autostart", () => ({ isEnabled: vi.fn(async () => true), enable: vi.fn(), disable: vi.fn() }));
vi.mock("@tauri-apps/api/app", () => ({ getVersion: async () => "0.11.2" }));

const INSTALLER: UpdateSource = { kind: "installer", selfUpdates: true, appId: null, arch: null };
const BUNDLE: UpdateSource = { kind: "flatpak-bundle", selfUpdates: false, appId: "io.github.ievangelist.Quayside", arch: "aarch64" };
const FLATHUB: UpdateSource = { kind: "flatpak", selfUpdates: false, appId: "io.github.ievangelist.Quayside", arch: "x86_64" };
const SCOOP: UpdateSource = { kind: "scoop", selfUpdates: false, appId: null, arch: null };

// The update dialog and the settings read everything from useUpdates; this stands in for a check
// that found 0.12.0, on a copy installed the way each test says.
let source: UpdateSource = INSTALLER;
const download = vi.fn();
vi.mock("../lib/updates", async () => {
  const actual = await vi.importActual<typeof import("../lib/updates")>("../lib/updates");
  return {
    ...actual,
    useUpdates: () => {
      const info = { version: "0.12.0", currentVersion: "0.11.2", dateMs: null, notes: null, downloaded: false };
      return {
        status: "available",
        info,
        progress: null,
        error: null,
        lastChecked: null,
        history: [],
        currentVersion: "0.11.2",
        source,
        managed: actual.managedUpdate(source, info.version),
        dialogOpen: true,
        setDialogOpen: () => {},
        check: async () => {},
        download,
        cancelDownload: () => {},
        install: async () => {},
      };
    },
  };
});

const { managedUpdate } = await import("../lib/updates");
const { UpdateDialog } = await import("../components/UpdateDialog");
const { ActivityProvider } = await import("../lib/activity");
const { PreferencesProvider } = await import("../lib/preferences");
const updates = await import("../settings/sections/updates");
const startup = await import("../settings/sections/startup");

beforeAll(() => {
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
});

afterEach(() => {
  cleanup();
  openUrl.mockClear();
  download.mockClear();
});

function Providers({ children }: { children: ReactNode }) {
  return (
    <PreferencesProvider>
      <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
        <ActivityProvider>{children}</ActivityProvider>
      </QueryClientProvider>
    </PreferencesProvider>
  );
}

/** A settings section's rows as the page lays them out: label, hint and control. */
function Section({ use }: { use: () => SettingsSection | null }) {
  const section = use();
  return (
    <>
      {section?.rows.map((row) => (
        <section key={row.id} aria-label={row.label}>
          <p>{row.hint}</p>
          {row.render()}
        </section>
      ))}
    </>
  );
}

describe("who updates Quayside", () => {
  it("names the command or the bundle for each way of installing", () => {
    expect(managedUpdate(INSTALLER, "0.12.0")).toBeNull();
    expect(managedUpdate(BUNDLE, "0.12.0")).toMatchObject({
      command: "flatpak install --user Quayside_0.12.0_aarch64.flatpak",
      download: "https://github.com/IEvangelist/quayside/releases/download/v0.12.0/Quayside_0.12.0_aarch64.flatpak",
    });
    expect(managedUpdate(BUNDLE, null)).toMatchObject({ command: null, download: null });
    expect(managedUpdate(FLATHUB, null)?.command).toBe("flatpak update io.github.ievangelist.Quayside");
    expect(managedUpdate(SCOOP, "0.12.0")).toMatchObject({ command: "scoop update quayside", shell: "powershell" });
  });

  // Flathub and the Scoop bucket get stable releases only; release.yml builds a bundle for previews too.
  it("checks the Stable channel for Flathub and Scoop copies, whatever the setting says", async () => {
    const actual = await vi.importActual<typeof import("../lib/updates")>("../lib/updates");
    const { api } = await import("../lib/api");
    localStorage.setItem("quayside.preferences.v1", JSON.stringify({ updateChannel: "preview", updateMode: "manual" }));
    const updateCheck = vi.spyOn(api, "updateCheck").mockResolvedValue(null);
    const updateSource = vi.spyOn(api, "updateSource");
    const seen: { current: ReturnType<typeof actual.useUpdates> | null } = { current: null };
    function Probe() {
      seen.current = actual.useUpdates();
      return null;
    }
    try {
      for (const [installed, channel] of [
        [SCOOP, "stable"],
        [FLATHUB, "stable"],
        [BUNDLE, "preview"],
        [INSTALLER, "preview"],
      ] as const) {
        updateSource.mockResolvedValue(installed);
        render(
          <actual.UpdatesProvider>
            <Probe />
          </actual.UpdatesProvider>,
          { wrapper: Providers },
        );
        await waitFor(() => expect(seen.current?.source).toEqual(installed));
        await act(() => seen.current!.check(true));
        expect(updateCheck).toHaveBeenLastCalledWith(channel, true);
        cleanup();
      }
    } finally {
      updateCheck.mockRestore();
      updateSource.mockRestore();
      localStorage.clear();
    }
  });
});

describe("the update dialog", () => {
  it("offers a Flatpak bundle's next bundle instead of installing it", async () => {
    source = BUNDLE;
    render(<UpdateDialog />, { wrapper: Providers });
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText(/Flatpak bundle, which can't update itself/)).toBeTruthy();
    // The command loads with its snippet, after the dialog.
    expect(await within(dialog).findByText("flatpak install --user Quayside_0.12.0_aarch64.flatpak")).toBeTruthy();
    expect(within(dialog).queryByRole("button", { name: "Update Now" })).toBeNull();
    fireEvent.click(within(dialog).getByRole("button", { name: "Download Bundle" }));
    expect(openUrl).toHaveBeenCalledWith("https://github.com/IEvangelist/quayside/releases/download/v0.12.0/Quayside_0.12.0_aarch64.flatpak");
    expect(download).not.toHaveBeenCalled();
  });

  it("gives Flatpak and Scoop installs the command that updates them", async () => {
    const writeText = vi.fn(async () => {});
    vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
    for (const [installed, command] of [
      [FLATHUB, "flatpak update io.github.ievangelist.Quayside"],
      [SCOOP, "scoop update quayside"],
    ] as const) {
      source = installed;
      render(<UpdateDialog />, { wrapper: Providers });
      const dialog = await screen.findByRole("dialog");
      fireEvent.click(await within(dialog).findByRole("button", { name: "Copy Command" }));
      await waitFor(() => expect(writeText).toHaveBeenLastCalledWith(command));
      expect(within(dialog).queryByRole("button", { name: "Update Now" })).toBeNull();
      expect(within(dialog).getByRole("button", { name: "Close" })).toBeTruthy();
      cleanup();
    }
  });

  it("still downloads and installs for Quayside's own installers", async () => {
    source = INSTALLER;
    render(<UpdateDialog />, { wrapper: Providers });
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).queryByRole("button", { name: "Download Bundle" })).toBeNull();
    fireEvent.click(within(dialog).getByRole("button", { name: "Update Now" }));
    expect(download).toHaveBeenCalledOnce();
  });
});

describe("Settings for a package-managed copy", () => {
  it("says what updates a Flatpak bundle and drops Automatic, which can't apply", () => {
    source = BUNDLE;
    render(<Section use={updates.useSection} />, { wrapper: Providers });
    expect(screen.getByRole("region", { name: "Installed from a Flatpak bundle" })).toBeTruthy();
    const versions = screen.getByRole("radiogroup", { name: "New versions" });
    expect(within(versions).getAllByRole("radio").map((r) => r.closest("label")?.textContent)).toEqual(["Notify Me", "Manual"]);
    expect(screen.queryByRole("radiogroup", { name: "Install updates" })).toBeNull();
  });

  it("keeps the three choices for Quayside's own installers", () => {
    source = INSTALLER;
    render(<Section use={updates.useSection} />, { wrapper: Providers });
    expect(screen.queryByRole("region", { name: /^Installed / })).toBeNull();
    expect(within(screen.getByRole("radiogroup", { name: "Install updates" })).getAllByRole("radio")).toHaveLength(3);
  });

  it("says why Flathub and Scoop copies stay on Stable, and keeps the choice for bundles", () => {
    for (const installed of [FLATHUB, SCOOP]) {
      source = installed;
      render(<Section use={updates.useSection} />, { wrapper: Providers });
      expect(within(screen.getByRole("region", { name: "Channel" })).getByText(/stable releases only/)).toBeTruthy();
      expect(screen.queryByRole("radiogroup", { name: "Update channel" })).toBeNull();
      cleanup();
    }
    source = BUNDLE;
    render(<Section use={updates.useSection} />, { wrapper: Providers });
    expect(screen.getByRole("radiogroup", { name: "Update channel" })).toBeTruthy();
  });

  it("turns off starting at sign-in inside a Flatpak and says what to do instead", async () => {
    source = FLATHUB;
    render(<Section use={startup.useSection} />, { wrapper: Providers });
    const row = screen.getByRole("region", { name: "Start Quayside when you sign in" });
    expect(within(row).getByText(/Not available in the Flatpak/)).toBeTruthy();
    const toggle = within(row).getByRole("switch", { name: "Start Quayside when you sign in" }) as HTMLInputElement;
    expect(toggle.disabled).toBe(true);
    expect(toggle.checked).toBe(false);
  });
});
