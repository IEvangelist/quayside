// A container's live connections (docs/specs/container-connections.md): journeys for the flow
// runner (e2e/flows.mjs) and extra routes for the accessibility audit (e2e/a11y-demo.mjs).
// Fixtures: demo/fixtures/features/container-connections.ts.

const at = (scenario, route) => `${scenario ? `?scenario=container-connections-${scenario}` : ""}${route}`;
const SECTION = { role: "region", name: "Connections" };
const incoming = { role: "table", name: /^Connect to it/ };
const outgoing = { role: "table", name: /^It connects to/ };
const row = (table, hasText) => ({ role: "row", hasText, within: table });

export const a11y = [
  { id: "container-connections", route: at(null, "#/containers/shop-api-1?tab=network"), steps: [{ wait: 900 }], probe: ".connections" },
  { id: "container-connections-needs-helper", route: at("needs-helper", "#/containers/shop-api-1?tab=network"), steps: [{ wait: 900 }], probe: ".connections-helper" },
];

export const flows = [
  {
    id: "container-connections-watch",
    title: "Open a container's Network tab and see what connects to it and what it connects to, then follow a peer to its own connections",
    route: at(null, "#/containers/shop-api-1?tab=network"),
    steps: [
      { waitFor: SECTION, text: "Quayside looks every 5 seconds" },
      { expectIpc: { cmd: "container_connections", args: { allowPull: false } } },
      { expect: SECTION, text: "It listens on 3000." },
      { expect: row(incoming, /shop-web-1/), text: "2 open" },
      { expect: row(incoming, /Engine host/), text: "Closed" },
      { expect: row(outgoing, /shop-db-1/), text: "postgres" },
      { expect: row(outgoing, /shop-db-1/), text: "3 open" },
      { expect: row(outgoing, /140\.82\.112\.22/), text: "https" },
      { expect: row(outgoing, /140\.82\.112\.22/), text: "Closed" },
      { shot: "watching" },
      { click: { role: "link", name: "shop-db-1", within: outgoing } },
      { waitFor: row(incoming, /shop-api-1/), text: "3 open" },
      { expect: row(incoming, /shop-worker-1/), text: "1 open" },
      { expect: { role: "table", name: /^It connects to/ }, count: 0 },
      { expect: SECTION, text: "It hasn't connected anywhere yet." },
    ],
  },
  {
    id: "container-connections-pull-helper",
    title: "Without the helper image, pull it from the Connections section and start watching",
    route: at("needs-helper", "#/containers/shop-api-1?tab=network"),
    steps: [
      { waitFor: SECTION, text: "It needs busybox:1.37 (about 2 MB) first" },
      { expect: incoming, count: 0 },
      { shot: "needs-helper" },
      { click: { role: "button", name: "Pull Helper and Watch" } },
      { expectIpc: { cmd: "container_connections", args: { allowPull: true } } },
      { waitFor: row(outgoing, /shop-cache-1/), text: "redis" },
    ],
  },
  {
    id: "container-connections-quiet-and-stopped",
    title: "A container with no connections says so and lists what it listens on, and a stopped one asks to be started",
    route: at(null, "#/containers/aspire-dashboard?tab=network"),
    steps: [
      { waitFor: SECTION, text: "Nothing has connected to aspire-dashboard" },
      { expect: SECTION, text: "It listens on 18888, 18889." },
      { go: "#/containers/scratchpad?tab=network" },
      { waitFor: SECTION, text: "Start scratchpad to see what connects to it" },
    ],
  },
  {
    id: "container-connections-fails",
    title: "When the engine refuses to look, the section says why",
    route: at("fails", "#/containers/shop-api-1?tab=network"),
    steps: [{ waitFor: SECTION, text: "Couldn't read its connections" }, { expect: SECTION, text: "cannot join network namespace" }],
  },
];
