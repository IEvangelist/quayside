// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers, type Handler } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import { DebugChooser, DebugTools } from "../components/DebugShell";
import type { DebugOptions, DebugRequest, DebugSession } from "../lib/debugShell";

beforeAll(() => {
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
  installMocks();
});

const original = { ...handlers };
afterEach(() => {
  cleanup();
  Object.assign(handlers, original);
});

function answer(command: string, handler: Handler) {
  const spy = vi.fn(handler);
  handlers[command] = spy;
  return spy;
}

const TOOLBOX_ON = ["docker", "podman"] as const;
const COPY_ON = ["wslc", "docker", "podman", "apple"] as const;

function options(over: Partial<DebugOptions> = {}): DebugOptions {
  return {
    running: true,
    platform: "linux/amd64",
    ways: [
      { strategy: "toolbox", engines: [...TOOLBOX_ON], support: "available" },
      { strategy: "copy", engines: [...COPY_ON], support: "available" },
    ],
    recommended: "toolbox",
    copyBytes: 1_214_736,
    copyDir: "/.quayside-debug",
    ...over,
  };
}

function renderChooser(props: { noShell?: boolean; onUseShell?: () => void } = {}) {
  const onOpen = vi.fn<(request: DebugRequest) => void>();
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <QueryClientProvider client={client}>
      <DebugChooser engine="docker" containerId="f00dfeed" containerName="rates-api" noShell={props.noShell ?? true} isVisible initial={null} onOpen={onOpen} onUseShell={props.onUseShell} />
    </QueryClientProvider>,
  );
  return { onOpen };
}

describe("the debug shell chooser", () => {
  it("offers a toolbox first where the engine can run one, saying where each way works", async () => {
    const asked = answer("container_debug_options", () => options());
    const { onOpen } = renderChooser();
    expect(screen.getByRole("heading", { name: "This image has no shell" })).toBeTruthy();
    const toolbox = await screen.findByRole("radio", { name: /^Toolbox/ });
    expect((toolbox as HTMLInputElement).checked).toBe(true);
    await waitFor(() => expect(document.activeElement).toBe(toolbox));
    expect(screen.getByText("Works on Docker Engine and Podman.")).toBeTruthy();
    expect(screen.getByText("Works on every Linux engine.")).toBeTruthy();
    expect(screen.getByText(/Leaves the container untouched; its files are at \/target\./)).toBeTruthy();
    expect(screen.getByText(/Copies BusyBox \(1\.2 MB\) into rates-api at \/\.quayside-debug/)).toBeTruthy();
    await userEvent.click(screen.getByRole("radio", { name: /netshoot/ }));
    await userEvent.click(screen.getByRole("button", { name: "Open Debug Shell" }));
    expect(onOpen).toHaveBeenCalledWith({ strategy: "toolbox", toolbox: "netshoot" });
    expect(asked).toHaveBeenCalledTimes(1);
    expect(asked.mock.calls[0][0]).toMatchObject({ engine: "docker", id: "f00dfeed" });
  });

  it("disables a way that can't work, with the reason, and opens the other", async () => {
    answer("container_debug_options", () =>
      options({
        ways: [
          { strategy: "toolbox", engines: [...TOOLBOX_ON], support: "unsupported", reason: "WSL Containers can't start a container inside another one's processes (wslc run has no --pid), so use Copy In." },
          { strategy: "copy", engines: [...COPY_ON], support: "available" },
        ],
        recommended: "copy",
      }),
    );
    const { onOpen } = renderChooser();
    const toolbox = await screen.findByRole("radio", { name: /^Toolbox/ });
    expect((toolbox as HTMLInputElement).disabled).toBe(true);
    expect(screen.getByText(/wslc run has no --pid/)).toBeTruthy();
    expect((screen.getByRole("radio", { name: /^Copy In/ }) as HTMLInputElement).checked).toBe(true);
    expect(screen.queryByRole("radiogroup", { name: "Toolbox image" })).toBeNull();
    expect(screen.getAllByText("Recommended")).toHaveLength(1);
    await userEvent.click(screen.getByRole("button", { name: "Open Debug Shell" }));
    expect(onOpen).toHaveBeenCalledWith({ strategy: "copy", toolbox: "busybox" });
  });

  it("keeps Open Debug Shell off when nothing works here, and reads the heading out instead", async () => {
    answer("container_debug_options", () =>
      options({
        ways: [
          { strategy: "toolbox", engines: [...TOOLBOX_ON], support: "unsupported", reason: "No toolbox here." },
          { strategy: "copy", engines: [...COPY_ON], support: "unsupported", reason: "rates-api's root folder is read-only." },
        ],
        recommended: null,
      }),
    );
    renderChooser();
    await screen.findByText(/root folder is read-only/);
    expect((screen.getByRole("button", { name: "Open Debug Shell" }) as HTMLButtonElement).disabled).toBe(true);
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("heading", { name: "This image has no shell" })));
  });

  it("goes back to the container's own shell when asked for a debug shell it doesn't need", async () => {
    answer("container_debug_options", () => options());
    const onUseShell = vi.fn();
    renderChooser({ noShell: false, onUseShell });
    expect(screen.getByRole("heading", { name: "Open a debug shell in rates-api" })).toBeTruthy();
    await userEvent.click(await screen.findByRole("button", { name: "Use the Container's Shell" }));
    expect(onUseShell).toHaveBeenCalledTimes(1);
  });

  it("says when the container can't be checked, and tries again", async () => {
    let calls = 0;
    answer("container_debug_options", () => (++calls === 1 ? Promise.reject({ code: "command", message: "No such container: rates-api", detail: null }) : options()));
    renderChooser();
    expect(await screen.findByText("Couldn't check this container")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Try Again" }));
    expect(await screen.findByRole("radio", { name: /^Toolbox/ })).toBeTruthy();
  });

  it("leaves focus where the person moved it while the container was checked", async () => {
    let reply: (value: DebugOptions) => void = () => {};
    answer("container_debug_options", () => new Promise<DebugOptions>((resolve) => (reply = resolve)));
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <QueryClientProvider client={client}>
        <button>Logs</button>
        <DebugChooser engine="docker" containerId="f00dfeed" containerName="rates-api" noShell isVisible initial={null} onOpen={vi.fn()} />
      </QueryClientProvider>,
    );
    const logs = screen.getByRole("button", { name: "Logs" });
    act(() => logs.focus());
    await act(async () => reply(options()));
    expect(await screen.findByRole("radio", { name: /^Toolbox/ })).toBeTruthy();
    expect(document.activeElement).toBe(logs);
  });
});

