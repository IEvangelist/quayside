// A remote engine's ports on this computer (docs/specs/remote-ports.md): journeys for the flow
// runner (e2e/flows.mjs) and extra routes for the accessibility audit (e2e/a11y-demo.mjs).
//
// Scenarios come from demo/fixtures/features/remote-ports.ts, and each adds build-box and gpu-lab
// (w2-remote-engines.ts). A flow switches to build-box first, as a person does. In the demo, port
// 8080 is taken on this computer, so a forward of build-box's 8080 listens on localhost:8081.

const at = (scenario, route) => `?scenario=remote-ports-${scenario}${route}`;
const SWITCHER = { role: "button", name: /^Engine/ };
const table = { role: "grid", name: "Published ports" };
/** A row by its address, whole: localhost:80 doesn't match localhost:8080. */
const row = (address) => ({ role: "row", hasText: new RegExp(`${address.replace(/[\\^$.*+?()[\]{}|:]/g, "\\$&")}(?!\\d)`), within: table });
const opener = "plugin:opener|open_url";

/** Switches to a remote engine from the switcher, and waits until it's the one in use. */
const use = (name) => [
  { waitFor: SWITCHER },
  { click: SWITCHER },
  { click: { role: "button", name: new RegExp(`^${name}`) } },
  { waitFor: { css: ".statusbar .remote-status", text: name } },
];
/** The same, for the accessibility audit's steps. */
const useBuildBox = [{ wait: 600 }, { click: SWITCHER }, { wait: 600 }, { click: { role: "button", name: /^build-box/ } }, { wait: 1200 }];

/** Extra routes for e2e/a11y-demo.mjs. `--only remote-ports` runs them all. */
export const a11y = [
  { id: "remote-ports", route: at("ready", "#/containers"), steps: [...useBuildBox, { go: "#/ports" }, { wait: 900 }], probe: ".ports-table" },
  { id: "remote-ports-forwarded", route: at("forwarded", "#/containers"), steps: [...useBuildBox, { go: "#/ports" }, { wait: 900 }], probe: ".ports-table" },
  { id: "remote-ports-container", route: at("forwarded", "#/containers"), steps: [...useBuildBox, { go: "#/containers/shop-web-1" }, { wait: 900 }], probe: ".remote-endpoints" },
  // The Services tab, whose Ports column links the forwarded ports; the graph shrinks under the facts.
  { id: "remote-ports-app", route: at("app", "#/containers"), steps: [...useBuildBox, { go: "#/apps/shop?tab=services" }, { wait: 900 }], probe: ".remote-app" },
  {
    id: "remote-ports-refused",
    route: at("refused", "#/containers"),
    // A short window (narrow, pseudo) folds the facts, Endpoints among them, into one line that opens
    // them. The click takes the last of the page's heading and that line: the line where it shows,
    // and the heading, which does nothing, where the facts already show.
    steps: [...useBuildBox, { go: "#/containers/shop-api-1" }, { wait: 900 }, { click: "main h1:visible, .facts-line-items:visible >> nth=-1" }, { click: ".remote-endpoint .btn" }, { wait: 1200 }],
    probe: ".remote-endpoints",
  },
  {
    id: "remote-ports-names",
    route: `?flags=local-domains&scenario=remote-ports-forwarded#/containers`,
    steps: [...useBuildBox, { go: "#/settings?section=local-domains" }, { wait: 1200 }],
    probe: ".domains-names",
  },
];

