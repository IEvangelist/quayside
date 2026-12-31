// One stack per git worktree (docs/specs/w3-parallel-stacks.md): journeys for the flow runner
// (e2e/flows.mjs) and extra routes for the accessibility audit (e2e/a11y-demo.mjs).
//
// The demo's shop has worktrees under C:\Users\dev\src\shop-wt (demo/fixtures/features/w3-parallel-stacks.ts).
// feature/cart runs as shop-feature-cart, with web's 8080 on 43080 and api's 3000 on 43000; fix/login
// is shop-fix-login, not started, on 41280 and 41200. With ?scenario=w3-parallel-stacks-missing,
// spike/search's worktree is gone, and with ?scenario=w3-parallel-stacks-error removing it fails.

const TREES = "C:\\Users\\dev\\src\\shop-wt";
const bay = { role: "region", name: "Repository shop" };
const others = { role: "region", name: "Other apps" };
const row = (name) => ({ role: "row", name: new RegExp(`^${name}`) });

/** Lets the page write to and read from the clipboard, as the app's webview does. */
const allowClipboard = {
  run: ({ page, base }) => page.context().grantPermissions(["clipboard-read", "clipboard-write"], { origin: new URL(base).origin }),
  title: "Allow the clipboard",
};

/** Reads the clipboard and checks it against `pattern`. */
const clipboardMatches = (pattern) => ({
  run: async ({ page }) => {
    const text = await page.evaluate(() => navigator.clipboard.readText());
    if (!pattern.test(text)) throw new Error(`The clipboard has "${text}", which doesn't match ${pattern}.`);
  },
  title: `The clipboard matches ${pattern}`,
});

