// Audits every route and tab of the web demo (dist-demo/, the real UI over mocked IPC) for WCAG 2.2 AA
// and Quayside's own rules, in light, dark, forced colors, reduced motion, 200% text, the minimum
// window (960x640, compact density) and the pseudo-locale at the minimum window. See docs/accessibility.md.
//
// Usage: pnpm demo:build && pnpm a11y:demo [-- --url http://127.0.0.1:4600/] [--only ai,layers]
//        [--modes light,dark,forced,reduced,text200,narrow,pseudo] [--shots <dir>] [--tabs 30] [--json <file>]
//        [--workers <n>] [--shard <i>/<n>]
// Without --url it serves dist-demo itself. CHROME_PATH overrides the browser; otherwise Edge (or Chrome).
// Each route loads in a browser context of its own, and --workers of them run at once (one fewer than
// the CPUs, at most 3). --shard audits one share of the routes, dealt round-robin, as CI's runners do.
// Exits 1 when anything fails; --report-only always exits 0.
import { existsSync, mkdirSync, readdirSync, writeFileSync } from "node:fs";
import { cpus } from "node:os";
import { dirname, join } from "node:path";
import { pathToFileURL } from "node:url";
import { axeFor, launchBrowser, repo, serveDemo } from "./lib/demo.mjs";
import { shardOf } from "./lib/flow.mjs";
import { hasTextParts, pseudoName } from "./lib/pseudoName.mjs";

const argv = process.argv.slice(2);
const flag = (name) => {
  const i = argv.indexOf(`--${name}`);
  if (i === -1) return argv.find((a) => a.startsWith(`--${name}=`))?.split("=").slice(1).join("=");
  return argv[i + 1];
};
const only = flag("only")?.split(",").map((s) => s.trim()).filter(Boolean);
const ALL_MODES = ["light", "dark", "forced", "reduced", "text200", "narrow", "pseudo"];
const modes = flag("modes")?.split(",").map((s) => s.trim()) ?? ALL_MODES;
const shotsDir = flag("shots");
const tabStops = Number(flag("tabs") ?? 30);
const jsonOut = flag("json") ?? join(repo, "e2e", "_a11y", "report.json");
const reportOnly = argv.includes("--report-only");
const workers = Math.max(1, Number(flag("workers") ?? Math.min(3, Math.max(1, cpus().length - 1))));
const shard = flag("shard");
for (const m of modes) if (!ALL_MODES.includes(m)) throw new Error(`Unknown mode "${m}"; use ${ALL_MODES.join(", ")}`);
// Checked before the demo is served, so a typo fails at once.
try {
  shardOf([], shard);
} catch (error) {
  console.error(error.message);
  process.exit(1);
}

// ───────────── Server ─────────────

let base = flag("url");
const server = base ? null : await serveDemo();
base ??= server.base;
if (!base.endsWith("/")) base += "/";

// ───────────── What to visit ─────────────

const img = (ref, query = "") => `#/images/${encodeURIComponent(ref)}${query}`;
const BUILD = "51e0b8c3-7d2f-4a69-b0e4-9f3c6a1d8e25";
const BUILD_LOG = "c27a9f05-e84b-4b1d-8f36-0a5e9d4c2b17";
const DOCKERFILE = `#/builds/dockerfile?path=${encodeURIComponent("C:\\src\\storefront\\api\\Dockerfile")}`;
const SETTINGS = ["about", "updates", "appearance", "engines", "resources", "registries", "docker-api", "kubernetes", "startup", "notifications", "logs", "keyboard", "backup"];
// What ?scenario=long adds; kept in step with demo/fixtures/world.ts and images.ts.
const LONG = "customer-orders-reconciliation-service-with-a-really-long-compose-project-name";
const LONG_CONTAINER = `${LONG}-reconciliation-worker-replica-1`;
const LONG_IMAGE = "registry.internal.contoso-enterprise-platform.example.com/finance/customer-orders-reconciliation-service:2026.12.24-rc.3-linux-amd64";
const LONG_VOLUME = `${LONG}_reconciliation-scratch-data`;
const LONG_NETWORK = `${LONG}_internal-message-bus-network`;

/**
 * Each entry: `id`, the `route` (hash, optionally with a ?scenario= search before it) and `steps` that
 * open whatever it shows (dialogs, popovers, streamed answers). `probe` captures the accessibility
 * tree of a region for the live-region review.
 */
