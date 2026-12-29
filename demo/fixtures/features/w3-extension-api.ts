/**
 * Quayside's own extensions (docs/specs/w3-extension-api.md). Hello, the sample in
 * samples/extension-hello, is installed in dev mode from a folder, and Log Lens from an image. Their
 * frames are blob: pages that share the demo's origin, built from the sample's own files and the
 * real sdk.js, so flows drive the same page and client an extension author ships.
 *
 * `qext_call` stands in for the bridge (src-tauri/src/extensions/quayside/bridge.rs): it checks the
 * origin a call came from and the permission its method needs, answers from the demo's world, and
 * records each call in the call log. `?flags=quayside-extensions` turns the feature on.
 */
import type { EngineErrorPayload } from "../../../src/lib/api";
import type { Call } from "../../../src/lib/diagnostics";
import type { FeaturesView } from "../../../src/lib/features";
import type { TrustReport } from "../../../src/lib/imageUpdates";
import type { Asked, CallError, Frame, Manifest, PermissionKind, Prepared, QuaysideExtension, Review, Source } from "../../../src/lib/quaysideExtensions";
import helloHtml from "../../../samples/extension-hello/index.html?raw";
import helloCss from "../../../samples/extension-hello/style.css?raw";
import helloJs from "../../../samples/extension-hello/main.js?raw";
import helloIcon from "../../../samples/extension-hello/icon.svg?raw";
import helloManifestText from "../../../samples/extension-hello/quayside-extension.json?raw";
import sdk from "../../../src-tauri/src/extensions/quayside/sdk.js?raw";
import { installed as dockerExtensions } from "../extensions";
import { recordCall } from "../more";
import { internals, job, sender, timeline, type Handler } from "../plumbing";
import { containerInspect, containerList, onLinux, onMac, scenario } from "../world";
import { handlers as flagHandlers, type DemoFlag } from "./w0-flags-policy";

const id = "w3-extension-api";
export const scenarios = {
  [`${id}-empty`]: "Nothing installed yet: no Quayside or Docker Desktop extensions",
  [`${id}-update`]: "Hello's folder changed and its 1.1.0 asks to start, stop and restart containers, which waits for review",
  [`${id}-problems`]: "Hello's folder has two mistakes in quayside-extension.json, so it runs as it was",
  [`${id}-disabled`]: "Hello is installed but turned off",
};
const is = (name: string) => scenario === `${id}-${name}`;

export const flags: DemoFlag[] = [
  {
    id: "quayside-extensions",
    title: "Quayside extensions",
    summary: "Runs extensions built for Quayside, each with only the permissions you grant it, and lets you build your own from a folder.",
    effects: [
      { kind: "downloads", text: "Pulls the extension images you install" },
      { kind: "listens", text: "Serves extension pages on 127.0.0.1 and [::1]" },
      { kind: "changes", text: "Runs their code in an isolated frame" },
    ],
    docs: "extension-api",
  },
];

// The empty state has no Docker Desktop extensions either, so the page shows what to install.
if (is("empty")) dockerExtensions.splice(0);

const MIN = 60_000;
const DAY = 86_400_000;
const now = Date.now();
/** On as Labs has it now: `?flags=`, then whatever Labs or a policy changed since. */
const on = () => (flagHandlers.features_list({}) as FeaturesView).features.some((f) => f.id === "quayside-extensions" && f.active);
const sep = onMac || onLinux ? "/" : "\\";
const home = onMac ? "/Users/dev" : onLinux ? "/home/dev" : "C:\\Users\\dev";
const HELLO_DIR = [home, "src", "extension-hello"].join(sep);

// ───────────── Manifests, as the backend reads them ─────────────

const FETCH = "network:fetch:";
/** Each permission once and sorted, with `network:fetch:` split into one per host, as manifest.rs keeps them. */
function permissions(list: string[]): string[] {
  const out = new Set<string>();
  for (const p of list) {
    if (p.startsWith(FETCH)) for (const host of p.slice(FETCH.length).split(",")) out.add(`${FETCH}${host.trim()}`);
    else out.add(p);
  }
  return [...out].sort();
}

