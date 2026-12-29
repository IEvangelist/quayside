// @vitest-environment jsdom
/**
 * The client Quayside injects into extension pages (src-tauri/src/extensions/quayside/sdk.js),
 * run against a stand-in for Quayside's window: the SDK's types and the client agree, and the
 * protocol does what the window's bridge expects.
 */
import { describe, expect, it } from "vitest";
import SDK from "../../../src-tauri/src/extensions/quayside/sdk.js?raw";
import { METHODS, type Quayside } from "../src/index";

interface Sent {
  quayside: string;
  v?: number;
  id?: number;
  method: string;
  params?: Record<string, unknown>;
}

/** Runs sdk.js in a page whose parent records what it sends; `deliver` sends it messages. */
function load() {
  const sent: Sent[] = [];
  const parent = { postMessage: (m: Sent) => sent.push(m) };
  const listeners: ((e: { source: unknown; data: unknown }) => void)[] = [];
  const page = {
    __QUAYSIDE__: { id: "hello", name: "Hello", version: "1.0.0" },
    parent,
    addEventListener: (type: string, f: (e: { source: unknown; data: unknown }) => void) => type === "message" && listeners.push(f),
  } as Record<string, unknown>;
  new Function("window", "document", SDK)(page, document);
  const deliver = (data: unknown, source: unknown = parent) => listeners.forEach((f) => f({ source, data }));
  return { quayside: page.quayside as Quayside, sent, deliver };
}

const settle = () => new Promise((r) => setTimeout(r, 0));

describe("the injected client", () => {
  it("says hello, takes the context and theme from the answer, then says it's ready", async () => {
    const { quayside, sent, deliver } = load();
    expect(sent[0]).toMatchObject({ quayside: "qx", v: 1, method: "hello", params: { api: 1 } });
    deliver({ quayside: "qx-reply", id: sent[0].id, result: { context: { kind: "page", page: "home" }, theme: { mode: "dark", colors: { accent: "#3b82f6" } } } });
    await quayside.ready();
    expect(quayside.context).toEqual({ kind: "page", page: "home" });
    expect(document.documentElement.style.getPropertyValue("--quayside-accent")).toBe("#3b82f6");
    expect(document.documentElement.dataset.quaysideTheme).toBe("dark");
    expect(sent.at(-1)).toMatchObject({ method: "ready" });
    expect(quayside.extension).toEqual({ id: "hello", name: "Hello", version: "1.0.0" });
  });

  it("sends every method the SDK lists, and nothing else", async () => {
    const { quayside, sent } = load();
    const calls: [string, () => Promise<unknown>][] = [
      ["containers.list", () => quayside.containers.list({ all: false })],
      ["containers.inspect", () => quayside.containers.inspect("web")],
      ["containers.start", () => quayside.containers.start("web")],
      ["containers.stop", () => quayside.containers.stop("web")],
      ["containers.restart", () => quayside.containers.restart("web")],
      ["images.list", () => quayside.images.list()],
      ["images.inspect", () => quayside.images.inspect("nginx")],
      ["logs.read", () => quayside.logs.read("web", { tail: 5 })],
      ["net.fetch", () => quayside.net.fetch("https://api.github.com/", { method: "GET" })],
      ["notify", () => quayside.notify("Hi")],
      ["navigate", () => quayside.navigate({ to: "containers" })],
      ["openExternal", () => quayside.openExternal("https://github.com")],
      ["backend.request", () => quayside.backend.request({ url: "/hello" })],
    ];
    for (const [, run] of calls) void run().catch(() => undefined);
    await settle();
    const methods = sent.slice(1).map((m) => m.method);
    expect(methods).toEqual(calls.map(([name]) => name));
    expect(new Set([...methods, "tools.result"])).toEqual(new Set(METHODS));
    expect(sent.find((m) => m.method === "logs.read")?.params).toEqual({ tail: 5, id: "web" });
    expect(sent.find((m) => m.method === "notify")?.params).toEqual({ title: "Hi" });
  });

  it("rejects with the code Quayside refused a call with, and ignores other senders", async () => {
    const { quayside, sent, deliver } = load();
    const pending = quayside.containers.restart("web");
    await settle();
    const id = sent.at(-1)!.id;
    deliver({ quayside: "qx-reply", id, result: { ok: true } }, { postMessage() {} });
    deliver({ quayside: "qx-reply", id, error: { code: "permission", message: "Hello wasn't allowed to restart a container." } });
    await expect(pending).rejects.toMatchObject({ name: "QuaysideError", code: "permission", message: "Hello wasn't allowed to restart a container." });
  });

  it("answers a tool call with its handler's result, or the failure", async () => {
    const { quayside, sent, deliver } = load();
    quayside.tools.handle("count_containers", async (args) => ({ running: 3, asked: args.state }));
    deliver({ quayside: "qx-event", event: "tool", data: { call: "c1", tool: "count_containers", args: { state: "running" }, client: "Agent" } });
    await settle();
    expect(sent.at(-1)).toMatchObject({ method: "tools.result", params: { call: "c1", ok: true, value: { running: 3, asked: "running" } } });
    deliver({ quayside: "qx-event", event: "tool", data: { call: "c2", tool: "missing", args: {} } });
    await settle();
    expect(sent.at(-1)).toMatchObject({ method: "tools.result", params: { call: "c2", ok: false, error: "Hello has no handler for its missing tool." } });
  });

  it("runs palette commands and follows the page as it moves", async () => {
    const { quayside, deliver } = load();
    let ran = 0;
    quayside.commands.handle("greet", () => void ran++);
    const seen: unknown[] = [];
    quayside.onContext((c) => seen.push(c));
    deliver({ quayside: "qx-event", event: "command", data: { command: "greet" } });
    deliver({ quayside: "qx-event", event: "context", data: { kind: "tab", tab: "greeting", target: "container", id: "1", name: "web" } });
    await settle();
    expect(ran).toBe(1);
    expect(seen).toEqual([{ kind: "tab", tab: "greeting", target: "container", id: "1", name: "web" }]);
  });
});