const ROUTES = [
  { id: "containers", route: "#/containers" },
  { id: "containers-menu", route: "#/containers", steps: [{ click: { role: "button", name: "More actions for shop-web-1" } }] },
  ...["logs", "terminal", "files", "network", "stats", "inspect"].map((tab) => ({ id: `container-${tab}`, route: `#/containers/shop-api-1?tab=${tab}` })),
  { id: "container-storage", route: "#/containers/shop-db-1?tab=storage" },
  { id: "container-logs-f8", route: "#/containers/shop-api-1?tab=logs", steps: [{ wait: 900 }, { focus: ".logs-scroller" }, { press: "F8" }, { wait: 200 }], probe: ".logs" },
  { id: "apps", route: "#/apps" },
  ...["graph", "services", "logs", "watch", "network", "storage", "checks", "file"].map((tab) => ({ id: `app-${tab}`, route: `#/apps/shop?tab=${tab}` })),
  // Scrolled up, so Jump to Latest floats over log lines, as it does whenever the log stops following.
  { id: "app-logs-jump", route: "#/apps/shop?tab=logs", steps: [{ wait: 900 }, { focus: ".logs-scroller" }, { press: "Home" }, { wait: 400 }], probe: ".logs-jump" },
  ...["workloads", "services", "events"].map((tab) => ({ id: `kube-app-${tab}`, route: `#/apps/k8s/shop/shop?tab=${tab}` })),
  { id: "kube-browser", route: "#/kubernetes?kind=deployments.apps" },
  { id: "kube-browser-object", route: "#/kubernetes?kind=deployments.apps&name=web&ns=shop" },
  { id: "kube-browser-helm", route: "#/kubernetes?kind=helm-releases" },
  { id: "extensions", route: "#/extensions" },
  { id: "extensions-marketplace", route: "#/extensions?tab=marketplace" },
  { id: "extension-listing", route: "#/extensions/marketplace/aquasec/trivy-docker-extension" },
  { id: "extension-view", route: "#/extensions/docker-disk-usage-extension" },
  { id: "images", route: "#/images" },
  ...["readiness", "layers", "efficiency", "config", "packages", "containers", "security", "inspect"].map((tab) => ({ id: `image-${tab}`, route: img("shop-api:latest", `?tab=${tab}`) })),
  { id: "image-readiness-read", route: img("shop-api:latest", "?tab=readiness"), steps: [{ click: { role: "button", name: "Read Layers" } }, { wait: 1300 }] },
  { id: "image-layer-files", route: img("shop-api:latest", "?tab=layers&layer=8&files=layer"), probe: "[role=tree]" },
  { id: "image-file-history", route: img("shop-api:latest", "?tab=layers&layer=8&files=layer"), steps: [{ wait: 600 }, { focus: "[role=tree]" }, { press: "ArrowDown" }, { press: "ArrowDown" }, { press: "h" }, { wait: 700 }], probe: ".file-history" },
  { id: "image-explorers-menu", route: img("shop-api:latest", "?tab=layers"), steps: [{ click: { role: "button", name: "Open in another tool" } }] },
  { id: "run-dialog", route: img("nginx:1.29-alpine"), steps: [{ click: { role: "button", name: /^Run/ } }] },
  { id: "pull-dialog", route: "#/images", steps: [{ press: "Control+Shift+D" }, { wait: 300 }, { type: "redis" }, { wait: 900 }] },
  ...["summary", "layers", "files"].map((tab) => ({ id: `compare-${tab}`, route: `#/images/compare?a=shop-api%3Alatest&b=node%3A22-alpine&tab=${tab}` })),
  { id: "compare-dialog", route: img("shop-api:latest"), steps: [{ click: { role: "button", name: "More image actions" } }, { click: { role: "menuitem", name: /^Compare With/ } }] },
  { id: "image-pinned", route: img("mcr.microsoft.com/aspire/nightly/dashboard:latest") },
  { id: "builds", route: "#/builds" },
  ...["steps", "dockerfile"].map((tab) => ({ id: `build-${tab}`, route: `#/builds/${BUILD}?tab=${tab}` })),
  { id: "build-log", route: `#/builds/${BUILD_LOG}?tab=log` },
  ...["findings", "base", "learn"].map((tab) => ({ id: `dockerfile-${tab}`, route: `${DOCKERFILE}&tab=${tab}` })),
  { id: "build-dialog", route: "#/builds", steps: [{ click: { role: "button", name: /^Build…/ } }, { wait: 300 }, { type: "C:\\src\\storefront\\api" }, { wait: 900 }] },
  { id: "dockerfile-fixes", route: `${DOCKERFILE}&tab=findings`, steps: [{ click: { role: "button", name: /^Review .* Fix/ } }, { wait: 700 }] },
  { id: "volumes", route: "#/volumes" },
  ...["files", "users", "inspect"].map((tab) => ({ id: `volume-${tab}`, route: `#/volumes/shop_pgdata?tab=${tab}` })),
  { id: "networks", route: "#/networks" },
  { id: "networks-list", route: "#/networks?view=list" },
  ...["containers", "inspect"].map((tab) => ({ id: `network-${tab}`, route: `#/networks/shop_backend?tab=${tab}` })),
  {
    id: "network-trace",
    route: "#/networks?trace=1",
    steps: [{ wait: 600 }, { fill: { role: "combobox", name: /To/, value: "api" } }, { press: "Escape" }, { click: { role: "button", name: "Trace", exact: true } }, { wait: 2600 }],
    probe: ".trace",
  },
  { id: "activity", route: "#/networks?trace=1", steps: [{ wait: 600 }, { fill: { role: "combobox", name: /To/, value: "api" } }, { press: "Escape" }, { click: { role: "button", name: "Trace", exact: true } }, { wait: 400 }, { press: "Control+Shift+A" }, { wait: 400 }] },
  { id: "storage", route: "#/storage" },
  { id: "sandboxes-none", route: "#/sandboxes" },
  { id: "sandboxes", route: "?scenario=sandboxes#/sandboxes" },
  { id: "sandbox-new", route: "?scenario=sandboxes#/sandboxes", steps: [{ click: { role: "button", name: "New Sandbox" } }, { wait: 300 }] },
  { id: "sandbox-review", route: "?scenario=sandboxes#/sandboxes", steps: [{ click: { role: "button", name: "Review and Start" } }, { wait: 300 }] },
  {
    id: "sandbox-handoff",
    route: "?scenario=sandboxes#/sandboxes",
    steps: [{ click: { role: "button", name: "More actions for web-dev" } }, { click: { role: "menuitem", name: "Hand to Agent" } }, { click: { role: "button", name: "Make a New Key" } }, { wait: 400 }],
  },  { id: "move", route: "#/move" },
  { id: "security", route: "#/security" },
  { id: "explore", route: "#/explore?q=redis" },
  { id: "explore-repo", route: "#/explore/repo?name=library%2Fnginx" },
  { id: "explore-tags", route: "#/explore/repo?name=library%2Fnginx&tab=tags" },
  ...["layers", "efficiency"].map((tab) => ({ id: `explore-files-${tab}`, route: `#/explore/files?ref=nginx%3A1.29-alpine&layer=2&tab=${tab}` })),
  ...["platforms", "referrers", "json"].map((view) => ({ id: `manifest-${view}`, route: `#/explore/manifest?ref=nginx%3A1.29-alpine&view=${view}` })),
  { id: "manifest-image", route: "#/explore/manifest?ref=nginx%3A1.29-alpine", steps: [{ click: { role: "link", name: /linux\/amd64/ } }, { wait: 900 }] },
  { id: "deploy", route: "#/deploy" },
  { id: "diagnostics", route: "#/diagnostics" },
  ...SETTINGS.map((section) => ({ id: `settings-${section}`, route: `#/settings?section=${section}` })),
  { id: "ai", route: "#/ai" },
  { id: "ai-agents", route: "#/ai?section=agents" },
  {
    id: "ai-dictation-download",
    route: "#/ai",
    steps: [{ click: { role: "button", name: "Remove Nemotron 3.5 ASR" } }, { click: { role: "button", name: "Remove Model" } }, { wait: 300 }, { click: { role: "button", name: "Download" } }, { wait: 1200 }],
    probe: ".voice-model[data-busy]",
  },
  { id: "ai-preview", route: "?scenario=ai-preview#/ai", steps: [{ click: { role: "button", name: /^Explain/ } }, { wait: 700 }] },
  { id: "ai-answer", route: "#/ai", steps: [{ click: { role: "button", name: /^Explain/ } }, { wait: 4200 }], probe: ".assist" },
  { id: "ai-approval", route: "?scenario=approval#/ai", steps: [{ click: { role: "button", name: /^Explain/ } }, { wait: 1600 }], probe: ".assist" },
  { id: "mcp-confirm", route: "?scenario=mcp-confirm#/ai?section=agents", steps: [{ wait: 1000 }] },
  { id: "ask-dock", route: "#/containers", steps: [{ press: "Control+j" }, { wait: 500 }], probe: ".ask-dock" },
  { id: "ask-answer", route: "#/containers", steps: [{ press: "Control+j" }, { wait: 500 }, { type: "What needs attention?" }, { press: "Enter" }, { wait: 4500 }], probe: ".ask-dock" },
  { id: "ask-dock-full", route: "#/containers", steps: [{ press: "Control+j" }, { wait: 500 }, { click: { role: "button", name: "Full screen" } }, { wait: 300 }], probe: ".ask-dock[data-full]" },
  { id: "palette", route: "#/containers", steps: [{ press: "Control+k" }, { wait: 300 }, { type: "watch" }, { wait: 400 }] },
  { id: "engine-switcher", route: "#/containers", steps: [{ click: { role: "button", name: /^Engine/ } }] },
  { id: "shortcuts", route: "#/containers", steps: [{ press: "?" }] },
  { id: "welcome", route: "?scenario=welcome#/" },
  { id: "kube-setup", route: "?scenario=kube-setup#/kubernetes" },
  { id: "kube-setup-popover", route: "?scenario=kube-setup#/apps", steps: [{ click: { role: "button", name: "Kubernetes", exact: true } }, { wait: 400 }] },
  { id: "update-dialog", route: "#/settings?section=updates", steps: [{ click: { role: "button", name: "Check Now" } }, { wait: 700 }, { click: { role: "button", name: /^Get / } }] },
  // Very long names, paths and versions (demo/fixtures/world.ts), for layouts that only fit short ones.
  ...[
    ["settings-about", "#/settings?section=about"],
    ["settings-engines", "#/settings?section=engines"],
    ["containers", "#/containers"],
    ...["logs", "network", "inspect", "storage"].map((tab) => [`container-${tab}`, `#/containers/${encodeURIComponent(LONG_CONTAINER)}?tab=${tab}`]),
    ["apps", "#/apps"],
    ["images", "#/images"],
    ["image", img(LONG_IMAGE)],
    ["volumes", "#/volumes"],
    ["volume", `#/volumes/${encodeURIComponent(LONG_VOLUME)}`],
    ["networks-list", "#/networks?view=list"],
    ["network", `#/networks/${encodeURIComponent(LONG_NETWORK)}`],
    ["storage", "#/storage"],
    ["diagnostics", "#/diagnostics"],
  ].map(([id, route]) => ({ id: `long-${id}`, route: `?scenario=long${route}` })),
];