export const flows = [
  {
    id: "remote-ports-forward-one",
    title: "On a remote engine, forward one published port to this computer from the Ports page, open it at localhost, then stop forwarding it",
    route: at("ready", "#/containers"),
    steps: [
      ...use("build-box"),
      { go: "#/ports" },
      { waitFor: row("build-box.lan:3000"), text: "Not forwarded" },
      { expect: row("build-box.lan:3000"), text: "Every interface on build-box" },
      { expect: row("build-box.lan:3000"), text: "Remote host" },
      // Nothing asks this computer who holds a port that's on build-box.
      { expectIpc: { cmd: "host_port_owners", args: { ports: (ports) => ports.includes(3000) }, count: 0 } },
      { shot: "not-forwarded" },
      { click: { role: "button", name: "Forward build-box.lan:3000 to this computer" } },
      { expectIpc: { cmd: "remote_port_forward", args: { port: 3000 } } },
      { waitFor: row("localhost:3000"), text: "build-box.lan:3000" },
      { expect: row("localhost:3000"), text: "HTTP 200" },
      { expect: row("localhost:3000"), text: "SSH forward" },
      { expect: { role: "alertdialog", name: /build-box\.lan:3000 opens at localhost:3000/ } },
      { expect: { text: "1 forwarded here" } },
      { click: { role: "button", name: "Open localhost:3000 in your browser" } },
      { expectIpc: { cmd: opener, args: { url: "http://localhost:3000/" } } },
      { shot: "forwarded" },
      { click: { role: "button", name: "More actions for localhost:3000" } },
      { click: { role: "menuitem", name: "Stop Forwarding" } },
      { expectIpc: { cmd: "remote_port_unforward", args: { id: /:3000$/ } } },
      { waitFor: row("build-box.lan:3000"), text: "Not forwarded" },
      { expect: row("localhost:3000"), count: 0 },
    ],
  },
  {
    id: "remote-ports-taken",
    title: "Forward a port that's taken on this computer from a container's page: it listens on the next free port, and says why",
    route: at("ready", "#/containers"),
    steps: [
      ...use("build-box"),
      { go: "#/containers/shop-web-1" },
      { waitFor: { css: ".remote-endpoint", text: "build-box.lan:8080" } },
      { click: { role: "button", name: "Forward to This Computer" } },
      { expectIpc: { cmd: "remote_port_forward", args: { port: 80 } } },
      { waitFor: { role: "button", name: /^localhost:8081 to build-box\.lan:8080/ } },
      { expect: { text: "localhost:8081, since 8080 is taken here" } },
      { expect: { role: "alertdialog", name: /opens at localhost:8081/ }, text: "since 8080 is taken here" },
      { click: { role: "button", name: /^localhost:8081 to build-box\.lan:8080/ } },
      { expectIpc: { cmd: opener, args: { url: "http://localhost:8081" } } },
      // Open in Browser in the header opens the port here too.
      { click: { role: "button", name: "Open in Browser", exact: true } },
      { expectIpc: { cmd: opener, args: { url: "http://localhost:8081" } } },
      { shot: "moved" },
      { go: "#/ports" },
      { waitFor: row("localhost:8081"), text: "build-box.lan:8080, since 8080 is taken here" },
    ],
  },
  {
    id: "remote-ports-app",
    title: "Forward an app's ports with one switch, and a container of the app that starts later joins them",
    route: at("ready", "#/containers"),
    steps: [
      ...use("build-box"),
      { go: "#/containers/shop-web-1" },
      { click: { role: "button", name: "Stop", exact: true } },
      { expectIpc: { cmd: "container_action", args: { action: "stop" } } },
      { waitFor: { text: "Exited" } },
      { go: "#/apps/shop" },
      { waitFor: { role: "switch", name: "Forward This App's Ports" } },
      { expect: { role: "switch", name: "Forward This App's Ports", state: "unchecked" } },
      { expect: { text: "Its ports open on build-box." } },
      { click: { role: "switch", name: "Forward This App's Ports" }, force: true },
      { expectIpc: { cmd: "remote_app_forward", args: { name: "shop", on: true } } },
      { waitFor: { role: "button", name: /^localhost:3000 to build-box\.lan:3000/ } },
      { expect: { role: "switch", name: "Forward This App's Ports", state: "checked" } },
      { expect: { text: "1 of its ports open at localhost here" } },
      { go: "#/containers/shop-web-1" },
      { click: { role: "button", name: "Start", exact: true } },
      { expectIpc: { cmd: "container_action", args: { action: "start" } } },
      { waitFor: { role: "button", name: /^localhost:8081 to build-box\.lan:8080/ } },
      { go: "#/apps/shop" },
      { waitFor: { text: "2 of its ports open at localhost here" } },
      { expect: { role: "button", name: /^localhost:8081 to / } },
      { shot: "app-forwarded" },
      { click: { role: "switch", name: "Forward This App's Ports" }, force: true },
      { expectIpc: { cmd: "remote_app_forward", args: { name: "shop", on: false } } },
      { expect: { role: "button", name: /^localhost:3000 to / }, count: 0 },
      { expect: { text: "Its ports open on build-box." } },
    ],
  },
  {
    id: "remote-ports-app-kept",
    title: "An app whose ports are kept forwarded gets them back when its engine is in use again",
    route: at("app", "#/containers"),
    steps: [
      ...use("build-box"),
      { go: "#/apps/shop" },
      { waitFor: { role: "switch", name: "Forward This App's Ports" } },
      { expect: { role: "switch", name: "Forward This App's Ports", state: "checked" } },
      { expect: { role: "button", name: /^localhost:8081 to / } },
      { expect: { role: "button", name: /^localhost:3000 to / } },
      ...use("gpu-lab"),
      ...use("build-box"),
      { go: "#/apps/shop" },
      { waitFor: { role: "button", name: /^localhost:3000 to / } },
      { expect: { role: "switch", name: "Forward This App's Ports", state: "checked" } },
    ],
  },
  {
    id: "remote-ports-refused",
    title: "A host that won't forward ports says so, with what to change on it, and Try Again",
    route: at("refused", "#/containers"),
    steps: [
      ...use("build-box"),
      { go: "#/containers/shop-api-1" },
      { click: { role: "button", name: "Forward to This Computer" } },
      { expectIpc: { cmd: "remote_port_forward", args: { port: 3000 } } },
      { waitFor: { text: "build-box refused the forward: AllowTcpForwarding is off there." } },
      { expect: { text: "Set AllowTcpForwarding yes in /etc/ssh/sshd_config on build-box.lan" } },
      { expect: { role: "alertdialog", name: /Couldn't forward build-box\.lan:3000/ } },
      { expect: { role: "button", name: "Try Again" } },
      { shot: "refused" },
      { go: "#/ports" },
      { waitFor: row("build-box.lan:3000"), text: "Can't forward" },
      { expect: { role: "radio", name: /^Problems \(1\)/ } },
      { click: { role: "button", name: "Forward build-box.lan:3000 to this computer" } },
      { expectIpc: { cmd: "remote_port_forward", args: { port: 3000 } } },
      { waitFor: row("build-box.lan:3000"), text: "Can't forward" },
    ],
  },
  {
    id: "remote-ports-names",
    title: "With local domains on, a remote container's name opens its forwarded port, and a name whose port isn't forwarded waits with the button",
    route: `?flags=local-domains&scenario=remote-ports-forwarded#/containers`,
    steps: [
      ...use("build-box"),
      { go: "#/settings?section=local-domains" },
      { waitFor: { role: "button", name: "Open web.shop.localhost" } },
      { expect: { role: "list", name: "Names waiting for a forward" } },
      { expect: { role: "listitem", hasText: "api.shop.localhost", within: { role: "list", name: "Names waiting for a forward" } }, text: "Forward its port to use this name" },
      { expect: { role: "button", name: "Open api.shop.localhost" }, count: 0 },
      { shot: "waiting" },
      { click: { role: "button", name: "Forward to This Computer, for api.shop.localhost" } },
      { expectIpc: { cmd: "remote_port_forward", args: { port: 3000 } } },
      { waitFor: { role: "button", name: "Open api.shop.localhost" } },
      { expect: { role: "listitem", hasText: "api.shop.localhost", within: { role: "list", name: "Names waiting for a forward" } }, count: 0 },
      { go: "#/ports" },
      { waitFor: row("localhost:8081"), text: "web.shop.localhost" },
    ],
  },
  {
    id: "remote-ports-switch-engines",
    title: "Switching engines stops every forward: back on build-box, its ports are on the host again",
    route: at("forwarded", "#/containers"),
    steps: [
      ...use("build-box"),
      { go: "#/ports" },
      { waitFor: row("localhost:8081") },
      { expect: row("localhost:18888"), text: "build-box.lan:18888" },
      ...use("gpu-lab"),
      { expect: row("localhost:8081"), count: 0 },
      { click: SWITCHER },
      { click: { role: "button", name: /Use Docker Engine/ } },
      { waitFor: { css: ".statusbar .remote-chip", state: "detached" } },
      { waitFor: row("localhost:8080") },
      { expect: { text: "forwarded here" }, count: 0 },
      ...use("build-box"),
      { waitFor: row("build-box.lan:8080"), text: "Not forwarded" },
      { expect: row("build-box.lan:18888"), text: "Not forwarded" },
    ],
  },
  {
    id: "remote-ports-small-dark",
    title: "The Ports page with forwards, and a container's forwarded port, fit the smallest window in dark",
    route: at("forwarded", "#/containers"),
    theme: "dark",
    viewport: { width: 960, height: 640 },
    steps: [
      ...use("build-box"),
      { go: "#/ports" },
      { waitFor: row("localhost:8081"), text: "since 8080 is taken here" },
      { shot: "ports-small-dark" },
      { axe: { include: ".ports-table" } },
      { go: "#/apps/shop" },
      // At the smallest window the app's facts, its forwards among them, fold into one line that opens them.
      { click: { role: "button", name: "Show Details", exact: true } },
      { waitFor: { css: ".remote-app" } },
      { shot: "app-small-dark" },
      { axe: { include: ".remote-app" } },
    ],
  },
];