const EMPTY_INPUT = { type: "object", properties: {}, additionalProperties: false };

function normalize(raw: Record<string, unknown>): Manifest {
  const m = raw as unknown as Manifest & { $schema?: string };
  const contributes = (m.contributes ?? {}) as Partial<Manifest["contributes"]>;
  return {
    manifestVersion: m.manifestVersion,
    id: m.id,
    name: m.name,
    version: m.version,
    publisher: m.publisher,
    ...(m.description ? { description: m.description } : {}),
    ...(m.icon ? { icon: m.icon } : {}),
    ui: m.ui,
    permissions: permissions(m.permissions ?? []),
    contributes: {
      pages: contributes.pages ?? [],
      tabs: contributes.tabs ?? [],
      commands: contributes.commands ?? [],
      tools: (contributes.tools ?? []).map((t) => ({ ...t, input: t.input ?? EMPTY_INPUT })),
    },
  };
}

const hello = normalize(JSON.parse(helloManifestText));
const helloNext: Manifest = { ...hello, version: "1.1.0", permissions: permissions([...hello.permissions, "containers:act"]) };

const logLens: Manifest = {
  manifestVersion: 1,
  id: "log-lens",
  name: "Log Lens",
  version: "1.2.0",
  publisher: "Quayside samples",
  description: "Groups a container's log lines by their pattern, so the one line that's new stands out.",
  ui: { entry: "index.html" },
  permissions: ["containers:read", "logs:read"],
  contributes: { pages: [], tabs: [{ id: "patterns", title: "Patterns", for: "container" }], commands: [], tools: [] },
};

const portNotes: Manifest = {
  manifestVersion: 1,
  id: "port-notes",
  name: "Port Notes",
  version: "1.2.0",
  publisher: "Quayside samples",
  description: "Keeps a note on each port your containers publish, and lets agents read and add them.",
  ui: { entry: "index.html" },
  permissions: ["containers:read", "mcp:tools", "notifications"],
  contributes: {
    pages: [{ id: "notes", title: "Port Notes" }],
    tabs: [],
    commands: [],
    tools: [
      { name: "list_port_notes", title: "List Port Notes", description: "The note on each published port.", effect: "read", input: EMPTY_INPUT },
      {
        name: "add_port_note",
        title: "Add a Port Note",
        description: "Adds a note to a published port.",
        effect: "change",
        input: { type: "object", properties: { port: { type: "integer" }, note: { type: "string" } }, required: ["port", "note"], additionalProperties: false },
      },
    ],
  },
};

const PROBLEMS = [
  { path: "contributes.tools[0].effect", message: 'effect is read, change or destroy, not "write".' },
  { path: "permissions[5]", message: "Quayside has no permission containers:write. Did you mean containers:act?" },
];

function entry(manifest: Manifest, source: Source, extra: Partial<QuaysideExtension> = {}): QuaysideExtension {
  return { manifest, source, granted: manifest.permissions, enabled: true, installedMs: now - 3 * DAY, updatedMs: now - 40 * MIN, problems: [], more: [], ...extra };
}

let list: QuaysideExtension[] = is("empty")
  ? []
  : [
      entry(hello, { kind: "folder", path: HELLO_DIR }, {
        enabled: !is("disabled"),
        problems: is("problems") ? PROBLEMS : [],
        ...(is("update") ? { pending: helloNext, more: ["containers:act"] } : {}),
      }),
      entry(logLens, { kind: "image", image: "ghcr.io/quayside-samples/log-lens:1.2.0", digest: "sha256:4b8f0b2c1a9e7d6c5b4a39281706f5e4d3c2b1a09f8e7d6c5b4a392817060f5e" }, { installedMs: now - 9 * DAY, updatedMs: now - 9 * DAY }),
    ];