export const flows = [
  {
    id: "stacks-side-by-side",
    title: "Worktree stacks sit under their repository with their branch and ports, and a stack's page says where each port went",
    route: "#/apps",
    scenario: "w3-parallel-stacks-side-by-side",
    flags: ["parallel-stacks"],
    steps: [
      allowClipboard,
      { expect: bay },
      // The main checkout first, then a row per stack, under one header.
      { expect: { role: "row", within: bay }, count: 4 },
      { expect: { role: "link", name: "shop", exact: true, within: { role: "row", within: bay, nth: 1 } } },
      { expect: { css: ".worktree-chip", within: bay }, count: 2 },
      { expect: { css: ".stack-line", hasText: "feature/cart" }, text: "web 8080" },
      { expect: { css: ".stack-line", hasText: "feature/cart" }, text: "43080" },
      { expect: { css: ".stack-line", hasText: "fix/login" }, text: "41280" },
      { expect: { css: ".group-meta", within: bay }, text: "2 worktree stacks · 2 running" },
      { expect: { role: "link", name: "blog", within: others } },
      { expect: row("shop-feature-cart"), text: "Running" },
      { expect: row("shop-fix-login"), text: "Not started" },
      { shot: "apps" },
      { click: { role: "link", name: "shop-feature-cart" } },
      { expectUrl: "#/apps/shop-feature-cart" },
      { expect: { role: "heading", name: "shop-feature-cart" } },
      { expect: { css: ".detail-meta .worktree-chip" } },
      { expect: { role: "list", name: "Ports shop-feature-cart moved" } },
      { expect: { role: "listitem", within: { role: "list", name: "Ports shop-feature-cart moved" } }, count: 2 },
      { click: { role: "button", name: "Open web 8080 moved to 43080" } },
      { expectIpc: { cmd: "plugin:opener|open_url", args: { url: "http://127.0.0.1:43080" } } },
      { click: { role: "button", name: "Copy the compose command for shop-feature-cart" } },
      { expectIpc: { cmd: "stack_override", args: { file: `${TREES}\\feature-cart\\compose.yaml` } } },
      { waitFor: { text: "Copied the compose command" } },
      clipboardMatches(/^docker compose -p shop-feature-cart -f .+\\feature-cart\\compose\.yaml -f .+\\stacks\\shop-feature-cart\.yaml up -d$/),
      { shot: "stack" },
    ],
  },
  {
    id: "stacks-start",
    title: "Starting a stack that hasn't started runs its worktree's file under the stack's own name",
    route: "#/apps",
    scenario: "w3-parallel-stacks-side-by-side",
    flags: ["parallel-stacks"],
    steps: [
      { click: { role: "button", name: "Start shop-fix-login" } },
      { expectIpc: { cmd: "app_preflight", args: { file: `${TREES}\\fix-login\\compose.yaml` } } },
      {
        expectIpc: { cmd: "app_job", args: { op: (op) => op.action === "up" && op.name === "shop-fix-login" && op.file === `${TREES}\\fix-login\\compose.yaml` } },
        timeout: 10_000,
      },
      { expectIpc: { cmd: "app_job", args: { op: (op) => op.name === "shop" }, count: 0 } },
    ],
  },
  {
    id: "stacks-missing",
    title: "A stack whose worktree is gone says so, and Remove Stack and Its Volumes takes everything it made",
    route: "#/apps",
    scenario: "w3-parallel-stacks-missing",
    flags: ["parallel-stacks"],
    steps: [
      { expect: row("shop-spike-search"), text: "Worktree missing" },
      { expect: { css: ".stack-line[data-missing]", hasText: "spike/search" }, text: "its worktree is gone" },
      { expect: { role: "button", name: "Start shop-spike-search" }, count: 0 },
      { click: { role: "button", name: "Remove shop-spike-search and its volumes" } },
      { expect: { role: "alertdialog", name: "Remove shop-spike-search and its volumes?" } },
      { expect: { text: `Its worktree ${TREES}\\spike-search is gone.` } },
      { expect: { text: "shop-spike-search_pgdata, shop-spike-search_redis-data" } },
      { expect: { role: "button", name: "Cancel" }, state: "focused" },
      { shot: "confirm" },
      { click: { role: "button", name: "Remove Stack and Its Volumes" } },
      { expectIpc: { cmd: "stack_remove", args: { engine: "wslc", name: "shop-spike-search" } } },
      { waitFor: { text: "Removed shop-spike-search" }, timeout: 10_000 },
      { expect: row("shop-spike-search"), count: 0 },
      { expect: { css: ".group-meta", within: bay }, text: "2 worktree stacks" },
    ],
  },
  {
    id: "stacks-missing-page",
    title: "A missing stack's page says its worktree is gone, and Cancel removes nothing",
    route: "#/apps/shop-spike-search",
    scenario: "w3-parallel-stacks-missing",
    flags: ["parallel-stacks"],
    steps: [
      { expect: { text: "shop-spike-search's worktree is gone" } },
      { expect: { css: ".detail-meta" }, text: "Worktree missing" },
      // Its compose file and folders went with the worktree, so it can't start again.
      { expect: { role: "button", name: "Start", exact: true }, state: "disabled" },
      { expect: { role: "button", name: "Apply Changes" }, count: 0 },
      { click: { role: "button", name: "Remove Stack and Its Volumes…" } },
      { expect: { role: "alertdialog", name: "Remove shop-spike-search and its volumes?" } },
      { click: { role: "button", name: "Cancel" } },
      { waitFor: { role: "alertdialog" }, state: "detached" },
      { expectIpc: { cmd: "stack_remove", count: 0 } },
    ],
  },
  {
    id: "stacks-remove-fails",
    title: "A removal the engine refuses says why, and the stack stays listed",
    route: "#/apps",
    scenario: "w3-parallel-stacks-error",
    flags: ["parallel-stacks"],
    steps: [
      { click: { role: "button", name: "Remove shop-spike-search and its volumes" } },
      { click: { role: "button", name: "Remove Stack and Its Volumes" } },
      { expectIpc: { cmd: "stack_remove", args: { name: "shop-spike-search" } } },
      { waitFor: { text: "volume is in use" }, timeout: 10_000 },
      { expect: row("shop-spike-search") },
    ],
  },
  {
    id: "stacks-off",
    title: "A worktree's compose file opened with Parallel stacks off runs as the file says, and its page leads to Labs",
    route: "#/apps/shop",
    scenario: "w3-parallel-stacks-off",
    steps: [
      { expect: { text: `${TREES}\\feature-cart is a git worktree` } },
      { expect: { text: "so it can't run beside the main checkout of shop" } },
      { expect: { css: ".worktree-chip" }, count: 0 },
      { shot: "off" },
      { click: { role: "button", name: "Turn On in Labs" } },
      { expect: { role: "group", name: "Turn on Parallel stacks?" } },
      { expect: { role: "switch", name: "Parallel stacks" }, state: "unchecked" },
      { expect: { text: "Renames worktree projects and moves their host ports" } },
      { click: { role: "button", name: "Turn On", exact: true } },
      { expectIpc: { cmd: "features_set", args: { id: "parallel-stacks", on: true } } },
      { expect: { role: "switch", name: "Parallel stacks" }, state: "checked" },
    ],
  },
  {
    id: "stacks-none",
    title: "With no stacks, the Apps page is one list as before",
    route: "#/apps",
    flags: ["parallel-stacks"],
    steps: [
      { expect: { role: "link", name: "shop", exact: true } },
      { expect: bay, count: 0 },
      { expect: others, count: 0 },
      { expect: { css: ".worktree-chip" }, count: 0 },
    ],
  },
  {
    id: "stacks-narrow",
    title: "At the smallest window a stack's row still shows its chip, branch and moved ports",
    route: "#/apps",
    scenario: "w3-parallel-stacks-missing",
    flags: ["parallel-stacks"],
    viewport: { width: 960, height: 640 },
    steps: [
      { expect: { css: ".worktree-chip", within: bay }, count: 3 },
      { expect: { css: ".stack-line", hasText: "feature/cart" }, text: "43080" },
      { shot: "apps-narrow" },
      { go: "#/apps/shop-feature-cart" },
      // At the smallest window the stack's facts, its moved ports among them, fold into one line that opens them.
      { click: { role: "button", name: "Show Details", exact: true } },
      { expect: { role: "list", name: "Ports shop-feature-cart moved" } },
      { shot: "stack-narrow" },
    ],
  },
];

export const a11y = [
  { id: "apps-stacks", route: "?scenario=w3-parallel-stacks-missing&flags=parallel-stacks#/apps" },
  { id: "app-stack", route: "?scenario=w3-parallel-stacks-side-by-side&flags=parallel-stacks#/apps/shop-feature-cart" },
  // The banner states open the Services tab, so the banner leaves the graph room: app-stack audits a
  // stack's graph, and a graph squeezed under a banner (taller in CI's wider fonts) reads to the
  // overlap check as a control its toolbar covers.
  { id: "app-stack-missing", route: "?scenario=w3-parallel-stacks-missing&flags=parallel-stacks#/apps/shop-spike-search?tab=services" },
  { id: "app-stack-off", route: "?scenario=w3-parallel-stacks-off#/apps/shop?tab=services" },
  {
    id: "apps-stack-remove",
    route: "?scenario=w3-parallel-stacks-missing&flags=parallel-stacks#/apps",
    steps: [{ wait: 800 }, { click: { role: "button", name: "Remove shop-spike-search and its volumes" } }, { wait: 400 }],
  },
];
