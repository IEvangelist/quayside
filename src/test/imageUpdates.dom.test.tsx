// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter, Route, Routes } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers, type Handler } from "../../demo/fixtures/handlers";
import { images } from "../../demo/fixtures/images";
import { installMocks } from "../../demo/fixtures/mock";
import { jobs } from "../../demo/fixtures/plumbing";
import { ActivityProvider } from "../lib/activity";
import { EngineProvider, useEngine } from "../lib/engine";
import type { AppliedUpdate, ImageUpdates, UpdateCheck, UpdatePreview, UsedBy } from "../lib/imageUpdates";
import { pauseLiveUpdates, resumeLiveUpdates } from "../lib/liveUpdates";
import { PreferencesProvider } from "../lib/preferences";
import { UiProvider } from "../lib/ui";
import UpdatesRunner from "../lib/updatesRunner";
import { ContainersPage } from "../pages/Containers";
import { ImageDetailPage } from "../pages/ImageDetail";
import { ImagesPage } from "../pages/Images";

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
  // jsdom lays nothing out; a wide table frame keeps every column showing.
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 1600 });
  installMocks();
});

const original = { ...handlers };
afterEach(() => {
  cleanup();
  // A preview or check still streaming would send to a window that's gone once the file ends.
  for (const cancel of [...jobs.values()]) cancel();
  vi.useRealTimers();
  localStorage.clear();
  Object.assign(handlers, original);
});

/** Replaces a command's demo answer for one test, keeping the calls for assertions. */
function answer(command: string, handler: Handler) {
  const spy = vi.fn(handler);
  handlers[command] = spy;
  return spy;
}

const postgres = images.find((i) => i.reference === "postgres:17-alpine")!;
const LATEST = `sha256:${"4f".repeat(32)}`;
const postgresUpdate: UpdateCheck = {
  reference: "postgres:17-alpine",
  imageId: postgres.id,
  status: "updateAvailable",
  current: `sha256:${"0c".repeat(32)}`,
  latest: LATEST,
  published: new Date(Date.now() - 3 * 86_400_000).toISOString(),
  message: null,
  registry: "docker.io",
  checkedMs: Date.now() - 3_600_000,
};
const cached = (checks: UpdateCheck[], undoable: AppliedUpdate[] = []): ImageUpdates => ({ checks, checkedMs: Date.now() - 3_600_000, undoable });

function Connected({ children }: { children: ReactNode }) {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <>{children}</> : null;
}

function renderAt(path: string, routes: ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={[path]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <UiProvider>
                <main id="main">
                  <Connected>
                    <Routes>{routes}</Routes>
                  </Connected>
                </main>
              </UiProvider>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>,
  );
}

const updatesTab = (ref = "postgres%3A17-alpine") => renderAt(`/images/${ref}?tab=updates`, <Route path="/images/:ref" element={<ImageDetailPage />} />);
/** The page connects to the demo engine before it shows anything, which takes longer on a busy machine. */
const MOUNTED = { timeout: 8_000 };

describe("Images page", () => {
  it("checks every tagged image, fills in the Updates column as answers come and filters to the ones with an update", async () => {
    // The demo keeps what a check finds, as the backend's file does; nothing has been checked yet.
    const check = answer("images_check_updates", original.images_check_updates);
    renderAt("/images", <Route path="/images" element={<ImagesPage />} />);
    const user = userEvent.setup({ delay: null });
    await screen.findByRole("button", { name: "Check for Updates" });
    // Nothing has been checked, so there's no column for it yet.
    expect(screen.queryByRole("columnheader", { name: /Updates/ })).toBeNull();

    await user.click(screen.getByRole("button", { name: "Check for Updates" }));
    await waitFor(() => expect(screen.getAllByText("Update available")).toHaveLength(2), { timeout: 8_000 });
    expect(check).toHaveBeenCalledWith(expect.objectContaining({ refs: null, force: true }));
    expect(screen.getByRole("columnheader", { name: /Updates/ })).toBeTruthy();
    expect(screen.getAllByText("Built here").length).toBeGreaterThan(0);

    await user.click(screen.getByRole("radio", { name: "Has Update (2)" }));
    const rows = screen.getAllByRole("row").slice(1);
    expect(rows.map((r) => within(r).getByRole("rowheader").textContent)).toEqual(expect.arrayContaining([expect.stringContaining("nginx"), expect.stringContaining("postgres")]));
    expect(rows).toHaveLength(2);
  }, 30_000);
});