const emit = (event: string, payload: unknown) => void internals().invoke("plugin:event|emit", { event, payload });
const changed = () => emit("qext://changed", null);
const fail = (code: EngineErrorPayload["code"], message: string): EngineErrorPayload => ({ code, message, detail: null });
const off = () => fail("unsupported", "Quayside extensions are off. Turn them on in Settings > Labs.");
const find = (extId: string) => list.find((e) => e.manifest.id === extId);
const missing = (extId: string) => fail("invalidInput", `No extension named ${extId} is installed.`);

// ───────────── The review ─────────────

function plural(n: number, one: string, many: string) {
  return n === 1 ? `1 ${one}` : `${n} ${many}`;
}

/** A permission in words, as install.rs describes it. */
function describe(permission: string, m: Manifest): [PermissionKind, string] {
  if (permission.startsWith(FETCH)) {
    const host = permission.slice(FETCH.length);
    if (host.startsWith("*.")) return ["network", `Connect to any address under ${host.slice(2)}`];
    if (host === "localhost" || host.endsWith(".localhost") || host.startsWith("127.")) return ["local", `Connect to ${host}, a service on this computer`];
    return ["network", `Connect to ${host}`];
  }
  const tools = m.contributes.tools;
  const changing = tools.filter((t) => t.effect !== "read").length;
  switch (permission) {
    case "containers:read":
      return ["read", "See your containers: their names, states, images, ports and settings, with environment values hidden"];
    case "containers:act":
      return ["act", "Start, stop and restart your containers"];
    case "images:read":
      return ["read", "See your images and their details"];
    case "logs:read":
      return ["read", "Read your containers' logs, with secrets masked"];
    case "mcp:tools": {
      const given = `Give agents ${plural(tools.length, "tool", "tools")} through Quayside's MCP server`;
      if (!changing) return ["agents", given];
      if (changing === tools.length) return ["agents", `${given}. ${changing === 1 ? "It changes" : "They change"} things, so Quayside asks you first`];
      return ["agents", changing === 1 ? `${given}. Quayside asks you before it runs the one that changes things` : `${given}. Quayside asks you before it runs the ${changing} that change things`];
    }
    case "palette:commands":
      return ["palette", `Add ${plural(m.contributes.commands.length, "command", "commands")} to the command palette`];
    case "notifications":
      return ["notify", "Show notifications"];
    default:
      return ["read", permission];
  }
}

function toolBytes(m: Manifest): number {
  if (!m.contributes.tools.length) return 0;
  return JSON.stringify(m.contributes.tools.map((t) => ({ name: `ext_${m.id}_${t.name}`, title: `${m.name}: ${t.title}`, description: t.description, inputSchema: t.input }))).length;
}

function review(manifest: Manifest, source: Source, signature: TrustReport | null): Review {
  const current = find(manifest.id);
  const more = current ? manifest.permissions.filter((p) => !current.granted.includes(p)) : [];
  const permissionsAsked: Asked[] = manifest.permissions.map((permission) => {
    const [kind, text] = describe(permission, manifest);
    return { permission, kind, text, new: !!current && more.includes(permission) };
  });
  return { manifest, source, permissions: permissionsAsked, replaces: current?.manifest.version ?? null, more, backend: null, signature, toolBytes: toolBytes(manifest) };
}

const PORT_NOTES_DIGEST = "sha256:9c2e41d07f5ab3e8c6d1f0a2b4e7c9d3f5a1b8e6c0d2f4a6b8c1e3d5f7a9b0c2";
const PORT_NOTES_IDENTITY = "https://github.com/quayside-samples/port-notes/.github/workflows/release.yml@refs/tags/v1.2.0";

