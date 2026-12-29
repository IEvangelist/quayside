// @vitest-environment jsdom
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useRef } from "react";
import { MemoryRouter, useLocation } from "react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { FrameContext, QuaysideExtension, Review } from "../lib/quaysideExtensions";

/**
 * The window's side of an extension page's calls (src/components/extensions/Frame.tsx): only its
 * frame is listened to, each call goes to the backend with the origin it really came from (the
 * backend refuses the wrong one and records it), and replies go only to the extension's origin.
 */

const state = vi.hoisted(() => ({
  calls: [] as { cmd: string; args: Record<string, unknown> }[],
  answers: {} as Record<string, (args: Record<string, unknown>) => unknown>,
  notify: vi.fn(),
}));

vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
vi.mock("../lib/api", async (original) => ({
  ...(await original<typeof import("../lib/api")>()),
  call: async (cmd: string, args: Record<string, unknown> = {}) => {
    state.calls.push({ cmd, args });
    const answer = state.answers[cmd];
    return answer ? answer(args) : null;
  },
}));
vi.mock("../lib/engine", () => ({ useActiveKind: () => "docker" }));
vi.mock("../lib/activity", async (original) => ({
  ...(await original<typeof import("../lib/activity")>()),
  useActivity: () => ({ notify: state.notify }),
}));

const { useFrameBridge } = await import("../components/extensions/Frame");
const { ReviewDialog } = await import("../components/extensions/Review");

const ORIGIN = "http://hello.localhost:5123";
const hello: QuaysideExtension = {
  manifest: {
    manifestVersion: 1,
    id: "hello",
    name: "Hello",
    version: "1.0.0",
    publisher: "Quayside samples",
    ui: { entry: "index.html" },
    permissions: ["containers:read", "notifications"],
    contributes: { pages: [{ id: "home", title: "Hello" }], tabs: [], commands: [], tools: [] },
  },
  source: { kind: "folder", path: "C:\\src\\hello" },
  granted: ["containers:read", "notifications"],
  enabled: true,
  installedMs: 1,
  updatedMs: 1,
  problems: [],
  more: [],
};

function Harness({ context, onReady }: { context: FrameContext; onReady?: () => void }) {
  const frame = useRef<HTMLIFrameElement>(null);
  useFrameBridge(frame, hello, { url: `${ORIGIN}/index.html`, origin: ORIGIN }, context, onReady);
  const where = useLocation();
  return (
    <>
      <iframe ref={frame} title="Hello" />
      <output data-testid="where">{where.pathname}</output>
    </>
  );
}

function show(context: FrameContext = { kind: "page", page: "home" }, onReady?: () => void) {
  const view = render(
    <MemoryRouter initialEntries={["/ext/hello/home"]}>
      <Harness context={context} onReady={onReady} />
    </MemoryRouter>,
  );
  const win = (screen.getByTitle("Hello") as HTMLIFrameElement).contentWindow!;
  const posted = vi.spyOn(win, "postMessage").mockImplementation(() => {});
  const send = (data: unknown, origin = ORIGIN, source: Window = win) => act(() => void window.dispatchEvent(new MessageEvent("message", { data, origin, source })));
  return { view, win, posted, send };
}

afterEach(() => {
  cleanup();
  state.calls.length = 0;
  state.answers = {};
  state.notify.mockReset();
});