describe("Updates tab", () => {
  it("shows what the update changes and who signed it, then updates the image and recreates its container", async () => {
    answer("image_updates", () => cached([postgresUpdate]));
    const preview = answer("image_update_preview", original.image_update_preview);
    const verify = answer("image_verify", original.image_verify);
    const update = answer("image_update", (args) => ({ reference: args.reference, digest: LATEST, imageId: postgres.id, previousId: postgres.id, keptUntilMs: Date.now() + 7 * 86_400_000, recreated: ["shop-db-1"], failed: [], savePoint: null, restored: [] }));
    updatesTab();
    const user = userEvent.setup({ delay: null });

    await screen.findByText("published 3 days ago · checked 1 hour ago", undefined, MOUNTED);
    // The tiles fill in as the preview streams: packages from the SBOMs, then Grype's comparison.
    await screen.findByText("6 changed", undefined, { timeout: 8_000 });
    await screen.findByRole("img", { name: "1 critical, 3 high, 4 medium, 1 low" }, { timeout: 8_000 });
    expect(screen.getByText("PG_VERSION, PG_SHA256")).toBeTruthy();
    expect(preview).toHaveBeenCalledWith(expect.objectContaining({ reference: "postgres:17-alpine", latest: LATEST }));
    expect(verify).toHaveBeenCalledWith(expect.objectContaining({ reference: "postgres:17-alpine", digest: LATEST, current: postgresUpdate.current, expected: null }));
    await screen.findByText("Not signed");
    expect(screen.getByText("Provenance from the build, not signed.")).toBeTruthy();

    await user.click(screen.getByRole("button", { name: "Update and Recreate 1 Container" }));
    const dialog = await screen.findByRole("alertdialog");
    expect(within(dialog).getByText(/replaces shop-db-1 with new containers on it/)).toBeTruthy();
    await user.click(within(dialog).getByRole("button", { name: "Update and Recreate" }));
    await waitFor(() => expect(update).toHaveBeenCalledWith(expect.objectContaining({ reference: "postgres:17-alpine", digest: LATEST, recreate: true })));
  }, 30_000);

  it("rolls back an update while the previous image is kept, and puts the data back when asked", async () => {
    const applied: AppliedUpdate = {
      engine: "wslc",
      reference: "postgres:17-alpine",
      previousId: `sha256:${"9d".repeat(32)}`,
      previousDigest: postgresUpdate.current,
      id: postgres.id,
      digest: LATEST,
      containers: ["shop-db-1"],
      atMs: Date.now() - 3_600_000,
      untilMs: Date.now() + 6 * 86_400_000,
      rolledBackMs: null,
      saved: { group: "g194f1c0e8a00ab12", volumes: ["shop_pgdata"] },
    };
    answer("image_updates", () => cached([{ ...postgresUpdate, status: "upToDate", current: LATEST, latest: LATEST }], [applied]));
    answer("image_verify", original.image_verify);
    const rollback = answer("image_rollback", (args) => ({
      reference: args.reference,
      digest: applied.previousDigest,
      imageId: applied.previousId,
      previousId: applied.id,
      keptUntilMs: null,
      recreated: ["shop-db-1"],
      failed: [],
      savePoint: null,
      restored: args.restore ? ["shop_pgdata"] : [],
    }));
    updatesTab();
    const user = userEvent.setup({ delay: null });

    await screen.findByText("Updated 1 hour ago", undefined, MOUNTED);
    expect(screen.getByText("Same image")).toBeTruthy();
    expect(screen.getByText(/The save point of shop_pgdata taken before the update can put the data back too\./)).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Roll Back" }));
    let dialog = await screen.findByRole("alertdialog");
    expect(within(dialog).getByText(/recreates shop-db-1 on it/)).toBeTruthy();
    const data = within(dialog).getByRole("checkbox", { name: /Put back the data in shop_pgdata from before the update/ });
    expect((data as HTMLInputElement).checked).toBe(false);
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(rollback).not.toHaveBeenCalled();

    await user.click(screen.getByRole("button", { name: "Roll Back" }));
    dialog = await screen.findByRole("alertdialog");
    await user.click(within(dialog).getByRole("checkbox", { name: /Put back the data/ }));
    await user.click(within(dialog).getByRole("button", { name: "Roll Back" }));
    await waitFor(() => expect(rollback).toHaveBeenCalledWith(expect.objectContaining({ reference: "postgres:17-alpine", restore: true })));
  }, 30_000);

  it("checks the signature again against a signer you name", async () => {
    answer("image_updates", () => cached([postgresUpdate]));
    const verify = answer("image_verify", original.image_verify);
    updatesTab();
    const user = userEvent.setup({ delay: null });

    await user.click(await screen.findByRole("button", { name: "Expect a Signer…" }, MOUNTED));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Check Signature" }));
    expect(within(dialog).getByText("Enter the identity that signs this image.")).toBeTruthy();
    await user.type(within(dialog).getByRole("textbox", { name: "Identity" }), "https://github.com/docker-library/postgres/.github/workflows/release.yml@refs/heads/master");
    await user.click(within(dialog).getByRole("button", { name: "Check Signature" }));
    await waitFor(() =>
      expect(verify).toHaveBeenCalledWith(
        expect.objectContaining({
          digest: LATEST,
          expected: { kind: "keyless", identity: "https://github.com/docker-library/postgres/.github/workflows/release.yml@refs/heads/master", issuer: "https://token.actions.githubusercontent.com" },
        }),
      ),
    );
  }, 30_000);

  it("lists how each container is recreated and what one leaves out, and the question before the update says the same", async () => {
    const side = { digest: LATEST, platformDigest: null, platform: "linux/amd64", created: null, size: 1, layers: 13, signed: false, localOnly: false };
    const used = (name: string, over: Partial<UsedBy> = {}): UsedBy => ({ id: `${name}-id`, name, running: true, app: null, service: null, recreation: "alone", leftOut: [], problem: null, ...over });
    const containers = [
      used("shop-db-1", { app: "shop", service: "db", recreation: "app" }),
      used("pg-reports"),
      used("pg-scratch", { leftOut: [{ key: "restartLimit", value: "5", detail: null }, { key: "publishAll", value: "", detail: null }] }),
      used("agent-db", { recreation: "refused", problem: "This container is a sandbox." }),
    ];
    const preview: UpdatePreview = {
      reference: "postgres:17-alpine",
      imageId: postgres.id,
      current: side,
      latest: side,
      published: null,
      samePlatform: false,
      layers: { shared: 9, changed: 4, added: 0, removed: 0, downloadBytes: 41_000_000 },
      config: [],
      packages: null,
      packagesNote: null,
      vulnerabilities: null,
      vulnerabilitiesNote: null,
      containers,
    };
    answer("image_updates", () => cached([postgresUpdate]));
    answer("image_update_preview", () => preview);
    answer("image_verify", original.image_verify);
    const update = answer("image_update", original.image_update);
    updatesTab();
    const user = userEvent.setup({ delay: null });

    const list = await screen.findByRole("region", { name: "Containers it recreates" }, MOUNTED);
    expect(within(list).getByText("shop's Apply Changes recreates it from the compose file, and it keeps its anonymous volumes.")).toBeTruthy();
    expect(within(list).getByText("Through its app")).toBeTruthy();
    expect(within(list).getByText("Keeps everything")).toBeTruthy();
    expect(within(list).getByText("2 settings left out")).toBeTruthy();
    const scratch = within(list).getByRole("list", { name: "Left out of pg-scratch" });
    expect(within(scratch).getAllByRole("listitem").map((i) => i.textContent)).toEqual(["the limit of 5 restarts", "every port the image exposes, on a random host port --publish-all"]);
    expect(within(list).getByText("It stays on the current image: This container is a sandbox.")).toBeTruthy();
    expect(within(list).getByText("Not recreated")).toBeTruthy();

    await user.click(screen.getByRole("button", { name: "Update and Recreate 4 Containers" }));
    const dialog = await screen.findByRole("alertdialog");
    expect(within(dialog).getByText(/anonymous volumes included, except what's named below\./)).toBeTruthy();
    expect(within(dialog).getByText("Leaves out the limit of 5 restarts and every port the image exposes, on a random host port (--publish-all)")).toBeTruthy();
    expect(within(dialog).getByText("Stays on the current image: This container is a sandbox.")).toBeTruthy();
    expect(within(dialog).getByText("Through shop's Apply Changes")).toBeTruthy();
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(update).not.toHaveBeenCalled();
  }, 30_000);

  it("offers a check when the image hasn't been checked, without asking a registry on its own", async () => {
    let checked = false;
    answer("image_updates", (args) => (checked ? original.image_updates(args) : cached([])));
    const check = answer("images_check_updates", (args) => {
      checked = true;
      return original.images_check_updates(args);
    });
    const preview = answer("image_update_preview", original.image_update_preview);
    updatesTab();
    const user = userEvent.setup({ delay: null });

    expect(await screen.findByText("Not checked yet", undefined, MOUNTED)).toBeTruthy();
    expect(check).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "Check for Updates" }));
    await waitFor(() => expect(check).toHaveBeenCalledWith(expect.objectContaining({ refs: ["postgres:17-alpine"], force: true })));
    await screen.findByText("Update available", undefined, { timeout: 8_000 });
    await waitFor(() => expect(preview).toHaveBeenCalled());
  }, 30_000);
});