// Features add audit routes of their own as an `a11y` export from e2e/flows/<id>.mjs, so they don't
// all edit this list.
const flowsDir = join(repo, "e2e", "flows");
if (existsSync(flowsDir)) {
  for (const name of readdirSync(flowsDir).filter((n) => n.endsWith(".mjs")).sort()) {
    const { a11y = [] } = await import(pathToFileURL(join(flowsDir, name)).href);
    for (const route of a11y) {
      if (ROUTES.some((r) => r.id === route.id)) throw new Error(`Audit route "${route.id}" from e2e/flows/${name} is already listed.`);
      ROUTES.push(route);
    }
  }
}

const chosen = only ? ROUTES.filter((r) => only.some((o) => r.id === o || r.id.startsWith(`${o}-`) || r.id.includes(o))) : ROUTES;
const routes = shardOf(chosen, shard);

// ───────────── Modes ─────────────

/** What each mode sets up and which checks it runs. */
const MODE = {
  light: { theme: "light", viewport: { width: 1280, height: 800 }, checks: ["axe", "cursor", "focus", "overlap", "clip", "spill"] },
  dark: { theme: "dark", viewport: { width: 1280, height: 800 }, checks: ["axe"] },
  forced: { theme: "dark", viewport: { width: 1280, height: 800 }, forced: true, checks: ["focus", "forced"] },
  reduced: { theme: "light", viewport: { width: 1280, height: 800 }, reduced: true, checks: ["motion"] },
  // WCAG 1.4.4 at the window size people use: the root font size is what Quayside's own text size setting changes.
  text200: { theme: "light", viewport: { width: 1920, height: 1080 }, rootFont: "200%", checks: ["clip", "overlap", "spill", "tables"] },
  narrow: { theme: "light", viewport: { width: 960, height: 640 }, density: "compact", checks: ["axe", "clip", "overlap", "spill", "tables"] },
  // The narrow window again in the pseudo-locale: every message through the catalog accented and a third
  // longer, so text a translation would cut off shows up (docs/localization.md). It's a Preview language.
  pseudo: { theme: "light", viewport: { width: 960, height: 640 }, density: "compact", language: "pseudo", checks: ["clip", "overlap", "spill", "tables"] },
};

/** Checks of where things are drawn, which a page still updating can fail for a moment. */
const LAYOUT_CHECKS = new Set(["clip", "overlap", "spill", "tables"]);

// Transitions would leave focus mid-flight when it's checked; reduced motion keeps them to see what still moves.
const STILL = `*, *::before, *::after { caret-color: transparent !important; transition-duration: 0s !important; transition-delay: 0s !important; }`;

// ───────────── In-page checks ─────────────