describe("an extension page's calls", () => {
  it("go to the backend with the origin they came from, and the answer goes only to the extension's origin", async () => {
    state.answers.qext_call = (a) => (a.method === "containers.list" ? [{ name: "shop-web-1" }] : null);
    const { posted, send } = show();
    send({ quayside: "qx", id: 4, method: "containers.list", params: { all: false } });
    await waitFor(() => expect(posted).toHaveBeenCalled());
    expect(state.calls).toEqual([{ cmd: "qext_call", args: { engine: "docker", id: "hello", origin: ORIGIN, method: "containers.list", params: { all: false } } }]);
    expect(posted).toHaveBeenCalledWith({ quayside: "qx-reply", id: 4, result: [{ name: "shop-web-1" }] }, ORIGIN);
  });

  it("from the wrong origin reach the backend as they are, and its refusal goes back as the page's error", async () => {
    state.answers.qext_call = (a) => {
      if (a.origin !== ORIGIN) throw { code: "origin", message: `Quayside refused a call for Hello from ${String(a.origin)}: its calls come only from ${ORIGIN}.` };
      return null;
    };
    const { posted, send } = show();
    send({ quayside: "qx", id: 9, method: "containers.list", params: {} }, "http://evil.example");
    await waitFor(() => expect(posted).toHaveBeenCalled());
    expect(state.calls[0].args.origin).toBe("http://evil.example");
    expect(posted).toHaveBeenCalledWith(
      { quayside: "qx-reply", id: 9, error: { code: "origin", message: `Quayside refused a call for Hello from http://evil.example: its calls come only from ${ORIGIN}.` } },
      ORIGIN,
    );
  });

  it("are refused by the backend when a permission is missing, with what it needs", async () => {
    state.answers.qext_call = () => {
      throw { code: "permission", message: "Hello wasn't allowed to restart a container: that needs containers:act, which it wasn't granted." };
    };
    const { posted, send } = show();
    send({ quayside: "qx", id: 2, method: "containers.restart", params: { id: "web" } });
    await waitFor(() => expect(posted).toHaveBeenCalled());
    expect(posted.mock.calls[0][0]).toEqual({ quayside: "qx-reply", id: 2, error: { code: "permission", message: "Hello wasn't allowed to restart a container: that needs containers:act, which it wasn't granted." } });
  });

  it("from anything but its own frame are ignored", async () => {
    const { posted, send } = show();
    send({ quayside: "qx", id: 1, method: "containers.list" }, ORIGIN, window);
    send({ quayside: "dd", id: 1, method: "exec" });
    await new Promise((done) => setTimeout(done, 20));
    expect(state.calls).toEqual([]);
    expect(posted).not.toHaveBeenCalled();
  });

  it("start with hello, answered here with where the page shows and the theme, and ready", async () => {
    const ready = vi.fn();
    const { posted, send } = show({ kind: "tab", tab: "greeting", target: "container", id: "4f2a", name: "shop-web-1" }, ready);
    send({ quayside: "qx", id: 1, method: "hello", params: { api: 1 } });
    send({ quayside: "qx", method: "ready" });
    expect(state.calls).toEqual([]);
    expect(ready).toHaveBeenCalledOnce();
    const reply = posted.mock.calls[0][0] as { result: { context: unknown; theme: { mode: string; colors: Record<string, string> } } };
    expect(reply.result.context).toEqual({ kind: "tab", tab: "greeting", target: "container", id: "4f2a", name: "shop-web-1" });
    expect(["light", "dark"]).toContain(reply.result.theme.mode);
    expect(posted.mock.calls[0][1]).toBe(ORIGIN);
  });

  it("to notify and navigate are carried out by the window once allowed, a notification saying whose it is", async () => {
    state.answers.qext_call = (a) => (a.method === "notify" ? { title: "Hello to 3 containers", body: "web, api and db.", tone: "ok" } : { route: "/containers/web" });
    const { posted, send } = show();
    send({ quayside: "qx", id: 1, method: "notify", params: { title: "Hello to 3 containers" } });
    await waitFor(() => expect(state.notify).toHaveBeenCalled());
    expect(state.notify).toHaveBeenCalledWith({ tone: "ok", title: "Hello to 3 containers", description: "web, api and db. · From the Hello extension" }, "info");
    send({ quayside: "qx", id: 2, method: "navigate", params: { to: "container", id: "web" } });
    await waitFor(() => expect(screen.getByTestId("where").textContent).toBe("/containers/web"));
    expect(posted).toHaveBeenCalledTimes(2);
  });

  it("are told when where the page shows changes", () => {
    const { view, posted } = show({ kind: "tab", tab: "greeting", target: "container", id: "1", name: "web" });
    view.rerender(
      <MemoryRouter>
        <Harness context={{ kind: "tab", tab: "greeting", target: "container", id: "2", name: "api" }} />
      </MemoryRouter>,
    );
    expect(posted).toHaveBeenCalledWith({ quayside: "qx-event", event: "context", data: { kind: "tab", tab: "greeting", target: "container", id: "2", name: "api" } }, ORIGIN);
  });
});

const update: Review = {
  manifest: { ...hello.manifest, version: "1.1.0", permissions: ["containers:act", "containers:read", "notifications"] },
  source: { kind: "folder", path: "C:\\src\\hello" },
  permissions: [
    { permission: "containers:act", kind: "act", text: "Start, stop and restart your containers", new: true },
    { permission: "containers:read", kind: "read", text: "See your containers", new: false },
    { permission: "notifications", kind: "notify", text: "Show notifications", new: false },
  ],
  replaces: "1.0.0",
  more: ["containers:act"],
  backend: null,
  signature: null,
  toolBytes: 0,
};

describe("the review", () => {
  it("marks what an update asks for that wasn't granted, with Cancel focused", async () => {
    const closed = vi.fn();
    render(<ReviewDialog review={update} onClose={closed} />);
    const dialog = await screen.findByRole("alertdialog", { name: "Allow what Hello 1.1.0 asks for?" });
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Cancel" }));
    const added = dialog.querySelectorAll(".qext-perm[data-new]");
    expect(added).toHaveLength(1);
    expect(added[0].textContent).toContain("Start, stop and restart your containers");
    expect(added[0].textContent).toContain("New");
    expect(dialog.textContent).toContain("C:\\src\\hello");
    await userEvent.click(screen.getByRole("button", { name: "Allow and Update" }));
    expect(closed).toHaveBeenCalledWith(true);
  });

  it("says who signed an image, and warns when its signature didn't verify", async () => {
    const image: Review = {
      ...update,
      replaces: null,
      more: [],
      manifest: { ...update.manifest, version: "1.2.0" },
      source: { kind: "image", image: "ghcr.io/acme/hello:1.2.0", digest: "sha256:4b8f0b2c1a9e7d6c5b4a39281706f5e4d3c2b1a09f8e7d6c5b4a392817060f5e" },
      permissions: update.permissions.map((p) => ({ ...p, new: false })),
      signature: { reference: "ghcr.io/acme/hello:1.2.0", digest: "sha256:4b8f", verdict: "failed", summary: "Not signed by the expected signer", reason: "It's signed by someone else.", publisher: null, signers: [], provenance: null, attached: [], signatures: 1, checkedMs: 1 },
    };
    const closed = vi.fn();
    render(<ReviewDialog review={image} onClose={closed} />);
    const dialog = await screen.findByRole("alertdialog", { name: "Install Hello 1.2.0?" });
    expect(dialog.textContent).toContain("Didn't verify");
    expect(dialog.textContent).toContain("Not signed by the expected signer");
    expect(screen.getByRole("note").textContent).toContain("It's signed by someone else.");
    expect(dialog.querySelectorAll(".qext-perm[data-new]")).toHaveLength(0);
    await userEvent.keyboard("{Escape}");
    expect(closed).toHaveBeenCalledWith(false);
  });
});