function signature(image: string, digest: string): TrustReport {
  const base: TrustReport = { reference: image, digest, verdict: "unsigned", summary: "Not signed", reason: null, publisher: null, signers: [], provenance: null, attached: [], signatures: 0, checkedMs: Date.now() };
  if (!image.includes("port-notes")) return base;
  return {
    ...base,
    verdict: "signed",
    summary: `Signed by ${PORT_NOTES_IDENTITY}`,
    signers: [
      {
        identity: PORT_NOTES_IDENTITY,
        issuer: "https://token.actions.githubusercontent.com",
        signedAt: new Date(now - 2 * DAY).toISOString(),
        log: "https://rekor.sigstore.dev",
        logIndex: 418_302_557,
        logUrl: "https://search.sigstore.dev/?logIndex=418302557",
        sourceRepository: "https://github.com/quayside-samples/port-notes",
        sourceCommit: "3f1c9a7e5b2d4c6a8e0f1b3d5a7c9e2f4b6d8a0c",
        sourceRef: "refs/tags/v1.2.0",
        run: "https://github.com/quayside-samples/port-notes/actions/runs/20114551903/attempts/1",
        key: false,
      },
    ],
    signatures: 1,
  };
}

const staged = new Map<string, Review>();
const DOCKER_IMAGE = /^(docker|portainer|aquasec|redis|grafana|ngrok|anchore)\//;

// ───────────── Frames ─────────────

const DEMO_ORIGIN = typeof location === "undefined" ? "" : location.origin;
const frames = new Map<string, string>();

/** The page the server would serve: the manifest's info and the SDK first, then the page's own files. */
function page(m: Manifest, body: string): string {
  const info = `<script>window.__QUAYSIDE__=${JSON.stringify({ id: m.id, name: m.name, version: m.version })};</script><script>${sdk}</script>`;
  return body.replace(/<head>/i, `<head>${info}`);
}

function helloPage(m: Manifest): string {
  const html = helloHtml.replace('<link rel="stylesheet" href="style.css" />', `<style>${helloCss}</style>`).replace('<script src="main.js"></script>', `<script>${helloJs}</script>`);
  return page(m, html);
}

/** Log Lens: a container's log lines grouped by their shape, with numbers and ids taken out. */
const LOG_LENS = `<!doctype html><html lang="en"><head><meta charset="utf-8"><title>Log Lens</title><style>
:root{color-scheme:light dark;font-family:var(--quayside-font,system-ui,sans-serif);color:var(--quayside-ink,CanvasText);background:var(--quayside-bg,Canvas);line-height:1.5}
body{margin:0;padding:20px 24px;font-size:.875rem}h1{margin:0 0 4px;font-size:1.25rem;font-weight:600}
.muted{color:var(--quayside-ink-2,GrayText)}ol{margin:16px 0 0;padding:0;list-style:none;border-top:1px solid var(--quayside-line,GrayText)}
li{display:grid;grid-template-columns:4rem minmax(0,1fr);gap:12px;padding:8px 0;border-bottom:1px solid var(--quayside-line,GrayText)}
.count{font-variant-numeric:tabular-nums;font-weight:600;text-align:right}code{font-family:var(--quayside-mono,ui-monospace,monospace);font-size:.75rem;overflow-wrap:anywhere}
.error{color:var(--quayside-danger,CanvasText)}
</style></head><body><main><h1 id="title">Patterns</h1><p id="summary" class="muted" aria-live="polite">Reading the last 200 lines…</p><ol id="patterns" aria-label="Log patterns"></ol><p id="error" class="error" role="alert" hidden></p></main>
<script>
(() => {
  const q = window.quayside;
  const $ = (id) => document.getElementById(id);
  const shape = (text) => text.replace(/[0-9a-f]{12,}/gi, "<id>").replace(/\\d+(\\.\\d+)?/g, "#");
  async function show(context) {
    if (context.kind !== "tab") return;
    $("title").textContent = "Patterns in " + context.name;
    try {
      const { lines } = await q.logs.read(context.id, { tail: 200 });
      const counts = new Map();
      for (const line of lines) counts.set(shape(line.text), (counts.get(shape(line.text)) || 0) + 1);
      const top = [...counts].sort((a, b) => b[1] - a[1]).slice(0, 8);
      $("summary").textContent = lines.length + " lines, " + counts.size + " patterns. The rarest are the ones to read.";
      $("patterns").replaceChildren(...top.map(([text, n]) => { const li = document.createElement("li"); const c = document.createElement("span"); c.className = "count"; c.textContent = n + "×"; const t = document.createElement("code"); t.textContent = text; li.append(c, t); return li; }));
    } catch (e) { $("error").hidden = false; $("error").textContent = e.message; }
  }
  q.ready().then(() => show(q.context));
  q.onContext(show);
})();
</script></body></html>`;