/** Runs in the page: returns [{ check, target, detail }]. Kept self-contained for page.evaluate. */
function inPageAudit(checks) {
  const issues = [];
  const css = (el) => getComputedStyle(el);
  const path = (el) => {
    const parts = [];
    for (let e = el, n = 0; e && e.nodeType === 1 && n < 4; e = e.parentElement, n++) {
      let s = e.localName;
      if (e.id && !/^(react-aria|:r)/.test(e.id)) s += `#${e.id}`;
      const cls = [...e.classList].filter((c) => !/^react-aria/.test(c)).slice(0, 2);
      if (cls.length) s += `.${cls.join(".")}`;
      const label = e.getAttribute("aria-label");
      if (n === 0 && label) s += `[aria-label="${label.slice(0, 40)}"]`;
      parts.unshift(s);
      if (e.id && !/^(react-aria|:r)/.test(e.id)) break;
    }
    return parts.join(" > ");
  };
  const text = (el) => (el.getAttribute("aria-label") || el.textContent || "").trim().replace(/\s+/g, " ").slice(0, 60);
  const hiddenFromUser = (el) => {
    if (el.closest("[inert], [hidden]")) return true;
    // Inside a closed <details>, or otherwise not rendered.
    if (el.checkVisibility && !el.checkVisibility({ contentVisibilityAuto: true, visibilityProperty: true })) return true;
    const s = css(el);
    if (s.visibility === "hidden" || s.display === "none") return true;
    const r = el.getBoundingClientRect();
    return r.width < 2 || r.height < 2;
  };
  /** The part of an element left visible by clipping ancestors (scrollers included). */
  const visibleRect = (el) => {
    let r = el.getBoundingClientRect();
    let { left, top, right, bottom } = r;
    for (let a = el.parentElement; a && a !== document.documentElement; a = a.parentElement) {
      const s = css(a);
      if (s.position === "fixed") break;
      if (s.overflowX !== "visible" || s.overflowY !== "visible") {
        const ar = a.getBoundingClientRect();
        if (s.overflowX !== "visible") (left = Math.max(left, ar.left)), (right = Math.min(right, ar.right));
        if (s.overflowY !== "visible") (top = Math.max(top, ar.top)), (bottom = Math.min(bottom, ar.bottom));
      }
    }
    return { left, top, right, bottom, width: right - left, height: bottom - top };
  };
  const modal = document.querySelector("[role=dialog][aria-modal=true], [role=alertdialog][aria-modal=true], .react-aria-ModalOverlay");
  const behindModal = (el) => modal && !modal.contains(el) && !el.closest("[data-react-aria-top-layer], .popover, [role=menu], [role=listbox]");

  const INTERACTIVE = "button, a[href], summary, select, input:not([type=hidden]), textarea, [role=button], [role=link], [role=menuitem], [role=menuitemcheckbox], [role=menuitemradio], [role=tab], [role=option], [role=switch], [role=checkbox], [role=radio], [role=treeitem], [role=combobox], [role=slider], [role=row][data-href], [tabindex='0']";
  const reactProps = (el) => {
    const key = Object.keys(el).find((k) => k.startsWith("__reactProps$"));
    return key ? el[key] : null;
  };

  if (checks.includes("cursor")) {
    const CLICK_ROLES = new Set(["button", "link", "menuitem", "menuitemcheckbox", "menuitemradio", "tab", "option", "switch", "checkbox", "radio", "treeitem"]);
    const textual = (el) => el.matches("input:not([type=checkbox]):not([type=radio]):not([type=button]):not([type=submit]):not([type=range]):not([type=color]):not([type=file]), textarea, [role=combobox], [role=searchbox], [role=textbox], [contenteditable=true]");
    const seen = new Set();
    for (const el of document.querySelectorAll("*")) {
      const role = el.getAttribute("role");
      const props = reactProps(el);
      const native = el.matches("button, a[href], summary, select, input[type=checkbox], input[type=radio], input[type=button], input[type=submit], input[type=range], input[type=color], input[type=file]");
      // Containers that only catch clicks bubbling up from links and buttons inside them aren't controls.
      const handler = props && (props.onClick || props.onPress) && !el.matches("main, body, form, [role=dialog], [role=grid], [role=tree], [role=tablist], [role=listbox], [role=menu], [role=toolbar], [role=group], [role=region], dialog, label, .preview-markdown");
      if (!(native || handler || (role && CLICK_ROLES.has(role)))) continue;
      if (textual(el) || hiddenFromUser(el) || behindModal(el)) continue;
      // Disabled controls, and rows that do nothing (an empty folder doesn't open), keep the arrow.
      if (el.matches(":disabled, [aria-disabled=true], [data-disabled], [role=row][data-empty]")) continue;
      // Labels focus their control; they aren't controls themselves.
      if (el.id && document.querySelector(`[aria-labelledby~="${CSS.escape(el.id)}"]`)) continue;
      const seenRect = visibleRect(el);
      if (seenRect.width < 2 || seenRect.height < 2) continue;
      // React Aria's visually hidden inputs are clicked through their label.
      if (el.matches("input") && el.closest("label")) continue;
      const s = css(el);
      if (s.pointerEvents === "none") continue;
      const cursor = s.cursor;
      // An I-beam is right where a click starts typing (a path bar that turns into a field).
      const ok = cursor === "pointer" || cursor === "text" || (cursor === "auto" && el.matches("a[href]")) || /resize|grab|move|zoom|crosshair/.test(cursor);
      if (!ok) {
        const key = path(el);
        if (!seen.has(key)) seen.add(key), issues.push({ check: "cursor", target: key, detail: `cursor: ${cursor} on "${text(el)}"` });
        continue;
      }
      // A child that resets the cursor makes part of the control look dead. (An I-beam area that only
      // edits when its own background is clicked leaves its children alone.)
      if (cursor === "text") continue;
      for (const child of el.querySelectorAll("*")) {
        if (child.matches(INTERACTIVE) || hiddenFromUser(child)) continue;
        const c = css(child).cursor;
        if (c !== cursor && !/resize|grab|move|zoom|crosshair/.test(c) && css(child).pointerEvents !== "none") {
          const key = path(child);
          if (!seen.has(key)) seen.add(key), issues.push({ check: "cursor", target: key, detail: `cursor: ${c} inside clickable "${text(el)}" (${cursor})` });
          break;
        }
      }
    }
  }

  const controls = () =>
    [...document.querySelectorAll(INTERACTIVE)].filter((el) => {
      if (hiddenFromUser(el) || behindModal(el) || el.closest("[aria-hidden=true]")) return false;
      if (el.matches("input") && el.closest("label")) return false;
      const v = visibleRect(el);
      return v.width > 1 && v.height > 1;
    });

  if (checks.includes("overlap")) {
    // Canvases and scrollers carry floating toolbars by design; compare controls, not surfaces.
    const list = controls().filter((el) => {
      const r = el.getBoundingClientRect();
      const s = css(el);
      return r.width * r.height < innerWidth * innerHeight * 0.2 && !/auto|scroll/.test(s.overflowY + s.overflowX) && !el.closest(".graph-canvas");
    });
    // Content scrolls beneath sticky headers, and drawers lay over the page, by design.
    const pinned = (el) => {
      for (let a = el; a; a = a.parentElement) if (/sticky|fixed/.test(css(a).position) || a.matches("[data-overlay], .popover, .toast-region, [role=dialog]")) return a;
      return null;
    };
    // A control floating over a scroller from outside it, like the log's Jump to Latest, has the
    // scroller's content pass beneath it by design.
    const scrollerOf = (el) => {
      for (let a = el.parentElement; a; a = a.parentElement) if (/auto|scroll/.test(css(a).overflowY + css(a).overflowX)) return a;
      return null;
    };
    const floatsOver = (control, content) => {
      let float = control;
      while (float && !/absolute|fixed/.test(css(float).position)) float = float.parentElement;
      if (!float || float.contains(content)) return false;
      const scroller = scrollerOf(content);
      return !!scroller && !scroller.contains(float) && !!scroller.parentElement?.contains(float);
    };
    const passesBeneath = (a, b) => floatsOver(a, b) || floatsOver(b, a);
    const rects = list.map(visibleRect);
    for (let i = 0; i < list.length; i++) {
      for (let j = i + 1; j < list.length; j++) {
        const a = list[i];
        const b = list[j];
        if (a.contains(b) || b.contains(a)) continue;
        // A field's own adornments (clear, show list) sit inside its box.
        const field = (x, y) => x.matches("input, textarea") && x.parentElement?.contains(y);
        if (field(a, b) || field(b, a)) continue;
        if (pinned(a) !== pinned(b)) continue;
        if (passesBeneath(a, b)) continue;
        const ra = rects[i];
        const rb = rects[j];
        const w = Math.min(ra.right, rb.right) - Math.max(ra.left, rb.left);
        const h = Math.min(ra.bottom, rb.bottom) - Math.max(ra.top, rb.top);
        if (w > 3 && h > 3) issues.push({ check: "overlap", target: `${path(a)}  ×  ${path(b)}`, detail: `"${text(a)}" and "${text(b)}" overlap by ${Math.round(w)}×${Math.round(h)}px` });
      }
    }

    // Text running into other text or a control: a long value that grew past its column (#93). Each
    // line of text is measured as drawn, cut to whatever clips it, so ellipsized text doesn't count.
    const clips = new Map();
    const clipOf = (el) => {
      if (clips.has(el)) return clips.get(el);
      let box = { left: -Infinity, top: -Infinity, right: Infinity, bottom: Infinity };
      const s = css(el);
      if (s.position !== "fixed" && el.parentElement && el.parentElement !== document.documentElement) box = { ...clipOf(el.parentElement) };
      if (s.overflowX !== "visible" || s.overflowY !== "visible") {
        const r = el.getBoundingClientRect();
        if (s.overflowX !== "visible") (box.left = Math.max(box.left, r.left)), (box.right = Math.min(box.right, r.right));
        if (s.overflowY !== "visible") (box.top = Math.max(box.top, r.top)), (box.bottom = Math.min(box.bottom, r.bottom));
      }
      clips.set(el, box);
      return box;
    };
    const items = list.map((el, i) => ({ el, rect: rects[i], label: text(el) }));
    const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    for (let n = walker.nextNode(); n; n = walker.nextNode()) {
      const words = n.textContent.trim();
      const host = n.parentElement;
      if (!words || !host || host.closest("svg, script, style, noscript, [aria-hidden=true], .visually-hidden, .xterm, .graph-canvas, .cm-editor")) continue;
      if (hiddenFromUser(host) || behindModal(host)) continue;
      const box = clipOf(host);
      const range = document.createRange();
      range.selectNodeContents(n);
      for (const r of range.getClientRects()) {
        const rect = { left: Math.max(r.left, box.left), top: Math.max(r.top, box.top), right: Math.min(r.right, box.right), bottom: Math.min(r.bottom, box.bottom) };
        if (rect.right - rect.left > 2 && rect.bottom - rect.top > 2) items.push({ el: host, rect, label: words.replace(/\s+/g, " ").slice(0, 60), run: true });
      }
    }
    // Bucket by position so each item is only compared with its neighbours.
    const CELL = 96;
    const grid = new Map();
    const seen = new Set();
    items.forEach((it, i) => {
      for (let x = Math.floor(it.rect.left / CELL); x <= Math.floor(it.rect.right / CELL); x++)
        for (let y = Math.floor(it.rect.top / CELL); y <= Math.floor(it.rect.bottom / CELL); y++) {
          const key = `${x},${y}`;
          for (const j of grid.get(key) ?? []) {
            const other = items[j];
            if (!it.run && !other.run) continue; // control pairs were compared above
            const a = other.el;
            const b = it.el;
            if (a === b || a.contains(b) || b.contains(a)) continue;
            if (pinned(a) !== pinned(b)) continue;
            if (passesBeneath(a, b)) continue;
            const w = Math.min(it.rect.right, other.rect.right) - Math.max(it.rect.left, other.rect.left);
            const h = Math.min(it.rect.bottom, other.rect.bottom) - Math.max(it.rect.top, other.rect.top);
            if (w <= 3 || h <= 3) continue;
            const id = `${path(a)}  ×  ${path(b)}`;
            if (seen.has(id)) continue;
            seen.add(id);
            issues.push({ check: "overlap", target: id, detail: `"${other.label}" and "${it.label}" overlap by ${Math.round(w)}×${Math.round(h)}px` });
          }
          grid.set(key, [...(grid.get(key) ?? []), i]);
        }
    });
  }

  if (checks.includes("spill")) {
    // A dialog never scrolls sideways (docs/specs/dialogs.md): its modal and its body are as wide
    // as their content. Long ids wrap or shorten; a code block, diff or log inside scrolls on its own.
    for (const el of document.querySelectorAll(".modal, .modal .dialog-body")) {
      if (hiddenFromUser(el)) continue;
      if (el.scrollWidth > el.clientWidth + 1) issues.push({ check: "spill", target: path(el), detail: `the dialog scrolls sideways: ${el.scrollWidth}px of content in ${el.clientWidth}px` });
    }
    // Content running past a parent that neither scrolls nor clips it: the window-edge `clip` check,
    // one container in. This is what a grid track or flex item sized to its longest word does (#93).
    const reported = [];
    const seen = new Set();
    const floating = (s) => s.position === "absolute" || s.position === "fixed";
    for (const el of document.querySelectorAll("body *")) {
      if (el.closest("svg") && el.localName !== "svg") continue;
      if (hiddenFromUser(el) || el.closest(".visually-hidden, .xterm, .graph-canvas, .cm-editor")) continue;
      const textNodes = [...el.childNodes].filter((n) => n.nodeType === 3 && n.textContent.trim());
      if (!textNodes.length && !el.matches(INTERACTIVE) && el.localName !== "svg") continue;
      const s = css(el);
      if (floating(s)) continue;
      // The box, plus any of its own text that runs out of it when nothing clips that text.
      let { left, top, right, bottom } = el.getBoundingClientRect();
      if (s.overflowX === "visible" && s.overflowY === "visible") {
        for (const n of textNodes) {
          const range = document.createRange();
          range.selectNodeContents(n);
          const r = range.getBoundingClientRect();
          if (r.width && r.height) (left = Math.min(left, r.left)), (top = Math.min(top, r.top)), (right = Math.max(right, r.right)), (bottom = Math.max(bottom, r.bottom));
        }
      }
      if (right - left < 2 || bottom - top < 2) continue;
      if (reported.some((p) => p.contains(el))) continue;
      // Quiet buttons and summaries hang into the gutter by a negative margin on purpose.
      let hang = 0;
      for (let a = el; a && a !== document.body; a = a.parentElement) {
        const as = css(a);
        if (a !== el && (as.overflowX !== "visible" || as.overflowY !== "visible")) break;
        hang += Math.max(0, -parseFloat(as.marginLeft) || 0, -parseFloat(as.marginRight) || 0);
        if (a === el) continue;
        if (as.display === "inline" || as.display === "contents") continue;
        const ar = a.getBoundingClientRect();
        // Sideways only: content taller than a box scrolls with the page, and the overlap check
        // catches it when it paints over what comes next.
        const dx = Math.max(right - ar.right, ar.left - left);
        if (dx > hang + 3) {
          const key = `${path(el)} in ${path(a)}`;
          if (!seen.has(key)) {
            seen.add(key);
            reported.push(el);
            issues.push({ check: "spill", target: path(el), detail: `"${text(el)}" runs ${Math.round(dx)}px past the side of ${path(a)}` });
          }
          break;
        }
        if (floating(as)) break;
      }
    }
  }

  if (checks.includes("clip")) {
    // Content the window cuts off with no way to scroll to it.
    const W = innerWidth;
    const H = innerHeight;
    const reported = [];
    for (const el of document.querySelectorAll("body *")) {
      if (el.closest("svg") && el.localName !== "svg") continue;
      if (hiddenFromUser(el) || el.closest(".visually-hidden, [aria-hidden=true] .visually-hidden")) continue;
      const own = [...el.childNodes].some((n) => n.nodeType === 3 && n.textContent.trim()) || el.matches(INTERACTIVE) || el.localName === "svg";
      if (!own) continue;
      const r = el.getBoundingClientRect();
      if (r.right <= W + 1 && r.bottom <= H + 1) continue;
      let scrolls = false;
      let { right, bottom } = r;
      for (let a = el.parentElement; a && a !== document.body; a = a.parentElement) {
        const s = css(a);
        const ar = a.getBoundingClientRect();
        if ((r.right > W + 1 && /auto|scroll/.test(s.overflowX)) || (r.bottom > H + 1 && /auto|scroll/.test(s.overflowY))) {
          scrolls = true;
          break;
        }
        if (s.overflowX !== "visible") right = Math.min(right, ar.right);
        if (s.overflowY !== "visible") bottom = Math.min(bottom, ar.bottom);
        if (s.position === "fixed") break;
      }
      if (scrolls) continue;
      const cutX = right > W + 1;
      const cutY = bottom > H + 1;
      if (!cutX && !cutY) continue;
      if (reported.some((p) => p.contains(el))) continue;
      reported.push(el);
      issues.push({ check: "clip", target: path(el), detail: `"${text(el)}" runs past the window (${cutX ? `right ${Math.round(r.right)} > ${W}` : ""}${cutX && cutY ? ", " : ""}${cutY ? `bottom ${Math.round(r.bottom)} > ${H}` : ""}) with nothing to scroll` });
    }
  }

  if (checks.includes("tables")) {
    // Chips and badges must show whole; long names may truncate when the full text is on hover.
    const BADGE = ".badge, .chip, .pill, .tag, .tag-chip, .port, .port-link, .endpoint, .lamp, .status, [class*=badge], [class*=chip], [class*=pill]";
    const LINKS = "a, [role=link], button";
    for (const cell of document.querySelectorAll("table.table td, table.table th, [role=gridcell], [role=rowheader]")) {
      if (hiddenFromUser(cell)) continue;
      const cr = visibleRect(cell);
      for (const el of cell.querySelectorAll(`${BADGE}, ${LINKS}`)) {
        if (hiddenFromUser(el) || el.closest(".column-resizer")) continue;
        const s = css(el);
        const truncated = s.overflowX !== "visible" && el.scrollWidth > el.clientWidth + 1;
        const r = el.getBoundingClientRect();
        const clipped = r.right > cr.right + 1 || r.left < cr.left - 1;
        if (!truncated && !clipped) continue;
        if (!el.matches(BADGE)) {
          const ellipsis = [el, ...[...cell.querySelectorAll("*")].filter((a) => a.contains(el))].some((a) => css(a).textOverflow === "ellipsis");
          const titledAncestor = el.closest("[title]");
          const titled = !!el.title || !!el.querySelector("[title]") || (!!titledAncestor && cell.contains(titledAncestor));
          if (ellipsis && titled) continue;
        }
        const table = cell.closest("table, [role=grid]");
        const index = [...cell.parentElement.children].indexOf(cell);
        // A long table's cells are positioned boxes that name their column by index.
        const column = cell.getAttribute("aria-colindex");
        const head = (column && table?.querySelector(`[role=columnheader][aria-colindex="${column}"]`)) || table?.querySelectorAll("thead th")[index];
        const header = head?.textContent?.trim() || `column ${column ?? index + 1}`;
        issues.push({ check: "tables", target: path(el), detail: `${truncated ? "truncated" : "clipped"} "${text(el)}" in "${header}" of ${table?.getAttribute("aria-label") ?? "a table"}${el.title ? " (has a title)" : ""}` });
      }
    }
  }

  if (checks.includes("forced")) {
    // In forced colors, borders and outlines survive; backgrounds and shadows don't. A control drawn
    // only by its background disappears.
    for (const el of controls()) {
      if (!el.matches("button, [role=button], [role=tab], [role=switch], [role=checkbox], [role=radio], [role=option], select")) continue;
      const s = css(el);
      const hasBorder = ["Top", "Right", "Bottom", "Left"].some((side) => parseFloat(s[`border${side}Width`]) > 0 && s[`border${side}Style`] !== "none");
      const hasText = (el.textContent || "").trim().length > 0 || el.querySelector("svg");
      if (!hasBorder && !hasText) issues.push({ check: "forced", target: path(el), detail: `"${text(el)}" has no border, text or icon in forced colors` });
    }
  }

  if (checks.includes("motion")) {
    for (const a of document.getAnimations()) {
      if (a.playState !== "running") continue;
      const t = a.effect?.getComputedTiming?.();
      const target = a.effect?.target;
      if (!t || !target || t.duration === 0 || (typeof t.duration === "number" && t.duration < 2)) continue;
      if (!(target instanceof Element) || hiddenFromUser(target)) continue;
      // Scroll-driven animations follow the scroll, not time.
      if (a.timeline && !(a.timeline instanceof DocumentTimeline)) continue;
      issues.push({ check: "motion", target: path(target), detail: `${a.animationName ?? a.constructor.name} runs ${t.iterations === Infinity ? "forever" : `${Math.round(t.duration)}ms`} under reduced motion` });
    }
  }

  return issues;
}

