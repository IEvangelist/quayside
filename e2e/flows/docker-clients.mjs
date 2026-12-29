// Docker clients (docs/specs/docker-clients.md): Settings > Docker API's Copy for menu, which gives
// each client the DOCKER_HOST it reads, and the Tests page's trace for each container a traced run
// made. Scenarios come from demo/fixtures/features/docker-clients.ts, and the default pipe someone
// else holds from demo/fixtures/features/sec-dockerapi-pipe.ts.

const SECTION = "#/settings?section=docker-api";
const INVENTORY = "c525bce85f6cb8f29e8f3b4810177f085345e6f6be64605746841eb665183721";
const SESSION = `#/tests/${INVENTORY}`;
const COPY_FOR = { role: "button", name: "Copy for… Quayside's pipe" };
const DIALOG = { role: "dialog", name: "DOCKER_HOST for each client" };
const inDialog = (target) => ({ ...target, within: DIALOG });
const NODE_SERVED = "Reads no pipe from DOCKER_HOST. Leave it unset and it uses Windows' default pipe, which Quayside serves now.";

/** Lets the page write to and read from the clipboard, as the app's webview does. */
const allowClipboard = {
  run: ({ page, base }) => page.context().grantPermissions(["clipboard-read", "clipboard-write"], { origin: new URL(base).origin }),
  title: "Allow the clipboard",
};

/** Reads the clipboard and checks it is `text`. */
const clipboardIs = (text) => ({
  run: async ({ page }) => {
    const got = await page.evaluate(() => navigator.clipboard.readText());
    if (got !== text) throw new Error(`The clipboard has "${got}", not "${text}".`);
  },
  title: `The clipboard has ${text}`,
});

// The pseudo mode renames the buttons, so each Copy for is found by its place: Quayside's pipe is
// the first row, the default pipe the second.
const copyForRow = (row) => `.docker-endpoint:nth-child(${row}) button[aria-expanded]`;

/** Extra routes for e2e/a11y-demo.mjs. `--only docker-clients` runs them all. */
export const a11y = [
  { id: "docker-clients-copy-for", route: SECTION, steps: [{ click: copyForRow(1) }, { wait: 300 }] },
  { id: "docker-clients-copy-for-default", route: SECTION, steps: [{ click: copyForRow(2) }, { wait: 300 }] },
  { id: "docker-clients-traced", route: `?scenario=docker-clients-traced${SESSION}` },
  { id: "docker-clients-tests-empty", route: "?scenario=w2-testcontainers-empty#/tests" },
];