function frameUrl(ext: QuaysideExtension): string {
  const key = `${ext.manifest.id}@${ext.manifest.version}:${ext.updatedMs}`;
  let url = frames.get(key);
  if (!url) {
    const html = ext.manifest.id === "hello" ? helloPage(ext.manifest) : ext.manifest.id === "log-lens" ? page(ext.manifest, LOG_LENS) : page(ext.manifest, `<!doctype html><html lang="en"><head><meta charset="utf-8"><title>${ext.manifest.name}</title></head><body><main><h1>${ext.manifest.name}</h1><p>${ext.manifest.description ?? ""}</p></main></body></html>`);
    url = URL.createObjectURL(new Blob([html], { type: "text/html" }));
    frames.set(key, url);
  }
  return url;
}

const icon = (svg: string) => `data:image/svg+xml,${encodeURIComponent(svg)}`;
const ICONS: Record<string, string> = {
  hello: icon(helloIcon),
  "log-lens": icon('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 40"><rect width="40" height="40" rx="9" fill="#1d62b5"/><path d="M11 13h18v3H11zm0 6h12v3H11zm0 6h15v3H11z" fill="#fff"/></svg>'),
};

// ───────────── The bridge ─────────────

const METHODS: Record<string, [permission: string | null, does: string]> = {
  "containers.list": ["containers:read", "list your containers"],
  "containers.inspect": ["containers:read", "read a container's details"],
  "containers.start": ["containers:act", "start a container"],
  "containers.stop": ["containers:act", "stop a container"],
  "containers.restart": ["containers:act", "restart a container"],
  "images.list": ["images:read", "list your images"],
  "images.inspect": ["images:read", "read an image's details"],
  "logs.read": ["logs:read", "read a container's logs"],
  "net.fetch": ["network:fetch", "reach the network"],
  notify: ["notifications", "show notifications"],
  navigate: [null, "open a page in Quayside"],
  openExternal: [null, "open a link in your browser"],
  "backend.request": [null, "call its backend"],
  "tools.result": ["mcp:tools", "answer an agent's call to its tools"],
};

const refuse = (code: CallError["code"], message: string): CallError => ({ code, message });

/** What `check` in bridge.rs decides, in the same words. */
function check(ext: QuaysideExtension | undefined, extId: string, origin: string, method: string, params: Record<string, unknown>): CallError | null {
  if (!ext) return refuse("unknown", `No extension named ${extId} is installed.`);
  if (!ext.enabled) return refuse("disabled", `${ext.manifest.name} is turned off.`);
  if (origin !== DEMO_ORIGIN) return refuse("origin", `Quayside refused a call for ${ext.manifest.name} from ${origin}: its calls come only from ${DEMO_ORIGIN}.`);
  const known = METHODS[method];
  if (!known) return refuse("method", `Quayside has no method ${method} for extensions.`);
  const [permission, does] = known;
  if (permission === "network:fetch") {
    let host = "";
    try {
      host = new URL(String(params.url ?? "")).hostname;
    } catch {
      return refuse("invalid", "net.fetch takes a url, like https://api.github.com/.");
    }
    const hosts = ext.granted.filter((p) => p.startsWith(FETCH)).map((p) => p.slice(FETCH.length));
    if (!hosts.some((h) => h === host || (h.startsWith("*.") && host.endsWith(h.slice(1))))) {
      return refuse("permission", `${ext.manifest.name} wasn't allowed to reach ${host}. It can reach ${hosts.length ? hosts.join(", ") : "no host"}.`);
    }
    return null;
  }
  if (permission && !ext.granted.includes(permission)) return refuse("permission", `${ext.manifest.name} wasn't allowed to ${does}: that needs ${permission}, which it wasn't granted.`);
  return null;
}