describe("the Tools popover", () => {
  const session = (over: Partial<DebugSession>): DebugSession => ({ strategy: "toolbox", toolbox: "busybox", filesAt: "/target", toolsAt: null, tools: "BusyBox 1.37", prepareMs: 400, ...over });

  it("lists BusyBox's tools by what they're for", async () => {
    render(<DebugTools session={session({})} />);
    await userEvent.click(screen.getByRole("button", { name: "Tools" }));
    const dialog = await screen.findByRole("dialog", { name: "Tools in BusyBox 1.37" });
    expect(within(dialog).getByText("Processes")).toBeTruthy();
    expect(within(dialog).getByText("netstat")).toBeTruthy();
    expect(within(dialog).getByText(/The container's processes show in ps/)).toBeTruthy();
    expect(within(dialog).getByText("busybox --list")).toBeTruthy();
  });

  it("lists netshoot's network tools, and says Copy In's are on PATH", async () => {
    const { unmount } = render(<DebugTools session={session({ toolbox: "netshoot", tools: "netshoot 0.17" })} />);
    await userEvent.click(screen.getByRole("button", { name: "Tools" }));
    expect(within(await screen.findByRole("dialog", { name: "Tools in netshoot 0.17" })).getByText("tcpdump")).toBeTruthy();
    unmount();
    render(<DebugTools session={session({ strategy: "copy", toolbox: null, filesAt: "/", toolsAt: "/.quayside-debug", tools: "BusyBox 1.37.0" })} />);
    await userEvent.click(screen.getByRole("button", { name: "Tools" }));
    expect(within(await screen.findByRole("dialog", { name: "Tools in BusyBox 1.37.0" })).getByText(/on PATH after the container's own programs/)).toBeTruthy();
  });
});