/** Runs in the page on the focused element: whether focus shows, and isn't hidden. */
function inPageFocus(forced) {
  const el = document.activeElement;
  if (!el || el === document.body || el === document.documentElement) return { skip: true };
  const css = (e) => getComputedStyle(e);
  const label = (el.getAttribute("aria-label") || el.textContent || el.getAttribute("placeholder") || "").trim().replace(/\s+/g, " ").slice(0, 50);
  const path = (e) => {
    const parts = [];
    for (let n = 0; e && e.nodeType === 1 && n < 4; e = e.parentElement, n++) {
      const cls = [...e.classList].filter((c) => !/^react-aria/.test(c)).slice(0, 2);
      parts.unshift(e.localName + (cls.length ? `.${cls.join(".")}` : ""));
    }
    return parts.join(" > ");
  };
  // Terminals and editors capture Tab; the check moves on.
  if (el.closest(".xterm")) return { skip: true, trap: true };
  // A code editor takes Tab for indenting; Escape, then Tab, leaves it, as it does for people.
  const editor = !!el.closest(".cm-editor");
  const shows = (e) => {
    const s = css(e);
    if (s.outlineStyle !== "none" && parseFloat(s.outlineWidth) > 0) return true;
    if (!forced && s.boxShadow !== "none") return true;
    for (const pseudo of ["::before", "::after"]) {
      const p = getComputedStyle(e, pseudo);
      if (p.content !== "none" && ((p.outlineStyle !== "none" && parseFloat(p.outlineWidth) > 0) || (!forced && p.boxShadow !== "none") || (parseFloat(p.borderTopWidth) > 0 && p.borderTopStyle !== "none"))) return true;
    }
    return false;
  };
  // React Aria focuses hidden inputs and rows; the ring is on the control around them.
  const candidates = [el];
  for (let a = el.parentElement, n = 0; a && n < 3; a = a.parentElement, n++) if (a.matches("[data-focus-visible], [data-focus-within], label, .switch, .checkbox, .radio-chip")) candidates.push(a);
  for (const c of el.querySelectorAll(":scope > *")) candidates.push(c);
  const visible = candidates.some(shows);
  // 2.4.11: the focused element is at least partly in view and not covered by something sticky.
  const r = el.getBoundingClientRect();
  const big = r.width > 2 && r.height > 2;
  const probe = big ? el : candidates.find((c) => c !== el && c.getBoundingClientRect().width > 2) ?? el;
  const pr = probe.getBoundingClientRect();
  const points = [
    [pr.left + pr.width / 2, pr.top + pr.height / 2],
    [pr.left + 3, pr.top + 3],
    [pr.right - 3, pr.bottom - 3],
  ];
  const unobscured = points.some(([x, y]) => {
    if (x < 0 || y < 0 || x > innerWidth || y > innerHeight) return false;
    const hit = document.elementFromPoint(x, y);
    return !!hit && (probe.contains(hit) || hit.contains(probe) || el.contains(hit) || hit === el);
  });
  return { skip: false, target: path(el), label, visible, unobscured, editor };
}

