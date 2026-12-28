// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { APPLY_GROUP } from "../../demo/fixtures/features/w2-volume-backups";
import { handlers, type Handler } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import { BackupsTab, SavePointsTab } from "../components/SavePoints";
import { ActivityProvider } from "../lib/activity";
import { EngineProvider, useEngine } from "../lib/engine";
import { PreferencesProvider } from "../lib/preferences";
import { UiProvider } from "../lib/ui";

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
  installMocks();
});

const original = { ...handlers };
afterEach(() => {
  cleanup();
  Object.assign(handlers, original);
});

function spy(command: string) {
  const handler: Handler = original[command];
  const fn = vi.fn(handler);
  handlers[command] = fn;
  return fn;
}

function Connected({ children }: { children: React.ReactNode }) {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <>{children}</> : null;
}

function renderAt(entry: string, children: React.ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={[entry]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <UiProvider>
                <Connected>{children}</Connected>
              </UiProvider>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>,
  );
}

describe("save points", () => {
  it("opens the restore for the whole group from a notification's link, and keeps a save point of what's there", async () => {
    const restore = spy("savepoint_restore");
    renderAt(`/volumes/shop_pgdata?tab=savepoints&restore=${APPLY_GROUP}&group=1`, <SavePointsTab volume="shop_pgdata" users={[]} taking={false} onTaking={() => {}} />);
    const dialog = await screen.findByRole("alertdialog", { name: "Restore 2 volumes?" }, { timeout: 10_000 });
    await within(dialog).findByText(/Everything in shop_pgdata and shop_redis-data now is replaced/);
    expect((within(dialog).getByRole("checkbox", { name: /Keep a save point of what's there now/ }) as HTMLInputElement).checked).toBe(true);
    await userEvent.click(within(dialog).getByRole("button", { name: "Restore" }));
    await waitFor(() => expect(restore).toHaveBeenCalled());
    expect(restore.mock.calls[0][0]).toMatchObject({ engine: "wslc", target: { kind: "group", group: APPLY_GROUP }, keep: true });
  }, 30_000);
});

describe("backups", () => {
  it("refuses a short passphrase before anything is sent, and uses the kept one without asking for it", async () => {
    const run = spy("backup_run");
    renderAt("/volumes/shop_pgdata?tab=backups", <BackupsTab volume="shop_pgdata" users={[]} />);
    const user = userEvent.setup({ delay: null });
    await user.click(await screen.findByRole("button", { name: "Back Up…" }, { timeout: 10_000 }));
    const dialog = await screen.findByRole("dialog", { name: "Back Up a Volume" });
    await user.type(within(dialog).getByRole("textbox", { name: "Folder" }), "D:\\Backups");
    await user.click(within(dialog).getByRole("checkbox", { name: /Encrypt with a passphrase/ }));
    await user.click(await within(dialog).findByRole("radio", { name: /^A new passphrase/ }));
    await user.type(within(dialog).getByLabelText("Passphrase", { selector: "input" }), "short");
    await user.type(within(dialog).getByLabelText("Again", { selector: "input" }), "short");
    await user.click(within(dialog).getByRole("button", { name: "Back Up" }));
    expect(await within(dialog).findByText("Use at least 8 characters.")).toBeTruthy();
    expect(run).not.toHaveBeenCalled();

    await user.click(within(dialog).getByRole("radio", { name: /^The passphrase kept for shop_pgdata/ }));
    await user.click(within(dialog).getByRole("button", { name: "Back Up" }));
    await waitFor(() => expect(run).toHaveBeenCalled());
    expect(run.mock.calls[0][0]).toMatchObject({ volume: "shop_pgdata", to: { kind: "folder", folder: "D:\\Backups" }, encrypt: { remember: true }, stop: false });
    expect((run.mock.calls[0][0] as { encrypt: { passphrase?: string } }).encrypt.passphrase).toBeUndefined();
  }, 30_000);
});