function logLines(name: string) {
  const base = Date.parse("2026-12-21T16:00:00Z");
  const lines = [];
  for (let i = 0; i < 60; i++) {
    const at = new Date(base + i * 7_000).toISOString();
    const text =
      i % 10 === 7
        ? `GET /api/orders/${4100 + i} 502 in ${180 + i} ms: upstream ${name} closed the connection`
        : i % 3 === 0
          ? `GET /health 200 in ${2 + (i % 4)} ms`
          : `GET /api/orders/${4100 + i} 200 in ${20 + (i % 9)} ms`;
    lines.push({ at, stream: i % 10 === 7 ? "stderr" : "stdout", text });
  }
  return lines;
}

function route(ext: QuaysideExtension, p: Record<string, unknown>): string | CallError {
  const enc = (v: unknown) => encodeURIComponent(String(v ?? ""));
  switch (p.to) {
    case "containers":
    case "images":
    case "apps":
      return `/${p.to}`;
    case "container":
      return p.tab ? `/containers/${enc(p.id)}?tab=${enc(p.tab)}` : `/containers/${enc(p.id)}`;
    case "image":
      return `/images/${enc(p.ref)}`;
    case "app":
      return `/apps/${enc(p.name)}`;
    case "page":
      return ext.manifest.contributes.pages.some((x) => x.id === p.page) ? `/ext/${ext.manifest.id}/${enc(p.page)}` : refuse("invalid", `${ext.manifest.name} has no page named ${String(p.page)}.`);
    default:
      return refuse("invalid", "navigate goes to containers, images, apps, a container, an image, an app, or one of the extension's pages.");
  }
}

/** What an allowed call answers. */
async function run(ext: QuaysideExtension, method: string, p: Record<string, unknown>): Promise<unknown> {
  switch (method) {
    case "containers.list": {
      const all = containerList();
      return p.all === false ? all.filter((c) => c.state === "running") : all;
    }
    case "containers.inspect": {
      const found = containerList().find((c) => c.id === p.id || c.name === p.id || c.id.startsWith(String(p.id)));
      if (!found) throw refuse("failed", `Error: No such container: ${String(p.id)}`);
      return containerInspect(found.id);
    }
    case "images.list":
      return internals().invoke("images_list", {});
    case "logs.read": {
      const found = containerList().find((c) => c.id === p.id || c.name === p.id);
      return { lines: logLines(found?.name ?? String(p.id)).slice(-Math.min(Number(p.tail ?? 100), 1000)) };
    }
    case "net.fetch":
      return { url: String(p.url), status: 200, statusText: "OK", headers: { "content-type": "text/plain;charset=utf-8" }, body: "Design for failure.", encoding: "text" };
    case "notify": {
      const title = String(p.title ?? "").trim();
      if (!title) throw refuse("invalid", "This call takes title.");
      return { title: title.slice(0, 120), body: p.body ? String(p.body).slice(0, 500) : null, tone: ["info", "ok", "warn", "danger"].includes(String(p.tone)) ? p.tone : "info" };
    }
    case "navigate": {
      const to = route(ext, p);
      if (typeof to !== "string") throw to;
      return { route: to };
    }
    case "openExternal":
      return { ok: true };
    case "backend.request":
      throw refuse("failed", `${ext.manifest.name} has no backend.`);
    case "tools.result":
      return { ok: true };
    default:
      throw refuse("method", `Quayside has no method ${method} for extensions.`);
  }
}