// ───────────── Run ─────────────

function locate(page, target, pseudo = false) {
  if (typeof target === "string") {
    // In the pseudo-locale a selector's English text matches its accented form too.
    const parts = pseudo && hasTextParts(target);
    if (parts) return page.locator(parts[0]).filter({ hasText: pseudoName(parts[1]) }).first();
    return page.locator(target).first();
  }
  // In the pseudo-locale the English name matches its accented form too.
  const name = pseudo ? pseudoName(target.name, target.exact) : target.name;
  return page.getByRole(target.role, { name, exact: target.exact }).first();
}

/**
 * Entrances and exits (rows fading in, popovers closing) would otherwise be measured mid-fade, and a
 * smooth scroll to a section mid-scroll.
 */
async function settle(page, { quiet = false } = {}) {
  await page.waitForFunction(
    async () => {
      const offsets = () => [...document.querySelectorAll("main, main *")].reduce((n, e) => n + e.scrollTop, 0);
      const before = offsets();
      await new Promise((r) => setTimeout(r, 120));
      return offsets() === before;
    },
    null,
    { timeout: 3000 },
  ).catch(() => {});
  // Pages with live content (Diagnostics' call log, the keyboard list as it measures) keep
  // changing for a moment after load; checking mid-update made results flaky. Wait for 300 ms
  // without DOM changes, or 3 s at most for content that never stops.
  if (quiet)
    await page.evaluate(
      () =>
        new Promise((resolve) => {
          const root = document.querySelector("main") ?? document.body;
          let timer;
          const observer = new MutationObserver(() => {
            clearTimeout(timer);
            timer = setTimeout(done, 300);
          });
          const deadline = setTimeout(done, 3000);
          function done() {
            observer.disconnect();
            clearTimeout(timer);
            clearTimeout(deadline);
            resolve();
          }
          observer.observe(root, { subtree: true, childList: true, characterData: true });
          timer = setTimeout(done, 300);
        }),
    );
  await page.evaluate(() => {
    for (const a of document.getAnimations()) {
      try {
        if (a.timeline instanceof DocumentTimeline && a.effect?.getComputedTiming().iterations !== Infinity) a.finish();
      } catch {
        // Some animations can't jump to their end; they don't matter here.
      }
    }
  });
}