describe("Containers page", () => {
  it("marks a container whose image has an update, linking to the image's Updates tab", async () => {
    answer("image_updates", () => cached([postgresUpdate]));
    renderAt("/containers", <Route path="/containers" element={<ContainersPage />} />);
    const chip = await screen.findByRole("link", { name: "Update available for postgres:17-alpine, review it" });
    expect(chip.getAttribute("href")).toContain("/images/postgres%3A17-alpine?tab=updates");
    expect(screen.getAllByRole("link", { name: /^Update available for/ })).toHaveLength(1);
  }, 30_000);
});

describe("Automatic checks", () => {
  const runner = () => renderAt("/", <Route path="/" element={<UpdatesRunner />} />);
  /** Runs `ms` of simulated time a second at a time, so each second's renders and effects land before the next. */
  async function run(ms: number) {
    for (let left = ms; left > 0; left -= 1000) {
      await act(async () => {
        await vi.advanceTimersByTimeAsync(Math.min(1000, left));
      });
    }
  }

  it("check on their own once the last check is older than the schedule", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
    localStorage.setItem("quayside.preferences.v1", JSON.stringify({ imageUpdateChecks: "daily" }));
    answer("image_updates", () => ({ checks: [], checkedMs: Date.now() - 2 * 86_400_000, undoable: [] }));
    const check = answer("images_check_updates", () => ({ checked: 0, available: 0, problems: 0, cached: 0, elapsedMs: 0 }));
    runner();
    await run(25_000);
    // Startup settles first.
    expect(check).not.toHaveBeenCalled();
    await run(10_000);
    expect(check).toHaveBeenCalledTimes(1);
    expect(check).toHaveBeenCalledWith(expect.objectContaining({ refs: null, force: false }));
  });

  it("make no calls at all while they're off", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
    localStorage.setItem("quayside.preferences.v1", JSON.stringify({ imageUpdateChecks: "off" }));
    const cachedCall = answer("image_updates", () => cached([]));
    const check = answer("images_check_updates", original.images_check_updates);
    runner();
    await run(20 * 60_000);
    expect(cachedCall).not.toHaveBeenCalled();
    expect(check).not.toHaveBeenCalled();
  });

  it("wait while live updates are paused, then check once when they resume", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
    localStorage.setItem("quayside.preferences.v1", JSON.stringify({ imageUpdateChecks: "daily" }));
    let checkedMs = Date.now() - 2 * 86_400_000;
    answer("image_updates", () => ({ checks: [], checkedMs, undoable: [] }));
    const check = answer("images_check_updates", () => {
      checkedMs = Date.now();
      return { checked: 0, available: 0, problems: 0, cached: 0, elapsedMs: 0 };
    });
    pauseLiveUpdates();
    try {
      runner();
      // The first look, and the two after it, come while paused.
      await run(31 * 60_000);
      expect(check).not.toHaveBeenCalled();
      act(() => resumeLiveUpdates());
      await run(15_000);
      expect(check).toHaveBeenCalledTimes(1);
      // The next look finds it checked.
      await run(15 * 60_000);
      expect(check).toHaveBeenCalledTimes(1);
    } finally {
      resumeLiveUpdates();
    }
  }, 30_000);
});
