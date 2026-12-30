// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers, type Handler } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import type { CleanupItem, CleanupPlan, CleanupResult } from "../lib/api";
import { ActivityProvider, toastQueue } from "../lib/activity";
import { EngineProvider, useEngine } from "../lib/engine";
import { PreferencesProvider } from "../lib/preferences";
import { UiProvider } from "../lib/ui";
import { UpdatesProvider } from "../lib/updates";
import { ImagesPage } from "../pages/Images";
import { StoragePage } from "../pages/Storage";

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
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 1600 });
  installMocks();
});

const original = { ...handlers };
afterEach(() => {
  cleanup();
  Object.assign(handlers, original);
  for (const t of toastQueue.visibleToasts) toastQueue.close(t.key);
});

function answer(command: string, handler: Handler) {
  const spy = vi.fn(handler);
  handlers[command] = spy;
  return spy;
}

function Connected({ children }: { children: ReactNode }) {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <>{children}</> : null;
}

function show(page: ReactNode, route = "/storage") {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={[route]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <UpdatesProvider>
                <UiProvider>
                  <main id="main">
                    <Connected>{page}</Connected>
                  </main>
                </UiProvider>
              </UpdatesProvider>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>,
  );
  return userEvent.setup({ delay: null });
}

/** Storage's row for a kind of data, by its title. */
async function storageRow(title: string) {
  await screen.findByText(title, { selector: ".storage-row-title" }, { timeout: 10_000 });
  return screen.getAllByRole("listitem").find((li) => li.querySelector(".storage-row-title")?.textContent === title)!;
}

const toasts = () => toastQueue.visibleToasts.map((t) => `${t.content.title}${t.content.description ? `: ${t.content.description}` : ""}`);
/** The confirmation's rows, once its list has loaded (it loads after first paint, ConfirmItems.tsx). */
const rows = async (dialog: HTMLElement) => within(await within(dialog).findByRole("list")).getAllByRole("listitem").map((li) => li.textContent);

const MB = 1_000_000;
const UNUSED: CleanupItem[] = [
  { id: "sha256:node", name: "node:22-alpine", sizeBytes: 200 * MB },
  { id: "sha256:9a3f1c2d4e5b6a7c8d9e0f1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b1c", name: "sha256:9a3f1c2d4e5b6a7c8d9e0f1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b1c", repository: "shop-api", sizeBytes: 187 * MB },
  { id: "sha256:dash", name: "mcr.microsoft.com/aspire/nightly/dashboard:latest", sizeBytes: 300 * MB, keep: { reason: "pinned" } },
  { id: "sha256:nginx", name: "nginx:1.29-alpine", sizeBytes: 50 * MB, keep: { reason: "inUse", by: ["shop-web-1"], count: 1 } },
  { id: "sha256:old", name: "sha256:0b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2c", sizeBytes: 380 * MB, keep: { reason: "rollBack", reference: "postgres:17" } },
];

