// Quayside's own extension API (docs/specs/w3-extension-api.md): journeys for the flow runner
// (e2e/flows.mjs) and extra routes for the accessibility audit (e2e/a11y-demo.mjs).
//
// Fixtures are in demo/fixtures/features/w3-extension-api.ts. With `quayside-extensions` on, Hello
// (samples/extension-hello, the real page and the real sdk.js in a blob: frame) is installed in dev
// mode from a folder and Log Lens from an image, beside the Docker Desktop extensions. Hello may
// read containers, fetch from api.github.com, notify, add a palette command and give agents a tool;
// it may not restart a container. Six of the demo's seven containers run.

const FLAG = ["quayside-extensions"];
const ON = "?flags=quayside-extensions";
const EXTENSIONS = "#/extensions";
const HELLO = "#/ext/hello/home";
const HELLO_TAB = "#/containers/shop-api-1?tab=ext-hello-greeting";
const LENS_TAB = "#/containers/shop-api-1?tab=ext-log-lens-patterns";
const PORT_NOTES = "ghcr.io/quayside-samples/port-notes:1.2.0";
const card = (name) => ({ role: "article", name });
const review = (title) => ({ role: "alertdialog", name: title });
const toast = (title) => ({ role: "alertdialog", name: title });
/** The page in an extension's frame, by the frame's title. */
const frame = (page, title) => page.frameLocator(`iframe[title="${title}"]`);
const HELLO_FRAME = "Hello";
const HELLO_TAB_FRAME = "Hello, from the Hello extension";

/** Waits for text in an extension's frame, saying what the page shows when it never appears. */
const seeInFrame = (title, text, what) => ({
  run: async ({ page }) => {
    const body = frame(page, title).locator("body");
    const deadline = Date.now() + 9_000;
    let shown = "";
    while (Date.now() < deadline) {
      shown = await body.innerText({ timeout: 1_000 }).catch(() => shown);
      if (shown.includes(text)) return;
      await page.waitForTimeout(150);
    }
    throw new Error(`${title}'s page never said ${JSON.stringify(text)}. It says: ${JSON.stringify(shown.replace(/\s+/g, " ").slice(0, 300))}`);
  },
  title: what ?? `Wait for ${JSON.stringify(String(text))} in ${title}'s page`,
});
/** Presses a button in an extension's frame. */
const pressInFrame = (title, name) => ({
  run: async ({ page }) => frame(page, title).getByRole("button", { name }).click({ timeout: 10_000 }),
  title: `Press ${name} in ${title}'s page`,
});
const installImage = (image) => [
  { click: { role: "tab", name: "Marketplace" } },
  { fill: { label: "Extension image" }, value: image },
  { click: { role: "button", name: "Install", exact: true } },
];

/** Extra routes for e2e/a11y-demo.mjs, in its ROUTES shape. `--only extension` runs them all. */
export const a11y = [
  { id: "extensions-quayside", route: `${ON}${EXTENSIONS}`, steps: [{ wait: 900 }], probe: ".qext-card" },
  { id: "extension-page", route: `${ON}${HELLO}`, steps: [{ wait: 1500 }], probe: ".qext-frame" },
  { id: "extension-page-calls", route: `${ON}${HELLO}`, steps: [{ wait: 1200 }, { click: { role: "button", name: "Show Calls" } }, { wait: 900 }], probe: ".qext-calls" },
  { id: "extension-tab", route: `${ON}${HELLO_TAB}`, steps: [{ wait: 1500 }], probe: ".qext-frame" },
  {
    id: "extension-review",
    route: `${ON}${EXTENSIONS}?tab=marketplace`,
    steps: [{ wait: 900 }, { fill: { role: "textbox", name: "Extension image", value: PORT_NOTES } }, { click: { role: "button", name: "Install", exact: true } }, { wait: 1800 }],
    probe: ".qext-review",
  },
  { id: "extension-update", route: `?scenario=w3-extension-api-update&flags=quayside-extensions${HELLO}`, steps: [{ wait: 1200 }], probe: ".banner" },
  { id: "extension-problems", route: `?scenario=w3-extension-api-problems&flags=quayside-extensions${HELLO}`, steps: [{ wait: 1200 }], probe: ".qext-problems" },
  { id: "extensions-empty", route: `?scenario=w3-extension-api-empty&flags=quayside-extensions${EXTENSIONS}?tab=installed`, steps: [{ wait: 900 }], probe: ".empty" },
  { id: "extension-off", route: HELLO, steps: [{ wait: 900 }], probe: ".empty" },
];