/** Journeys for the flow runner (e2e/flows.mjs). docs/testing.md describes each key and step. */
export const flows = [
  {
    id: "docker-clients-copy-for",
    title: "Copy Quayside's pipe for .NET, then for the docker CLI, Go, Java and Python, and read what Node.js does instead",
    route: SECTION,
    steps: [
      allowClipboard,
      { click: COPY_FOR },
      { expect: DIALOG },
      { expect: inDialog({ text: "npipe:////./pipe/quayside-docker" }) },
      { expect: inDialog({ text: "npipe://./pipe/quayside-docker" }) },
      { expect: inDialog({ text: NODE_SERVED }) },
      { expect: inDialog({ css: ".lamp", hasText: "Uses the default pipe" }) },
      { shot: "copy-for" },
      { click: inDialog({ role: "button", name: "Copy DOCKER_HOST for .NET" }) },
      { waitFor: { text: "Copied DOCKER_HOST for .NET" } },
      clipboardIs("npipe://./pipe/quayside-docker"),
      { click: inDialog({ role: "button", name: "Copy DOCKER_HOST for the docker CLI, Go, Java and Python" }) },
      clipboardIs("npipe:////./pipe/quayside-docker"),
      { press: "Escape" },
      { expect: DIALOG, count: 0 },
      { expect: COPY_FOR, state: "focused" },
      { axe: true },
    ],
  },
  {
    id: "docker-clients-copy-for-default",
    title: "Windows' default pipe needs no DOCKER_HOST for Node.js, and still has each client's form to copy",
    route: SECTION,
    steps: [
      { click: { role: "button", name: "Copy for… the default pipe" } },
      { expect: inDialog({ text: "npipe:////./pipe/docker_engine" }) },
      { expect: inDialog({ text: "npipe://./pipe/docker_engine" }) },
      { expect: inDialog({ text: "Finds this pipe by itself. Leave DOCKER_HOST unset." }) },
    ],
  },
  {
    id: "docker-clients-copy-for-taken",
    title: "With Podman serving Windows' default pipe, the Node.js line says it reaches another program",
    route: SECTION,
    scenario: "sec-dockerapi-pipe-podman",
    steps: [
      { click: COPY_FOR },
      { expect: inDialog({ text: "Reads no pipe from DOCKER_HOST, so it uses Windows' default pipe, which another program holds now." }) },
      { expect: inDialog({ css: ".lamp", hasText: "Reaches another program" }) },
      { expect: { role: "button", name: "Copy for… the default pipe" }, count: 0 },
    ],
  },
  {
    id: "docker-clients-copy-for-off",
    title: "With the default pipe turned off, the Node.js line says it can't reach Quayside from Windows",
    route: SECTION,
    steps: [
      { click: { role: "switch", name: "Also serve Windows' default Docker pipe when it's free" }, force: true },
      { expectIpc: { cmd: "docker_api_set", args: { enabled: true, claimDefault: false } } },
      { waitFor: { text: "Turned off in Settings." } },
      { click: COPY_FOR },
      { expect: inDialog({ text: "Reads no pipe from DOCKER_HOST, and Quayside isn't serving Windows' default pipe, so it can't reach Quayside from Windows." }) },
      { expect: inDialog({ css: ".lamp", hasText: "Can't reach Quayside" }) },
    ],
  },
  {
    id: "docker-clients-copy-for-mac",
    title: "On a Mac the endpoint is a socket every client reads the same way, so there's one address and no Copy for",
    route: SECTION,
    os: "mac",
    steps: [
      { waitFor: { role: "heading", name: "Docker API" } },
      { expect: { role: "button", name: /^Copy DOCKER_HOST for Quayside's pipe/ } },
      { expect: { role: "button", name: /^Copy for…/ }, count: 0 },
    ],
  },
  {
    id: "docker-clients-small-dark",
    title: "Copy for fits the smallest window in dark mode",
    route: SECTION,
    theme: "dark",
    viewport: { width: 960, height: 640 },
    steps: [
      { run: ({ page }) => page.locator("#settings-docker-api .docker-endpoints").scrollIntoViewIfNeeded(), title: "Scroll to where clients connect" },
      { click: COPY_FOR },
      { expect: DIALOG },
      { shot: "small-dark" },
      { axe: true },
    ],
  },
  {
    id: "docker-clients-traced",
    title: "A run whose client sent its trace shows each container's trace, to copy or open in the dashboard",
    route: SESSION,
    scenario: "docker-clients-traced",
    steps: [
      allowClipboard,
      { expect: { role: "columnheader", name: "Trace" } },
      { expect: { role: "row", name: /zealous_payne/, text: "4bf92f3577b34da6a3ce929d0e0e4736" } },
      { expect: { role: "row", name: /eager_lamport/, text: "0af7651916cd43dd8448eb211c80319c" } },
      { expect: { role: "button", name: "Copy trace ID" }, count: 3 },
      { shot: "traced" },
      { click: { role: "button", name: "Copy trace ID", within: { role: "row", name: /zealous_payne/ } } },
      { waitFor: { text: "Copied trace ID" } },
      clipboardIs("4bf92f3577b34da6a3ce929d0e0e4736"),
      { click: { role: "button", name: "Open trace in the dashboard", within: { role: "row", name: /eager_lamport/ } } },
      { expectIpc: { cmd: "otel_open", args: { traceId: "0af7651916cd43dd8448eb211c80319c", spanId: null } } },
      { axe: true },
    ],
  },
  {
    id: "docker-clients-untraced",
    title: "A run whose client sent no trace has no trace column",
    route: SESSION,
    steps: [{ expect: { role: "columnheader", name: "Ready in" } }, { expect: { role: "columnheader", name: "Trace" }, count: 0 }, { expect: { role: "button", name: "Copy trace ID" }, count: 0 }],
  },
  {
    id: "docker-clients-tests-connect",
    title: "Before the first run, the Tests page gives each Testcontainers library the DOCKER_HOST it reads",
    route: "#/tests",
    scenario: "w2-testcontainers-empty",
    steps: [
      { expect: { text: "npipe:////./pipe/quayside-docker" } },
      { expect: { text: "npipe://./pipe/quayside-docker" } },
      { expect: { text: NODE_SERVED } },
      { expect: { role: "button", name: "Copy DOCKER_HOST for .NET" } },
    ],
  },
];