/** Whether a target is partly behind a sticky header, or partly scrolled out of its scroll area
 * (scrolled content, not a small target). */
function underStickyHeader(page, selector) {
  return page.evaluate((sel) => {
    const el = document.querySelector(sel);
    if (!el) return false;
    const r = el.getBoundingClientRect();
    for (let p = el.parentElement; p; p = p.parentElement) {
      if (!/auto|scroll/.test(getComputedStyle(p).overflowY)) continue;
      const c = p.getBoundingClientRect();
      if (r.top < c.top || r.bottom > c.bottom) return true;
      break;
    }
    return [...document.querySelectorAll("main *")].some((s) => {
      if (getComputedStyle(s).position !== "sticky" || s.contains(el)) return false;
      const h = s.getBoundingClientRect();
      return r.top < h.bottom && r.bottom > h.top && r.left < h.right && r.right > h.left;
    });
  }, selector);
}

/** Whether a toast lies over part of a target outside it. A toast leaves on its own or by its close
 * button, and the main pane keeps a focused control clear of it (docs/accessibility.md). */
function underToast(page, selector) {
  return page.evaluate((sel) => {
    const el = document.querySelector(sel);
    if (!el || el.closest(".toast-region")) return false;
    const r = el.getBoundingClientRect();
    return [...document.querySelectorAll(".toast-region .toast")].some((t) => {
      const o = t.getBoundingClientRect();
      return r.top < o.bottom && r.bottom > o.top && r.left < o.right && r.right > o.left;
    });
  }, selector);
}

/**
 * Whether a scroller is the list a search field moves through by aria-activedescendant, as the
 * command palette's is (`aria-controls` and `aria-autocomplete="list"` on the field). The arrow keys,
 * Home, End and the page keys reach every item from the field, so the list isn't a tab stop; axe
 * accepts that only when the field is a combobox.
 */
function listOfAField(page, selector) {
  return page.evaluate((sel) => {
    const el = document.querySelector(sel);
    return !!el?.id && !!document.querySelector(`input[aria-autocomplete="list"][aria-controls~="${CSS.escape(el.id)}"]`);
  }, selector);
}

async function runSteps(page, steps = [], pseudo = false) {
  for (const step of steps) {
    if (step.wait) await page.waitForTimeout(step.wait);
    else if (step.press) await page.keyboard.press(step.press);
    else if (step.type) await page.keyboard.type(step.type);
    else if (step.focus) await page.locator(step.focus).first().focus();
    else if (step.click) await locate(page, step.click, pseudo).click({ button: step.button, timeout: 10000 });
    else if (step.fill) await locate(page, step.fill, pseudo).fill(step.fill.value, { timeout: 5000 });
    else if (step.go) await page.evaluate((h) => (location.hash = h), step.go);
    if (!step.wait) await page.waitForTimeout(250);
  }
}

const browser = await launchBrowser();
const results = [];
const probes = {};
const started = Date.now();

/**
 * What a returning user has stored: the app loaded once and left until it stops writing. Each route
 * starts from it, so a notice the app shows only once (an engine update, say) doesn't cover every
 * route's first visit.
 */
async function returningUser() {
  const context = await browser.newContext();
  try {
    const page = await context.newPage();
    await page.goto(`${base}#/containers`, { waitUntil: "load" });
    const loaded = Date.now();
    let last = "";
    let quietSince = loaded;
    while (Date.now() - loaded < 15000) {
      await page.waitForTimeout(250);
      const now = await page.evaluate(() => JSON.stringify(Object.entries(localStorage).sort()));
      if (now !== last) [last, quietSince] = [now, Date.now()];
      else if (Date.now() - quietSince >= 2000 && Date.now() - loaded >= 4000) break;
    }
    return await context.storageState();
  } finally {
    await context.close().catch(() => {});
  }
}
const returning = await returningUser();

/** Audits one route in one mode, in a context of its own, so no route sees what another stored. */
async function audit(r, modeName, errors) {
  const mode = MODE[modeName];
  const found = [];
  const report = (check, target, detail) => found.push({ route: r.id, mode: modeName, check, target, detail });
  const context = await browser.newContext({ storageState: returning, viewport: mode.viewport, reducedMotion: mode.reduced ? "reduce" : "no-preference", forcedColors: mode.forced ? "active" : "none", colorScheme: mode.theme });
  try {
    await context.addInitScript(
      ([theme, density, language]) => {
        if (location.protocol.startsWith("http")) localStorage.setItem("quayside.preferences.v1", JSON.stringify({ theme, ...(density ? { density } : {}), ...(language ? { language } : {}) }));
      },
      [mode.theme, mode.density ?? null, mode.language ?? null],
    );
    const page = await context.newPage();
    page.on("pageerror", (e) => errors.push(e.message));
    await auditPage(page, r, modeName, mode, report);
  } catch (error) {
    // One route that throws is a finding for that route; the other workers carry on.
    report("crash", r.route, String(error?.message ?? error).split("\n")[0]);
  } finally {
    await context.close().catch(() => {});
  }
  return found;
}