// Tall enough that the extension pages group, last in the sidebar, shows rather than moving into More.
const TALL = { width: 1600, height: 1000 };

export const flows = [
  {
    id: "extensions-quayside-list",
    title: "Quayside and Docker Desktop extensions list together, each card saying which it is, Hello marked as dev mode",
    route: EXTENSIONS,
    viewport: TALL,
    flags: FLAG,
    steps: [
      { waitFor: card("Hello") },
      { expectIpc: { command: "qext_list" } },
      { expect: card("Hello"), text: "Quayside samples · 1.0.0" },
      { expect: card("Hello"), text: "DEV" },
      { expect: card("Hello"), text: "1 page, 1 container tab, 1 command and 1 agent tool" },
      { expect: card("Hello"), text: "On" },
      { expect: card("Log Lens"), text: "ghcr.io/quayside-samples/log-lens:1.2.0" },
      { expect: card("Disk Usage"), text: "Docker" },
      { expect: { role: "tab", name: "Installed (5)" } },
      { expect: { role: "link", name: "Hello" }, state: "visible" },
      { shot: "list" },
      { axe: { include: ".extensions-page" } },
    ],
  },
  {
    id: "extension-page-calls-quayside",
    title: "Open Hello's page from the sidebar: it counts the running containers through the bridge, says hello in a notification that names it, and its calls show as allowed",
    route: EXTENSIONS,
    viewport: TALL,
    flags: FLAG,
    steps: [
      { click: { role: "link", name: "Hello" } },
      { expectUrl: HELLO },
      { waitFor: { css: ".qext-frame" } },
      { expectIpc: { command: "qext_frame", args: { id: "hello", page: "home" } } },
      { expectIpc: { command: "qext_call", args: { id: "hello", method: "containers.list" } } },
      seeInFrame(HELLO_FRAME, "6 containers of 7 running."),
      pressInFrame(HELLO_FRAME, "Say Hello"),
      { waitFor: toast("Hello from the Hello extension") },
      { expect: toast("Hello from the Hello extension"), text: "6 containers are running. · From the Hello extension" },
      { expectIpc: { command: "qext_call", args: { id: "hello", method: "notify" } } },
      { click: { role: "button", name: "Show Calls" } },
      { expect: { css: ".qext-call", hasText: "containers.list" }, text: "Allowed" },
      { expect: { css: ".qext-call", hasText: "notify" }, text: "Allowed" },
      { shot: "page" },
      { axe: { include: ".qext-view", exclude: ".qext-frame" } },
    ],
  },
  {
    id: "extension-fetch-allowed-host",
    title: "Hello fetches from api.github.com, the one host it was granted, through Quayside, and is refused any other",
    route: HELLO,
    flags: FLAG,
    steps: [
      seeInFrame(HELLO_FRAME, "6 containers of 7 running."),
      pressInFrame(HELLO_FRAME, "Ask GitHub for Some Zen"),
      { expectIpc: { command: "qext_call", args: { id: "hello", method: "net.fetch", params: { url: "https://api.github.com/zen" } } } },
      seeInFrame(HELLO_FRAME, "Design for failure."),
      {
        run: async ({ page }) => {
          const said = await frame(page, HELLO_FRAME)
            .locator("body")
            .evaluate(() => window.quayside.net.fetch("https://example.com/").then(() => "fetched", (e) => `${e.code}: ${e.message}`));
          if (said !== "permission: Hello wasn't allowed to reach example.com. It can reach api.github.com.") throw new Error(`Fetching a host Hello wasn't granted said ${JSON.stringify(said)}.`);
        },
        title: "Fetch a host Hello wasn't granted, from its page",
      },
      { expectIpc: { command: "qext_call", args: { id: "hello", method: "net.fetch", params: { url: "https://example.com/" } } } },
    ],
  },
  {
    id: "extension-permission-refused",
    title: "On a container's Hello tab, Restart It is refused because Hello wasn't granted containers:act, and the call log says so",
    route: HELLO_TAB,
    flags: FLAG,
    steps: [
      { waitFor: { role: "tab", name: "Hello, from the Hello extension" } },
      { expect: { role: "tab", name: "Hello, from the Hello extension" }, state: "selected" },
      { expectIpc: { command: "qext_call", args: { id: "hello", method: "containers.inspect" } } },
      seeInFrame(HELLO_TAB_FRAME, "Hello, shop-api-1"),
      pressInFrame(HELLO_TAB_FRAME, "Restart It"),
      { expectIpc: { command: "qext_call", args: { id: "hello", method: "containers.restart" } } },
      seeInFrame(HELLO_TAB_FRAME, "Hello wasn't allowed to restart a container: that needs containers:act, which it wasn't granted."),
      { shot: "refused" },
      { go: HELLO },
      { click: { role: "button", name: "Show Calls" } },
      { expect: { css: ".qext-call", hasText: "containers.restart" }, text: "Refused" },
      { expect: { css: ".qext-call", hasText: "containers.restart" }, text: "that needs containers:act" },
      { go: "#/diagnostics?calls=extension" },
      { waitFor: { text: /Extension · hello · containers\.restart/ } },
    ],
  },
  {
    id: "extension-tab-image",
    title: "Log Lens, installed from an image, adds a Patterns tab that groups a container's log lines",
    route: LENS_TAB,
    flags: FLAG,
    steps: [
      { waitFor: { role: "tab", name: "Patterns, from the Log Lens extension" } },
      { expectIpc: { command: "qext_call", args: { id: "log-lens", method: "logs.read" } } },
      seeInFrame("Patterns, from the Log Lens extension", "Patterns in shop-api-1"),
      seeInFrame("Patterns, from the Log Lens extension", "60 lines, 3 patterns."),
      { shot: "patterns" },
    ],
  },
  {
    id: "extension-install-image",
    title: "Install an extension from an image: the review shows who signed it and each permission, with Cancel focused, then it installs and its page joins the sidebar",
    route: EXTENSIONS,
    viewport: TALL,
    flags: FLAG,
    steps: [
      ...installImage(PORT_NOTES),
      { waitFor: review("Install Port Notes 1.2.0?"), timeout: 10_000 },
      { expectIpc: { command: "qext_prepare_image", args: { image: PORT_NOTES } } },
      { expect: review("Install Port Notes 1.2.0?"), text: "Signed" },
      { expect: review("Install Port Notes 1.2.0?"), text: "Signed by https://github.com/quayside-samples/port-notes/.github/workflows/release.yml@refs/tags/v1.2.0" },
      { expect: review("Install Port Notes 1.2.0?"), text: "See your containers: their names, states, images, ports and settings, with environment values hidden" },
      { expect: review("Install Port Notes 1.2.0?"), text: "Give agents 2 tools through Quayside's MCP server. Quayside asks you before it runs the one that changes things" },
      { expect: review("Install Port Notes 1.2.0?"), text: "1 page and 2 agent tools" },
      { expect: { role: "button", name: "Cancel" }, state: "focused" },
      { shot: "review" },
      { axe: { include: "[role=alertdialog]" } },
      { click: { role: "button", name: "Install", exact: true, within: review("Install Port Notes 1.2.0?") } },
      { waitFor: toast(`Installed ${PORT_NOTES}`) },
      { expectIpc: { command: "qext_install", args: { id: "port-notes" } } },
      { click: { role: "tab", name: /Installed/ } },
      { expect: card("Port Notes"), text: "On" },
      { expect: { role: "link", name: "Port Notes" } },
    ],
  },
  {
    id: "extension-install-cancel",
    title: "Cancel the review and nothing is installed: what was copied out of the image is discarded",
    route: EXTENSIONS,
    flags: FLAG,
    steps: [
      ...installImage(PORT_NOTES),
      { waitFor: review("Install Port Notes 1.2.0?"), timeout: 10_000 },
      { press: "Enter" },
      { expect: review("Install Port Notes 1.2.0?"), state: "hidden" },
      { expectIpc: { command: "qext_discard", args: { id: "port-notes" } } },
      { expectIpc: { command: "qext_install", count: 0 } },
      { click: { role: "tab", name: /Installed/ } },
      { expect: card("Port Notes"), count: 0 },
    ],
  },
  {
    id: "extension-install-unsigned",
    title: "An image nobody signed says so in the review, in words and with its lamp",
    route: EXTENSIONS,
    flags: FLAG,
    steps: [
      ...installImage("ghcr.io/stranger/notes-lite:0.3.0"),
      { waitFor: review("Install Notes Lite 1.2.0?"), timeout: 10_000 },
      { expect: review("Install Notes Lite 1.2.0?"), text: "Not signed" },
      { expect: review("Install Notes Lite 1.2.0?"), text: "From A stranger." },
      { click: { role: "button", name: "Cancel" } },
    ],
  },
  {
    id: "extension-install-docker-image",
    title: "An image of a Docker Desktop extension installs as one, through Docker's own confirmation",
    route: EXTENSIONS,
    flags: FLAG,
    steps: [
      ...installImage("docker/resource-usage-extension:1.0.2"),
      { waitFor: { role: "alertdialog", name: "Install Resource Usage?" }, timeout: 10_000 },
      { expectIpc: { command: "extension_prepare", args: { image: "docker/resource-usage-extension:1.0.2" } } },
      { click: { role: "button", name: "Install", exact: true, within: { role: "alertdialog", name: "Install Resource Usage?" } } },
      { waitFor: toast("Installed docker/resource-usage-extension:1.0.2") },
      { expectIpc: { command: "extension_install" } },
      { expectIpc: { command: "qext_install", count: 0 } },
    ],
  },
  {
    id: "extension-install-error",
    title: "An image that can't be pulled fails in Activity with the engine's reason, and nothing is installed",
    route: EXTENSIONS,
    flags: FLAG,
    steps: [
      ...installImage("ghcr.io/acme/missing:1.0"),
      { waitFor: { role: "alertdialog", name: /Install ghcr\.io\/acme\/missing:1\.0 failed/ }, timeout: 10_000 },
      { expect: { role: "alertdialog", name: /Install ghcr\.io\/acme\/missing:1\.0 failed/ }, text: "manifest unknown" },
      { expectIpc: { command: "qext_install", count: 0 } },
    ],
  },
  {
    id: "extension-install-folder",
    title: "With nothing installed, the empty state offers a folder; Hello installs in dev mode after its review, and opens from the toast",
    route: `${EXTENSIONS}?tab=installed`,
    scenario: "w3-extension-api-empty",
    flags: FLAG,
    steps: [
      { waitFor: { role: "heading", name: "No extensions yet" } },
      { expect: { text: "Install one from an image, or build your own in a folder and install it in dev mode." } },
      { shot: "empty" },
      { click: { role: "button", name: "Install from Folder…", within: { css: ".empty" } } },
      { waitFor: review("Install Hello 1.0.0?") },
      { expectIpc: { command: "qext_prepare_folder" } },
      { expect: review("Install Hello 1.0.0?"), text: "extension-hello" },
      { expect: review("Install Hello 1.0.0?"), text: "DEV" },
      { expect: review("Install Hello 1.0.0?"), text: "Connect to api.github.com" },
      { expect: review("Install Hello 1.0.0?"), text: "Add 1 command to the command palette" },
      { shot: "folder-review" },
      { click: { role: "button", name: "Install", exact: true, within: review("Install Hello 1.0.0?") } },
      { waitFor: toast("Installed extension-hello in dev mode") },
      { expectIpc: { command: "qext_install", args: { id: "hello" } } },
      { expect: card("Hello"), text: "DEV" },
      { click: { role: "button", name: "Open It" } },
      { expectUrl: HELLO },
      seeInFrame(HELLO_FRAME, "6 containers of 7 running."),
    ],
  },
  {
    id: "extension-update-review",
    title: "A dev folder's update that asks for more waits for review; allowing it grants containers:act, marked new, and Restart It then works",
    route: HELLO,
    scenario: "w3-extension-api-update",
    flags: FLAG,
    steps: [
      { waitFor: { role: "alert", text: "Hello 1.1.0 asks for more than you allowed" } },
      { expect: { text: "Its folder changed and asks for a permission it doesn't have. It runs as it was until you review them." } },
      { shot: "update-banner" },
      { click: { role: "button", name: "Review Update" } },
      { waitFor: review("Allow what Hello 1.1.0 asks for?") },
      { expectIpc: { command: "qext_review", args: { id: "hello" } } },
      { expect: { css: ".qext-perm[data-new]" }, count: 1 },
      { expect: { css: ".qext-perm[data-new]" }, text: "Start, stop and restart your containers" },
      { expect: review("Allow what Hello 1.1.0 asks for?"), text: "NEW" },
      { shot: "update-review" },
      { click: { role: "button", name: "Allow and Update" } },
      { waitFor: toast("Hello 1.1.0 is in use") },
      { expectIpc: { command: "qext_accept", args: { id: "hello" } } },
      { expect: { css: ".banner", hasText: "asks for more than you allowed" }, count: 0 },
      { go: HELLO_TAB },
      pressInFrame(HELLO_TAB_FRAME, "Restart It"),
      { expectIpc: { command: "qext_call", args: { id: "hello", method: "containers.restart" } } },
      { run: async ({ page }) => { if ((await frame(page, HELLO_TAB_FRAME).getByText("wasn't allowed").count()) > 0) throw new Error("Restart It was refused after the update was allowed."); }, title: "Check Restart It wasn't refused" },
    ],
  },
  {
    id: "extension-problems",
    title: "Mistakes in a dev folder's manifest show on its page, each with where it is, while it runs as it was",
    route: HELLO,
    scenario: "w3-extension-api-problems",
    flags: FLAG,
    steps: [
      { waitFor: { role: "alert", text: "quayside-extension.json has 2 problems" } },
      { expect: { css: ".qext-problems li" }, count: 2 },
      { expect: { css: ".qext-problems" }, text: 'contributes.tools[0].effect effect is read, change or destroy, not "write".' },
      { expect: { css: ".qext-problems" }, text: "Did you mean containers:act?" },
      { expect: { css: ".qext-view .lamp" }, text: "2 problems" },
      seeInFrame(HELLO_FRAME, "6 containers of 7 running."),
      { shot: "problems" },
    ],
  },
  {
    id: "extension-palette-command",
    title: "Hello's palette command runs in its hidden page and says hello to the running containers",
    route: "#/containers",
    flags: FLAG,
    steps: [
      { waitFor: { role: "row", name: /shop-api-1/ } },
      { press: "Control+K" },
      { expect: { role: "dialog", name: "Command palette" } },
      { expect: { role: "searchbox", name: "Search commands" }, state: "focused" },
      { type: "Say Hello to Running" },
      { expect: { role: "menuitem", name: /Say Hello to Running Containers/ } },
      { shot: "palette" },
      { press: "Enter" },
      { waitFor: toast("Hello to 6 running containers"), timeout: 10_000 },
      { expect: toast("Hello to 6 running containers"), text: "shop-web-1, shop-api-1, shop-worker-1 and 3 more. · From the Hello extension" },
      { expectIpc: { command: "qext_frame", args: { id: "hello", page: null, tab: null } } },
      { expect: { css: "iframe.qext-service" }, state: "attached" },
    ],
  },
  {
    id: "extension-agent-tool",
    title: "An agent's call to Hello's count_containers tool runs in Hello's hidden page and its answer goes back through the bridge",
    route: "#/containers",
    flags: FLAG,
    steps: [
      { waitFor: { role: "row", name: /shop-api-1/ } },
      // The services host loads after startup; a call that comes before it listens waits for the backend's timeout.
      { waitFor: { css: ".qext-services" }, state: "attached" },
      { wait: 300 },
      { emit: "qext://tool", payload: { call: "0000000000000001", extension: "hello", tool: "count_containers", args: {}, client: "Claude Code" } },
      { expectIpc: { command: "qext_call", args: { id: "hello", method: "tools.result", params: { call: "0000000000000001", ok: true, value: { running: 6, stopped: 1, total: 7 } } } }, timeout: 10_000 },
      { expectIpc: { command: "qext_call", args: { id: "hello", method: "containers.list" } } },
    ],
  },
  {
    id: "extension-turn-off",
    title: "Turn Hello off: its sidebar page and container tab go, its page says how to turn it back on, and on brings them back",
    route: EXTENSIONS,
    flags: FLAG,
    steps: [
      { waitFor: card("Hello") },
      { click: { role: "button", name: "Turn Off", within: card("Hello") } },
      { waitFor: toast("Hello is off") },
      { expectIpc: { command: "qext_set_enabled", args: { id: "hello", enabled: false } } },
      { expect: card("Hello"), text: "Off" },
      { expect: { role: "link", name: "Hello" }, count: 0 },
      { go: HELLO },
      { waitFor: { role: "heading", name: "Hello is turned off" } },
      { go: "#/containers/shop-api-1" },
      { waitFor: { role: "tab", name: "Logs" } },
      { expect: { role: "tab", name: /from the Hello extension/ }, count: 0 },
      { go: HELLO },
      { click: { role: "button", name: "Turn On", exact: true } },
      { expectIpc: { command: "qext_set_enabled", args: { id: "hello", enabled: true } } },
      seeInFrame(HELLO_FRAME, "6 containers of 7 running."),
      { expect: { role: "link", name: "Hello" } },
    ],
  },
  {
    id: "extension-remove",
    title: "Remove Log Lens after confirming: its files and image go, and its tab with it",
    route: EXTENSIONS,
    flags: FLAG,
    steps: [
      { waitFor: card("Log Lens") },
      { click: { role: "button", name: "Remove", within: card("Log Lens") } },
      { waitFor: { role: "alertdialog", name: "Remove Log Lens?" } },
      { expect: { role: "alertdialog", name: "Remove Log Lens?" }, text: "removes ghcr.io/quayside-samples/log-lens:1.2.0" },
      { click: { role: "button", name: "Remove", within: { role: "alertdialog", name: "Remove Log Lens?" } } },
      { waitFor: toast("Removed Log Lens") },
      { expectIpc: { command: "qext_remove", args: { id: "log-lens" } } },
      { expect: card("Log Lens"), count: 0 },
    ],
  },
  {
    id: "extension-off",
    title: "With Quayside extensions off, the Extensions page is Docker's alone, nothing reads the list, and an extension's page says where to turn them on",
    route: EXTENSIONS,
    steps: [
      { waitFor: card("Disk Usage") },
      { expect: card("Hello"), count: 0 },
      { expect: { role: "button", name: "Install from Folder…" }, count: 0 },
      { expect: { css: ".qext-chip" }, count: 0 },
      { expectIpc: { command: "qext_list", count: 0 } },
      { go: HELLO },
      { waitFor: { role: "heading", name: "Quayside extensions are off" } },
      { click: { role: "button", name: "Open Labs" } },
      { expectUrl: "#/settings" },
      { waitFor: { role: "switch", name: "Quayside extensions" } },
    ],
  },
  {
    id: "extension-turn-on-labs",
    title: "Turn on Quayside extensions in Labs after reading what it changes, and the Extensions page offers a folder",
    route: "#/settings?section=labs",
    steps: [
      { waitFor: { role: "switch", name: "Quayside extensions" } },
      { press: "Space", on: { role: "switch", name: "Quayside extensions" } },
      { expect: { role: "group", name: "Turn on Quayside extensions?" } },
      { expect: { text: "Serves extension pages on 127.0.0.1 and [::1]" } },
      { press: "Enter", on: { role: "button", name: "Turn On", exact: true } },
      { expectIpc: { command: "features_set", args: { id: "quayside-extensions", on: true } } },
      { expectIpc: { command: "qext_list" } },
      { go: EXTENSIONS },
      { waitFor: { role: "button", name: "Install from Folder…" } },
      { expect: card("Hello"), text: "DEV" },
    ],
  },
  {
    id: "extension-small-window",
    title: "Hello's page, its calls and the review fit the smallest window",
    route: HELLO,
    flags: FLAG,
    viewport: { width: 960, height: 640 },
    steps: [
      seeInFrame(HELLO_FRAME, "6 containers of 7 running."),
      { click: { role: "button", name: "Show Calls" } },
      { waitFor: { css: ".qext-calls" } },
      { shot: "small-page" },
      { go: EXTENSIONS },
      ...installImage(PORT_NOTES),
      { waitFor: review("Install Port Notes 1.2.0?"), timeout: 10_000 },
      { shot: "small-review" },
      { press: "Escape" },
      { expect: review("Install Port Notes 1.2.0?"), state: "hidden" },
    ],
  },
];