/** Arguments as the call log shows them: compact, cut short. */
function shown(params: Record<string, unknown>): string {
  const text = Object.keys(params).length ? JSON.stringify(params) : "";
  return text.length > 300 ? `${text.slice(0, 300)}…` : text;
}

function record(extId: string, method: string, params: Record<string, unknown>, started: number, error: CallError | null) {
  const args = shown(params);
  const refused = !!error && ["permission", "origin", "off", "disabled"].includes(error.code);
  const call: Omit<Call, "id"> = {
    at: started,
    kind: "extension",
    operation: `Extension · ${extId} · ${method}`,
    detail: args ? `${extId} · ${method} ${args}` : `${extId} · ${method}`,
    durationMs: Math.max(1, Math.round(performance.now() % 7) + 2),
    outcome: !error ? "ok" : refused ? "rejected" : "error",
    status: !error ? "Allowed" : refused ? "Refused" : null,
    error: error?.message ?? null,
  };
  recordCall(call);
}

// ───────────── Commands ─────────────

function folderReview(path: string): Prepared {
  const folder = path.replace(/[\\/]+$/, "");
  if (!/extension-hello$/i.test(folder)) {
    return { review: null, problems: [{ path: "", message: "This folder has no quayside-extension.json." }], dockerExtension: false };
  }
  const r = review(hello, { kind: "folder", path: folder }, null);
  staged.set(hello.id, r);
  return { review: r, problems: [], dockerExtension: false };
}