/** A route's `?` switches with a mode's flags added to any it turns on itself. */
function withFlags(search, flags = []) {
  if (!flags.length) return search;
  const params = new URLSearchParams(search);
  const named = (params.get("flags") ?? "").split(",").filter(Boolean);
  if (!named.includes("all")) params.set("flags", [...new Set([...named, ...flags])].join(","));
  return `?${params.toString().replaceAll("%2C", ",")}`;
}

async function auditPage(page, r, modeName, mode, report) {
  const [route, hash] = r.route.startsWith("?") ? [r.route.slice(0, r.route.indexOf("#")), r.route.slice(r.route.indexOf("#"))] : ["", r.route];
  const search = withFlags(route, mode.flags);
  try {
    await page.goto(`${base}${search}${hash}`, { waitUntil: "load" });
    if (!mode.reduced) await page.addStyleTag({ content: STILL });
    if (mode.rootFont) await page.evaluate((size) => (document.documentElement.style.fontSize = size), mode.rootFont);
    await page.waitForTimeout(1100);
    await runSteps(page, r.steps, mode.language === "pseudo");
    await page.waitForTimeout(300);
  } catch (error) {
    report("steps", r.route, String(error.message).split("\n")[0]);
    return;
  }

  await settle(page, { quiet: true });

  if (mode.checks.includes("axe")) {
    const { violations } = await axeFor(page).analyze();
    for (const v of violations) {
      for (const n of v.nodes.slice(0, 4)) {
        // Scrolled content slides under the pinned page header, and a toast lies over the page while it
        // shows; a target caught under either isn't too small.
        if (v.id === "target-size" && /obscured/.test(n.failureSummary ?? "") && ((await underStickyHeader(page, n.target[0])) || (await underToast(page, n.target[0])))) continue;
        if (v.id === "scrollable-region-focusable" && (await listOfAField(page, n.target[0]))) continue;
        report(`axe:${v.id}`, n.target.join(" "), `${v.impact}: ${n.failureSummary?.split("\n").slice(1, 2).join(" ").trim() ?? v.help} ${n.html.slice(0, 120)}`);
      }
    }
  }
  let issues = await page.evaluate(inPageAudit, mode.checks);
  // A page that's still changing (a build moving from step to step, a toast sliding in) can be
  // caught between a text change and the layout that makes room for it. Layout findings count only
  // when a second look a moment later finds them again.
  if (issues.some((i) => LAYOUT_CHECKS.has(i.check))) {
    await page.waitForTimeout(400);
    await settle(page, { quiet: true });
    const again = new Set((await page.evaluate(inPageAudit, mode.checks)).map((i) => `${i.check}|${i.target}`));
    issues = issues.filter((i) => !LAYOUT_CHECKS.has(i.check) || again.has(`${i.check}|${i.target}`));
  }
  for (const issue of issues) report(issue.check, issue.target, issue.detail);

  if (mode.checks.includes("focus") && !r.steps?.some((s) => s.click || s.press)) {
    await page.evaluate(() => document.querySelector("main")?.focus());
    const seen = new Set();
    for (let i = 0; i < tabStops; i++) {
      await page.keyboard.press("Tab");
      await settle(page);
      const f = await page.evaluate(inPageFocus, !!mode.forced);
      if (f.trap) break;
      if (f.skip) continue;
      const key = `${f.target}|${f.label}`;
      if (seen.has(key)) break;
      seen.add(key);
      if (!f.visible) report("focus-visible", f.target, `no focus indicator on "${f.label}"`);
      if (!f.unobscured) report("focus-obscured", f.target, `"${f.label}" is hidden or covered when focused`);
      if (f.editor) await page.keyboard.press("Escape");
    }
  }

  if (r.probe && modeName === "light") {
    probes[r.id] = await page
      .locator(r.probe)
      .first()
      .ariaSnapshot({ timeout: 2000 })
      .catch((e) => `(no ${r.probe}: ${String(e.message).split("\n")[0]})`);
    const live = await page.evaluate(() => [...document.querySelectorAll("[aria-live], [role=status], [role=alert], [role=log]")].map((e) => `${e.localName}.${[...e.classList].slice(0, 2).join(".")} role=${e.getAttribute("role") ?? ""} live=${e.getAttribute("aria-live") ?? ""} busy=${e.getAttribute("aria-busy") ?? ""} "${(e.textContent ?? "").trim().slice(0, 60)}"`));
    probes[`${r.id} (live regions)`] = live.join("\n");
  }

  if (shotsDir && ["forced", "narrow", "text200", "pseudo"].includes(modeName)) {
    mkdirSync(join(shotsDir, modeName), { recursive: true });
    // Screenshots are for people reading a failed run, not a check: one a busy runner can't take in time is a warning.
    await page
      .screenshot({ path: join(shotsDir, modeName, `${r.id}.png`), timeout: 15000 })
      .catch((e) => console.warn(`${r.id} [${modeName}] no screenshot: ${String(e.message).split("\n")[0]}`));
  }
}

for (const modeName of modes) {
  const errors = [];
  const found = new Array(routes.length);
  let next = 0;
  // Routes share nothing, so a few run at once; the report keeps route order.
  await Promise.all(
    Array.from({ length: Math.min(workers, routes.length) }, async () => {
      for (let i = next++; i < routes.length; i = next++) found[i] = await audit(routes[i], modeName, errors);
    }),
  );
  results.push(...found.flat());
  for (const e of [...new Set(errors)]) results.push({ route: "(page)", mode: modeName, check: "pageerror", target: "", detail: e });
}

await browser.close();
await server?.close();

// ───────────── Report ─────────────

mkdirSync(dirname(jsonOut), { recursive: true });
writeFileSync(jsonOut, JSON.stringify({ base, modes, shard: shard ?? null, routes: routes.map((r) => r.id), results, probes }, null, 2));
const byCheck = new Map();
for (const r of results) byCheck.set(r.check, (byCheck.get(r.check) ?? 0) + 1);
for (const r of results) console.log(`${r.route} [${r.mode}] ${r.check}: ${r.target}\n    ${r.detail}`);
console.log(`\n${routes.length} routes${shard ? ` (shard ${shard} of ${chosen.length})` : ""} × ${modes.length} modes in ${Math.round((Date.now() - started) / 1000)}s with ${workers} worker${workers === 1 ? "" : "s"}. Report: ${jsonOut}`);
console.log(results.length === 0 ? "PASS: no issues" : `FAIL: ${results.length} issues (${[...byCheck].map(([k, v]) => `${k} ${v}`).join(", ")})`);
process.exit(results.length === 0 || reportOnly ? 0 : 1);
