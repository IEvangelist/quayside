// @vitest-environment jsdom
/**
 * New Dockerfile over the demo's starters (demo/fixtures/features/dockerfile-new.ts): the starter
 * for what Quayside found comes first and is chosen, Create writes it with its .dockerignore unless
 * that's unticked, a name the folder has offers Open It, and Escape closes the dialog from its
 * folder field.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import type { DockerfileCheck } from "../lib/craft";

const CATALOG = "C:\\src\\catalog";

beforeAll(async () => {
  document.documentElement.dataset.platform = "windows";
  vi.stubGlobal("ResizeObserver", class {
    observe() {}
    unobserve() {}
    disconnect() {}
  });
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
  Element.prototype.scrollIntoView = () => {};
  const { installMocks } = await import("../../demo/fixtures/mock");
  installMocks({ log: true });
  await import("../components/NewDockerfileDialog");
}, 60_000);

afterEach(cleanup);
afterAll(() => vi.unstubAllGlobals());

const sent = (cmd: string) => (window.__quaysideIpc ?? []).filter((c) => c.cmd === cmd);

async function dialog(folder: string | null) {
  const { NewDockerfileDialog } = await import("../components/NewDockerfileDialog");
  const { ActivityProvider } = await import("../lib/activity");
  const { PreferencesProvider } = await import("../lib/preferences");
  const { NEW_DOCKERFILE_KEY } = await import("../lib/dockerfileStarters");
  localStorage.removeItem(NEW_DOCKERFILE_KEY);
  const done = { onClose: vi.fn(), onCreated: vi.fn<(check: DockerfileCheck) => void>(), onOpen: vi.fn<(path: string) => void>() };
  const wrap = (children: ReactNode) => (
    <PreferencesProvider>
      <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
        <MemoryRouter>
          <ActivityProvider>{children}</ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>
  );
  render(wrap(<NewDockerfileDialog folder={folder} {...done} />));
  return { ...done, view: within(await screen.findByRole("dialog", { name: "New Dockerfile" }, { timeout: 10_000 })) };
}

const radio = (view: ReturnType<typeof within>, name: RegExp) => view.getByRole("radio", { name }) as HTMLInputElement;

describe("New Dockerfile", () => {
  it("starts from what Quayside found in the folder, and creates it with its .dockerignore unless that's unticked", async () => {
    const user = userEvent.setup();
    const { view, onCreated } = await dialog("C:\\src\\platform\\api");
    await waitFor(() => expect(radio(view, /^Go\s*Found in api/).checked).toBe(true), { timeout: 10_000 });
    expect(view.getByRole("textbox", { name: "File name" })).toHaveProperty("value", "Dockerfile");
    expect(view.getByText("Creates Dockerfile and .dockerignore in api.")).toBeTruthy();
    await user.click(view.getByRole("checkbox", { name: /Add a \.dockerignore too/ }));
    expect(view.getByText("Creates Dockerfile in api.")).toBeTruthy();
    await user.click(view.getByRole("button", { name: "Create" }));
    await waitFor(() => expect(onCreated).toHaveBeenCalledOnce());
    const [call] = sent("craft_dockerfile_create");
    expect(call.args).toMatchObject({ folder: "C:\\src\\platform\\api", name: "Dockerfile", dockerignore: null });
    expect(String(call.args.text)).toContain("FROM golang:1.27 AS build");
    expect(onCreated.mock.calls[0][0].path).toBe("C:\\src\\platform\\api\\Dockerfile");
  }, 30_000);

  it("names a second Dockerfile after its starter, and offers to open one the folder has", async () => {
    const user = userEvent.setup();
    const { view, onOpen } = await dialog("C:\\src\\platform\\api");
    const name = view.getByRole("textbox", { name: "File name" }) as HTMLInputElement;
    await waitFor(() => expect(name.value).toBe("Dockerfile.go"), { timeout: 10_000 });
    expect(view.getByText("The folder has Dockerfile already.")).toBeTruthy();
    await user.click(radio(view, /^Python/));
    expect(name.value).toBe("Dockerfile.python");
    await user.clear(name);
    await user.type(name, "dockerfile");
    expect(view.getByText("api already has a file named dockerfile.")).toBeTruthy();
    await user.click(view.getByRole("button", { name: "Open It" }));
    expect(onOpen).toHaveBeenCalledWith("C:\\src\\platform\\api\\Dockerfile");
  }, 30_000);

  it("closes on Escape from its folder field", async () => {
    const user = userEvent.setup();
    const { view, onClose } = await dialog(null);
    const folder = view.getByRole("textbox", { name: "Folder" });
    await user.click(folder);
    await user.keyboard("{Escape}");
    expect(onClose).toHaveBeenCalled();
  }, 30_000);

  it("reads a typed folder only once it's a full path", async () => {
    const user = userEvent.setup();
    const { view } = await dialog(null);
    const before = sent("craft_dockerfile_starters").length;
    const folder = view.getByRole("textbox", { name: "Folder" });
    await user.type(folder, "src\\app");
    await user.tab();
    expect(await view.findByText("Type the folder's full path, or choose it with Choose Folder….")).toBeTruthy();
    expect(sent("craft_dockerfile_starters").slice(before).filter((c) => c.args.folder)).toEqual([]);
    await user.clear(folder);
    await user.type(folder, `${CATALOG}{Enter}`);
    await waitFor(() => expect(radio(view, /^Express on Node\.js/).checked).toBe(true), { timeout: 10_000 });
    expect(sent("craft_dockerfile_starters").at(-1)?.args).toEqual({ folder: CATALOG });
  }, 30_000);
});
