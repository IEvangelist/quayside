// window.quayside for a Quayside extension. Every call goes to Quayside's window through
// postMessage, and Quayside checks it against what the extension was granted before it runs.
// Served by src-tauri/src/extensions/quayside/server.rs, which puts window.__QUAYSIDE__ in front
// of this file. packages/extension-sdk types this API: keep the two in step.
(() => {
  if (window.quayside) return;
  const info = window.__QUAYSIDE__ || { id: "", name: "", version: "" };
  const host = window.parent;
  const API = 1;
  let next = 1;
  const pending = new Map();
  const tools = new Map();
  const commands = new Map();
  const listeners = { context: new Set(), theme: new Set() };
  let context = { kind: "page", page: null };
  let theme = { mode: "light", colors: {} };
  let markReady = () => {};
  const ready = new Promise((resolve) => (markReady = resolve));

  class QuaysideError extends Error {
    constructor(code, message) {
      super(message);
      this.name = "QuaysideError";
      this.code = code;
    }
  }

  const post = (message) => host.postMessage({ quayside: "qx", v: API, ...message }, "*");
  const call = (method, params) =>
    new Promise((resolve, reject) => {
      const id = next++;
      pending.set(id, { resolve, reject });
      post({ id, method, params: params ?? {} });
    });

  // Quayside's colors as CSS variables, so a page can look like the rest of the app.
  const applyTheme = (t) => {
    theme = t || theme;
    const root = document.documentElement;
    root.style.colorScheme = theme.mode;
    root.dataset.quaysideTheme = theme.mode;
    for (const [name, value] of Object.entries(theme.colors || {})) root.style.setProperty(`--quayside-${name}`, value);
  };

  const answerTool = async (data) => {
    const handler = tools.get(data.tool);
    let reply;
    try {
      if (!handler) throw new Error(`${info.name} has no handler for its ${data.tool} tool.`);
      const value = await handler(data.args || {}, { client: data.client || "" });
      reply = { call: data.call, ok: true, value: value === undefined ? null : value };
    } catch (e) {
      reply = { call: data.call, ok: false, error: String(e && e.message ? e.message : e) };
    }
    call("tools.result", reply).catch(() => {});
  };

  window.addEventListener("message", (event) => {
    if (event.source !== host) return;
    const m = event.data;
    if (!m || typeof m !== "object") return;
    if (m.quayside === "qx-reply") {
      const p = pending.get(m.id);
      if (!p) return;
      pending.delete(m.id);
      if (m.error) p.reject(new QuaysideError(m.error.code || "failed", m.error.message || "The call failed."));
      else p.resolve(m.result);
      return;
    }
    if (m.quayside !== "qx-event") return;
    const data = m.data || {};
    if (m.event === "context") {
      context = data;
      listeners.context.forEach((f) => f(data));
    } else if (m.event === "theme") {
      applyTheme(data);
      listeners.theme.forEach((f) => f(theme));
    } else if (m.event === "tool") {
      void answerTool(data);
    } else if (m.event === "command") {
      const handler = commands.get(data.command);
      if (handler) Promise.resolve().then(handler).catch((e) => console.error(e));
    }
  });

  const quayside = {
    apiVersion: API,
    extension: Object.freeze({ id: info.id, name: info.name, version: info.version }),
    get context() {
      return context;
    },
    get theme() {
      return theme;
    },
    ready: () => ready,
    onContext: (f) => (listeners.context.add(f), () => listeners.context.delete(f)),
    onTheme: (f) => (listeners.theme.add(f), () => listeners.theme.delete(f)),
    containers: {
      list: (options = {}) => call("containers.list", options),
      inspect: (id) => call("containers.inspect", { id }),
      start: (id) => call("containers.start", { id }),
      stop: (id) => call("containers.stop", { id }),
      restart: (id) => call("containers.restart", { id }),
    },
    images: {
      list: () => call("images.list"),
      inspect: (ref) => call("images.inspect", { ref }),
    },
    logs: {
      read: (id, options = {}) => call("logs.read", { ...options, id }),
    },
    net: {
      fetch: (url, init = {}) => call("net.fetch", { ...init, url: String(url) }),
    },
    notify: (notice) => call("notify", typeof notice === "string" ? { title: notice } : notice),
    navigate: (target) => call("navigate", target),
    openExternal: (url) => call("openExternal", { url: String(url) }),
    backend: {
      request: (request) => call("backend.request", request),
    },
    tools: {
      handle: (name, handler) => (tools.set(name, handler), () => tools.delete(name)),
    },
    commands: {
      handle: (id, handler) => (commands.set(id, handler), () => commands.delete(id)),
    },
    QuaysideError,
  };
  Object.defineProperty(window, "quayside", { value: Object.freeze(quayside), enumerable: true });

  // The window answers hello with where the page shows and the theme. Ready follows the page's own
  // scripts, so the handlers they register are there before Quayside sends a tool call.
  call("hello", { api: API }).then(
    (r) => {
      if (r && r.context) context = r.context;
      applyTheme(r && r.theme);
      const done = () => {
        post({ method: "ready" });
        markReady();
      };
      if (document.readyState === "complete") done();
      else window.addEventListener("load", done, { once: true });
    },
    () => markReady(),
  );
})();