describe("Cleanups say what they remove before they do", () => {
  it("lists what goes with its size and a total, then what stays and why, and takes exactly what it listed", async () => {
    const plan = answer("prune_plan", (): CleanupPlan => ({ items: UNUSED }));
    const prune = answer("prune", (): CleanupResult => ({ removed: ["node:22-alpine", "shop-api"], failed: [], kept: [], freedBytes: 387 * MB }));
    const user = show(<StoragePage />);
    await user.click(within(await storageRow("Images")).getByRole("button", { name: "Remove Unused" }));

    const dialog = await screen.findByRole("alertdialog", { name: "Remove 2 unused images?" });
    expect(plan).toHaveBeenCalledWith(expect.objectContaining({ target: "unusedImages" }));
    expect(dialog.textContent).toContain("No container uses these images, running or stopped.");
    expect(await rows(dialog)).toEqual([
      "node:22-alpine200 MB",
      "shop-api (untagged 9a3f1c2d4e5b)187 MB",
      "mcr.microsoft.com/aspire/nightly/dashboard:latestPinned, so it stays",
      "nginx:1.29-alpineIn use by shop-web-1, so it stays",
      "0b2c3d4e5f6asha256:0b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2cKept so the update to postgres:17 can be rolled back",
    ]);
    expect(within(dialog).getByText("Total").parentElement!.textContent).toBe("Total387 MB");

    await user.click(within(dialog).getByRole("button", { name: "Remove 2 Images" }));
    await waitFor(() => expect(prune).toHaveBeenCalledWith(expect.objectContaining({ target: "unusedImages", ids: ["sha256:node", UNUSED[1].id] })));
    await waitFor(() => expect(toasts()).toEqual(["Removed 2 images, freed 387 MB"]));
  }, 30_000);

  it("says what stayed when something started using it after the list was read, and what the engine refused", async () => {
    answer("prune_plan", (): CleanupPlan => ({ items: UNUSED }));
    answer(
      "prune",
      (): CleanupResult => ({
        removed: ["node:22-alpine"],
        failed: [],
        kept: [{ ...UNUSED[1], keep: { reason: "inUse", by: ["shop-api-2"], count: 1 } }],
        freedBytes: 200 * MB,
      }),
    );
    const user = show(<StoragePage />);
    await user.click(within(await storageRow("Images")).getByRole("button", { name: "Remove Unused" }));
    await user.click(within(await screen.findByRole("alertdialog", { name: "Remove 2 unused images?" })).getByRole("button", { name: "Remove 2 Images" }));
    await waitFor(() => expect(toasts()).toEqual(["Removed 1 of 2 images: Freed 200 MB.\nshop-api (untagged 9a3f1c2d4e5b): In use by shop-api-2, so it stays"]));

    answer("prune", (): CleanupResult => ({ removed: [], failed: [{ name: "node:22-alpine", message: "conflict: unable to remove repository reference" }], kept: [] }));
    for (const t of toastQueue.visibleToasts) toastQueue.close(t.key);
    await user.click(within(await storageRow("Images")).getByRole("button", { name: "Remove Unused" }));
    await user.click(within(await screen.findByRole("alertdialog", { name: "Remove 2 unused images?" })).getByRole("button", { name: "Remove 2 Images" }));
    await waitFor(() => expect(toasts()).toEqual(["Couldn't remove unused images: node:22-alpine: conflict: unable to remove repository reference"]));
  }, 30_000);

  it("leaves out the total when the engine didn't measure every volume, and says nothing about space freed", async () => {
    const anonymous = "c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00";
    answer("prune_plan", (): CleanupPlan => ({ items: [{ id: anonymous, name: anonymous }, { id: "notes", name: "notes", keep: { reason: "named" } }, { id: "k3d-quayside-server-0-data", name: "k3d-quayside-server-0-data", keep: { reason: "cluster" } }] }));
    const prune = answer("prune", (): CleanupResult => ({ removed: [anonymous], failed: [], kept: [] }));
    const user = show(<StoragePage />);
    await user.click(within(await storageRow("Volumes")).getByRole("button", { name: "Remove Unused" }));

    const dialog = await screen.findByRole("alertdialog", { name: "Delete 1 unused volume?" });
    expect(await rows(dialog)).toEqual([`c0ffee00c0ff${anonymous}`, "notesNamed, so it stays", "k3d-quayside-server-0-dataPart of Quayside's Kubernetes cluster, so it stays"]);
    expect(within(dialog).queryByText("Total")).toBeNull();
    await user.click(within(dialog).getByRole("button", { name: "Delete 1 Volume" }));
    await waitFor(() => expect(prune).toHaveBeenCalledWith(expect.objectContaining({ target: "volumes", ids: [anonymous] })));
    await waitFor(() => expect(toasts()).toEqual(["Deleted 1 volume"]));
  }, 30_000);

  it("says there's nothing to remove, and why, instead of asking", async () => {
    answer("prune_plan", (): CleanupPlan => ({ items: [{ id: "k3d", name: "k3d-quayside-server-0", sizeBytes: 512 * MB, keep: { reason: "cluster" } }] }));
    const prune = answer("prune", (): CleanupResult => ({ removed: [], failed: [], kept: [] }));
    const user = show(<StoragePage />);
    await user.click(within(await storageRow("Containers")).getByRole("button", { name: "Remove Stopped" }));
    await waitFor(() => expect(toasts()).toEqual(["No stopped containers to remove: Stopped containers that are part of Quayside's Kubernetes cluster or of a pod stay."]));
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(prune).not.toHaveBeenCalled();
  }, 30_000);

  it("clears the build cache and says what it freed", async () => {
    const plan = answer("prune_plan", (): CleanupPlan => ({ items: [] }));
    const prune = answer("prune", (): CleanupResult => ({ removed: [], failed: [], kept: [], freedBytes: 1_131 * MB }));
    const user = show(<StoragePage />);
    await user.click(within(await storageRow("Build cache")).getByRole("button", { name: "Clear Cache" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Clear the build cache?" });
    await user.click(within(dialog).getByRole("button", { name: "Clear Cache" }));
    await waitFor(() => expect(prune).toHaveBeenCalledWith(expect.objectContaining({ target: "buildCache" })));
    expect(plan).not.toHaveBeenCalled();
    await waitFor(() => expect(toasts()).toEqual(["Cleared the build cache, freed 1.1 GB"]));
  }, 30_000);

  it("lists untagged images from the Images page's Clean Up menu", async () => {
    const plan = answer("prune_plan", (): CleanupPlan => ({ items: [UNUSED[1]] }));
    const prune = answer("prune", (): CleanupResult => ({ removed: ["shop-api"], failed: [], kept: [], freedBytes: 187 * MB }));
    const user = show(<ImagesPage />, "/images");
    const cleanUp = await screen.findByRole("button", { name: /Clean Up/ }, { timeout: 10_000 });
    await waitFor(() => expect(cleanUp.hasAttribute("disabled")).toBe(false), { timeout: 10_000 });
    await user.click(cleanUp);
    await user.click(await screen.findByRole("menuitem", { name: "Remove Untagged Images…" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Remove 1 untagged image?" });
    expect(plan).toHaveBeenCalledWith(expect.objectContaining({ target: "danglingImages" }));
    expect(await rows(dialog)).toEqual(["shop-api (untagged 9a3f1c2d4e5b)187 MB"]);
    await user.click(within(dialog).getByRole("button", { name: "Remove 1 Image" }));
    await waitFor(() => expect(prune).toHaveBeenCalledWith(expect.objectContaining({ target: "danglingImages", ids: [UNUSED[1].id] })));
    await waitFor(() => expect(toasts()).toEqual(["Removed 1 image, freed 187 MB"]));
  }, 30_000);
});
