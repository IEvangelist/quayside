// @vitest-environment jsdom
// Running a container from Containers, Pull and Run, the pull notification's Run…, and the Run
// dialog's More Options (docs/specs/retro-0.12.md, retro-everyday: C1 and C7).
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers, type Handler } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import { RunDialog, type EditTarget } from "../components/RunDialog";
import { ActivityProvider, toastQueue, useActivity } from "../lib/activity";
import { EngineProvider, useEngine } from "../lib/engine";
import { PreferencesProvider } from "../lib/preferences";
import { UiProvider, useUi } from "../lib/ui";
import { UpdatesProvider } from "../lib/updates";
import { ContainersPage } from "../pages/Containers";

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
  installMocks();
});

const original = { ...handlers };
afterEach(() => {
  cleanup();
  Object.assign(handlers, original);
  for (const toast of toastQueue.visibleToasts) toastQueue.close(toast.key);
});

function answer(command: string, handler: Handler) {
  const spy = vi.fn(handler);
  handlers[command] = spy;
  return spy;
}

const SLOW = { timeout: 10_000 };

function Ready({ children }: { children: ReactNode }) {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <>{children}</> : null;
}

function show(children: ReactNode, at = "/containers") {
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
                    <Ready>{children}</Ready>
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

/** A pull that finishes when the test says so. */
function heldPull() {
  let finish = () => {};
  const pull = answer("image_pull", () => new Promise<void>((resolve) => (finish = resolve)));
  return { pull, finish: () => act(() => finish()) };
}

/** The Run dialog, found by its button: the picker that opened it has the same title. */
const runDialog = async () => (await screen.findByRole("button", { name: "Run Container" }, SLOW)).closest("[role=dialog]") as HTMLElement;

describe("running a container from Containers", () => {
  it("picks an image already here, newest first, and opens the Run dialog for it", async () => {
    const run = answer("container_run", () => "f00d");
    const user = show(<ContainersPage />);
    await user.click(await screen.findByRole("button", { name: "Run…" }, SLOW));
    const picker = await screen.findByRole("dialog", { name: "Run a Container" }, SLOW);
    const here = await within(picker).findByRole("listbox", { name: "On WSL Containers" }, SLOW);
    expect(within(here).getAllByRole("option").length).toBe(6);
    expect(within(picker).getByRole("button", { name: /^Show all \d+$/ })).toBeTruthy();
    // No registry search yet, so nothing to search in.
    expect(within(picker).queryByRole("radiogroup", { name: "Search in" })).toBeNull();

    await user.type(within(picker).getByRole("textbox", { name: "Image" }), "nginx");
    const matching = await within(picker).findByRole("listbox", { name: "On WSL Containers" });
    expect(within(matching).getAllByRole("option").map((o) => o.textContent)).toEqual([expect.stringMatching(/^nginx:1\.29-alpine/)]);
    await user.click(within(matching).getByRole("option"));

    const dialog = await runDialog();
    expect(within(dialog).getByText("nginx:1.29-alpine")).toBeTruthy();
    await user.click(within(dialog).getByRole("button", { name: "Run Container" }));
    await waitFor(() => expect(run).toHaveBeenCalled());
    expect(run.mock.calls[0][0].spec.image).toBe("nginx:1.29-alpine");
  }, 30_000);

  it("runs the image here that a name typed in full means, without pulling it", async () => {
    const { pull } = heldPull();
    const run = answer("container_run", () => "f00d");
    const user = show(<ContainersPage />);
    await user.click(await screen.findByRole("button", { name: "Run…" }, SLOW));
    const picker = await screen.findByRole("dialog", { name: "Run a Container" }, SLOW);
    await user.type(within(picker).getByRole("textbox", { name: "Image" }), "docker.io/library/redis:8-alpine");
    await user.click(await within(picker).findByRole("button", { name: "Run redis:8-alpine…" }));
    const dialog = await runDialog();
    expect(within(dialog).queryByText(/Pulling the image/)).toBeNull();
    await user.click(within(dialog).getByRole("button", { name: "Run Container" }));
    await waitFor(() => expect(run).toHaveBeenCalled());
    expect(run.mock.calls[0][0].spec.image).toBe("redis:8-alpine");
    expect(pull).not.toHaveBeenCalled();
  }, 30_000);

  it("pulls an image that isn't here, and Run Container waits for the pull", async () => {
    const { pull, finish } = heldPull();
    const run = answer("container_run", () => "f00d");
    const user = show(<ContainersPage />);
    await user.click(await screen.findByRole("button", { name: "Run…" }, SLOW));
    const picker = await screen.findByRole("dialog", { name: "Run a Container" }, SLOW);
    await user.type(within(picker).getByRole("textbox", { name: "Image" }), "busybox:1.37");
    // Nothing here is called that.
    expect(within(picker).queryByRole("listbox", { name: "On WSL Containers" })).toBeNull();
    await user.click(within(picker).getByRole("button", { name: "Pull and Run busybox:1.37" }));
    await waitFor(() => expect(pull).toHaveBeenCalled());
    expect(pull.mock.calls[0][0].reference).toBe("busybox:1.37");

    const dialog = await runDialog();
    expect(within(dialog).getByText("Pulling the image. Run Container waits for it to finish.")).toBeTruthy();
    await user.type(within(dialog).getByRole("textbox", { name: "Name" }), "box");
    await user.click(within(dialog).getByRole("button", { name: "Run Container" }));
    expect(await within(dialog).findByText("Waiting for the pull to finish…")).toBeTruthy();
    expect(run).not.toHaveBeenCalled();

    finish();
    await waitFor(() => expect(run).toHaveBeenCalled());
    expect(run.mock.calls[0][0].spec).toMatchObject({ image: "busybox:1.37", name: "box" });
  }, 30_000);

  it("doesn't run after all when the dialog closes while it waits for the pull", async () => {
    const { finish } = heldPull();
    const run = answer("container_run", () => "f00d");
    const user = show(<ContainersPage />);
    await user.click(await screen.findByRole("button", { name: "Run…" }, SLOW));
    const picker = await screen.findByRole("dialog", { name: "Run a Container" }, SLOW);
    await user.type(within(picker).getByRole("textbox", { name: "Image" }), "busybox:1.37");
    await user.click(within(picker).getByRole("button", { name: "Pull and Run busybox:1.37" }));
    const dialog = await runDialog();
    await user.click(within(dialog).getByRole("button", { name: "Run Container" }));
    await within(dialog).findByText("Waiting for the pull to finish…");
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    finish();
    await waitFor(() => expect(toastQueue.visibleToasts.map((t) => t.content.title)).toContain("Pulled busybox:1.37"));
    expect(run).not.toHaveBeenCalled();
  }, 30_000);

  it("offers Run… and Templates when there are no containers", async () => {
    answer("containers_list", () => []);
    const user = show(<ContainersPage />);
    expect(await screen.findByRole("heading", { name: "No containers yet" }, SLOW)).toBeTruthy();
    expect(screen.getByRole("link", { name: "Templates" }).getAttribute("href")).toBe("/templates");
    const runs = screen.getAllByRole("button", { name: "Run…" });
    expect(runs).toHaveLength(2);
    await user.click(runs[1]);
    expect(await screen.findByRole("dialog", { name: "Run a Container" }, SLOW)).toBeTruthy();
  }, 30_000);
});

function OpenPull({ reference }: { reference: string }) {
  const { openPull } = useUi();
  return <button onClick={() => openPull(reference)}>Open Pull</button>;
}

function Pull({ reference }: { reference: string }) {
  const { pull } = useActivity();
  return <button onClick={() => void pull("wslc", reference)}>Pull It</button>;
}

describe("Pull and Run", () => {
  it("pulls from the Pull dialog and opens the Run dialog at once", async () => {
    const { pull, finish } = heldPull();
    const user = show(<OpenPull reference="busybox:1.37" />);
    await user.click(await screen.findByRole("button", { name: "Open Pull" }, SLOW));
    const dialog = await screen.findByRole("dialog", { name: "Pull an Image" }, SLOW);
    expect(within(dialog).getByRole("button", { name: "Pull busybox:1.37" })).toBeTruthy();
    await user.click(within(dialog).getByRole("button", { name: "Pull and Run" }));
    await waitFor(() => expect(pull).toHaveBeenCalled());
    const run = await runDialog();
    expect(within(run).getByText("busybox:1.37")).toBeTruthy();
    expect(within(run).getByText("Pulling the image. Run Container waits for it to finish.")).toBeTruthy();
    finish();
    expect(await within(run).findByText("Pulled the image.")).toBeTruthy();
  }, 30_000);

  it("runs a pulled image from the notification's Run…", async () => {
    answer("image_pull", () => Promise.resolve());
    const user = show(<Pull reference="busybox:1.37" />);
    await user.click(await screen.findByRole("button", { name: "Pull It" }, SLOW));
    await waitFor(() => expect(toastQueue.visibleToasts.map((t) => t.content.title)).toContain("Pulled busybox:1.37"));
    const action = toastQueue.visibleToasts.find((t) => t.content.title === "Pulled busybox:1.37")!.content.action as { label: string; run: () => void };
    expect(action.label).toBe("Run…");
    act(() => action.run());
    const run = await runDialog();
    expect(within(run).getByText("busybox:1.37")).toBeTruthy();
    expect(within(run).queryByText(/Pulling the image/)).toBeNull();
  }, 30_000);
});

describe("the Run dialog's More Options", () => {
  function renderRun(edit: EditTarget | null = null) {
    const user = show(<RunDialog image="nginx:1.29" edit={edit} onClose={() => {}} />, "/images");
    return { user, dialog: () => screen.findByRole("dialog", undefined, SLOW) };
  }

  it("shows a new container's Name and Ports, and keeps the rest until More Options opens", async () => {
    const { user, dialog } = renderRun();
    const d = await dialog();
    expect(within(d).getByRole("textbox", { name: "Name" })).toBeTruthy();
    expect(within(d).getByRole("button", { name: "Add Port" })).toBeTruthy();
    expect(within(d).queryByRole("button", { name: "Add Variable" })).toBeNull();
    expect(within(d).queryByRole("radiogroup", { name: "Restart policy" })).toBeNull();
    const more = within(d).getByRole("button", { name: /^More Options/ });
    expect(more.getAttribute("aria-expanded")).toBe("false");
    expect(more.textContent).toBe("More OptionsEnvironment variables, Volumes, Command, Limits, GPUs, Restart");

    await user.click(more);
    expect(more.getAttribute("aria-expanded")).toBe("true");
    expect(more.textContent).toBe("More Options");
    expect(within(d).getByRole("radiogroup", { name: "Restart policy" })).toBeTruthy();
    await user.click(within(d).getByRole("button", { name: "Add Variable" }));
    await user.type(within(d).getByRole("textbox", { name: "Variable name 1" }), "MODE");

    // Closing it keeps what was filled in, and the field stays while it's emptied again.
    await user.click(more);
    expect(more.textContent).toBe("More OptionsVolumes, Command, Limits, GPUs, Restart");
    expect(within(d).queryByRole("button", { name: "Add Volume" })).toBeNull();
    const variable = within(d).getByRole("textbox", { name: "Variable name 1" });
    await user.clear(variable);
    expect(within(d).getByRole("textbox", { name: "Variable name 1" })).toBe(variable);
  }, 30_000);

  it("opens on their own the sections an edited container uses", async () => {
    const edit: EditTarget = {
      containerId: "abc",
      running: true,
      spec: { image: "nginx:1.29", name: "web", ports: [], env: [{ key: "MODE", value: "prod" }], volumes: [], restart: "always" },
    };
    const { dialog } = renderRun(edit);
    const d = await dialog();
    expect((await within(d).findByRole("textbox", { name: "Variable name 1" }, SLOW) as HTMLInputElement).value).toBe("MODE");
    expect(within(d).getByRole("radio", { name: "Always" }).getAttribute("aria-checked")).toBe("true");
    expect(within(d).queryByRole("button", { name: "Add Volume" })).toBeNull();
    expect(within(d).getByRole("button", { name: /^More Options/ }).textContent).toBe("More OptionsVolumes, Command, Limits, GPUs");
  }, 30_000);

  it("opens the section an edit was started from", async () => {
    const edit: EditTarget = { containerId: "abc", running: false, focus: "limits", spec: { image: "nginx:1.29", name: "web", ports: [], env: [], volumes: [] } };
    const { dialog } = renderRun(edit);
    const d = await dialog();
    expect(await within(d).findByRole("textbox", { name: "CPUs" }, SLOW)).toBeTruthy();
    expect(within(d).queryByRole("button", { name: "Add Variable" })).toBeNull();
  }, 30_000);
});