export const handlers: Record<string, Handler> = {
  qext_list: () => (on() ? list : []),
  qext_prepare_folder: (a) => {
    if (!on()) throw off();
    return folderReview(String(a.path ?? ""));
  },
  qext_prepare_image: (a) => {
    if (!on()) throw off();
    const image = String(a.image ?? "").trim();
    const send = sender<string>(a.onOutput);
    if (/missing|nope/.test(image)) {
      return job<Prepared>(a.jobId, (_resolve, reject) => {
        send(`Pulling ${image}…`);
        const timer = window.setTimeout(() => reject(fail("command", `Error response from daemon: manifest for ${image} not found: manifest unknown`)), 300);
        return () => window.clearTimeout(timer);
      });
    }
    const tagged = image.includes(":") ? image : `${image}:latest`;
    if (DOCKER_IMAGE.test(image)) {
      return timeline(a.jobId, 200, [() => send(`Pulling ${tagged}…`), () => send(`${tagged} is a Docker Desktop extension`)], (): Prepared => ({ review: null, problems: [], dockerExtension: true }));
    }
    const manifest: Manifest = image.includes("port-notes") ? portNotes : { ...portNotes, id: "notes-lite", name: "Notes Lite", publisher: "A stranger", permissions: ["containers:read"], contributes: { ...portNotes.contributes, tools: [] } };
    const digest = image.includes("port-notes") ? PORT_NOTES_DIGEST : "sha256:7e1d0c9b8a7f6e5d4c3b2a1908f7e6d5c4b3a29180f7e6d5c4b3a2918071625a";
    return timeline(
      a.jobId,
      200,
      [() => send(`Pulling ${tagged}…`), () => send("Copying /extension out of the image…"), () => send("Checking who signed the image…"), () => send(`${manifest.name} is ready to review`)],
      (): Prepared => {
        const r = review(manifest, { kind: "image", image: tagged, digest }, signature(tagged, digest));
        staged.set(manifest.id, r);
        return { review: r, problems: [], dockerExtension: false };
      },
    );
  },
  qext_install: (a) => {
    if (!on()) throw off();
    const r = staged.get(String(a.id));
    if (!r) throw fail("invalidInput", "Review the extension again: what was reviewed is gone.");
    const send = sender<string>(a.onOutput);
    return timeline(a.jobId, 200, [() => send(`Installed ${r.manifest.name} ${r.manifest.version}`)], () => {
      const old = find(r.manifest.id);
      const ext = entry(r.manifest, r.source, { installedMs: old?.installedMs ?? Date.now(), updatedMs: Date.now(), enabled: old?.enabled ?? true });
      list = [...list.filter((e) => e.manifest.id !== ext.manifest.id), ext].sort((x, y) => x.manifest.name.localeCompare(y.manifest.name));
      staged.delete(r.manifest.id);
      changed();
      return ext;
    });
  },
  qext_discard: (a) => void staged.delete(String(a.id)),
  qext_remove: (a) => {
    const ext = find(String(a.id));
    if (!ext) throw missing(String(a.id));
    const send = sender<string>(a.onOutput);
    return timeline(a.jobId, 200, [() => send(`Removed ${ext.manifest.name}`)], () => {
      list = list.filter((e) => e !== ext);
      changed();
      return null;
    });
  },
  qext_set_enabled: (a) => {
    if (!on()) throw off();
    const ext = find(String(a.id));
    if (!ext) throw missing(String(a.id));
    const next = { ...ext, enabled: !!a.enabled };
    list = list.map((e) => (e === ext ? next : e));
    changed();
    return next;
  },
  qext_review: (a) => {
    if (!on()) throw off();
    const ext = find(String(a.id));
    if (!ext?.pending) throw fail("invalidInput", `${ext?.manifest.name ?? a.id} has no update waiting for review.`);
    return review(ext.pending, ext.source, null);
  },
  qext_accept: (a) => {
    if (!on()) throw off();
    const ext = find(String(a.id));
    if (!ext?.pending) throw fail("invalidInput", `${ext?.manifest.name ?? a.id} has no update waiting for review.`);
    const next: QuaysideExtension = { ...ext, manifest: ext.pending, granted: ext.pending.permissions, pending: undefined, more: [], updatedMs: Date.now() };
    list = list.map((e) => (e === ext ? next : e));
    changed();
    return next;
  },
  qext_reload: (a) => {
    if (!on()) throw off();
    const ext = find(String(a.id));
    if (!ext) throw missing(String(a.id));
    if (ext.source.kind !== "folder") throw fail("invalidInput", `${ext.manifest.name} wasn't installed from a folder, so there's nothing to read again.`);
    emit("qext://reload", ext.manifest.id);
    return ext;
  },
  qext_frame: (a): Frame => {
    if (!on()) throw off();
    const ext = find(String(a.id));
    if (!ext) throw missing(String(a.id));
    if (!ext.enabled) throw fail("invalidInput", `${ext.manifest.name} is turned off.`);
    return { url: frameUrl(ext), origin: DEMO_ORIGIN };
  },
  qext_icon: (a) => {
    if (!on()) throw off();
    return ICONS[String(a.id)] ?? null;
  },
  qext_call: async (a) => {
    const started = Date.now();
    const extId = String(a.id ?? "");
    const method = String(a.method ?? "");
    const params = (a.params ?? {}) as Record<string, unknown>;
    if (!on()) {
      const error = refuse("off", "Quayside extensions are off. Turn them on in Settings > Labs.");
      record(extId, method, params, started, error);
      throw error;
    }
    const ext = find(extId);
    const refused = check(ext, extId, String(a.origin ?? ""), method, params);
    if (refused) {
      record(extId, method, params, started, refused);
      throw refused;
    }
    try {
      const result = await run(ext!, method, params);
      record(extId, method, params, started, null);
      return result;
    } catch (e) {
      const error = e as CallError;
      record(extId, method, params, started, error);
      throw error;
    }
  },
};

/** The folder picker on the Extensions page answers with the sample's folder. */
export const dialogs = {
  "Choose an extension's folder": () => HELLO_DIR,
};
