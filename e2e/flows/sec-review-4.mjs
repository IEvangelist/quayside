// Security review 4 fixes (docs/specs/sec-review-4.md): journeys for the flow runner
// (e2e/flows.mjs) and extra routes for the accessibility audit (e2e/a11y-demo.mjs).
//
// The scenarios are in demo/fixtures/features/sec-review-4.ts, over the local domains and Linux
// machines fixtures: a container whose label asks for another app's names, an image that sets a
// label itself, snapshots that changed on disk, and an agent's snapshot that deletes one.

const SETTINGS = "#/settings?section=local-domains";
const UBUNTU = "#/machines/wsl/Ubuntu-24.04";
const CHANGED = "This snapshot changed since Quayside took it, so Quayside didn't restore it. Take a new one, or restore another.";
const names = { css: ".domains-names" };

/** Fails when anything matching `css` scrolls sideways, as nothing should at the smallest window. */
const noSideways = (css, what) => ({
  run: async ({ page }) => {
    const wide = await page.evaluate((sel) => [...document.querySelectorAll(sel)].filter((el) => el.scrollWidth > el.clientWidth + 1).map((el) => el.className), css);
    if (wide.length) throw new Error(`${what} scrolls sideways at this size: ${wide.join(", ")}`);
  },
  title: `${what} doesn't scroll sideways`,
});

export const flows = [
  {
    id: "sec-review-4-label-refused",
    title: "A label can't take another app's names, and an image's own label counts for nothing",
    route: SETTINGS,
    flags: ["local-domains"],
    scenario: "sec-review-4-labels",
    steps: [
      { waitFor: { role: "button", name: "Open web.shop.localhost", within: names } },
      { expect: { css: ".domains-problems li", hasText: "web.shop.localhost" }, text: "opens shop-web-1, so promo doesn't get it." },
      { expect: { css: ".domains-problems li", hasText: "*.shop.localhost" }, text: "A label can only name hosts under promo.localhost, so *.shop.localhost was left out." },
      { expect: { css: ".domains-problems li", hasText: "checkout.shop.localhost" }, text: "was left out." },
      { expect: { css: ".domains-problems li", hasText: "analytics" }, text: "Its image sets dev.quayside.domain, which only counts when the container sets it" },
      { expect: { role: "button", name: "Open checkout.shop.localhost" }, count: 0 },
      { expect: { role: "button", name: "Open stats.localhost" }, count: 0 },
      { expect: { role: "button", name: "Open promo.localhost", within: names } },
      { expect: { role: "button", name: "Open analytics.localhost", within: names } },
      { shot: "labels" },
      { click: { role: "button", name: "Open web.shop.localhost", within: names } },
      { expectIpc: { cmd: "plugin:opener|open_url", args: { url: "https://web.shop.localhost/" } } },
    ],
  },
  {
    id: "sec-review-4-label-own-app",
    title: "A label names hosts under its own app's name, beside the names its service and container get",
    route: SETTINGS,
    flags: ["local-domains"],
    scenario: "w3-local-domains-trusted",
    steps: [
      { waitFor: { role: "button", name: "Open docs.localhost", within: names } },
      { expect: { role: "button", name: "Open web.docs.localhost", within: names } },
      { expect: { role: "button", name: "Open docs-site.localhost", within: names } },
      { expect: { text: "*.docs.localhost", within: names } },
      { expect: { css: ".domains-problems" }, count: 0 },
    ],
  },
  {
    id: "sec-review-4-changed-snapshot",
    title: "Restoring a snapshot that changed on disk stops at its check, before Ubuntu-24.04 loses anything",
    route: UBUNTU,
    flags: ["linux-machines"],
    scenario: "sec-review-4-changed-snapshot",
    steps: [
      { expect: { css: ".machine-rail-item" }, count: 3 },
      { click: { role: "button", name: /^Restore the snapshot from/, nth: 2 } },
      { click: { text: "In place of Ubuntu-24.04" } },
      { click: { role: "button", name: "Replace Ubuntu-24.04" } },
      { expectIpc: { cmd: "machine_snapshot_restore", args: { mode: { mode: "inPlace", keepCurrent: true } } } },
      { expect: { role: "list", name: "Steps restoring Ubuntu-24.04" } },
      { expect: { text: CHANGED }, timeout: 10_000 },
      { expect: { role: "listitem", hasText: "Check the snapshot", within: { role: "list", name: "Steps restoring Ubuntu-24.04" } }, text: "Failed" },
      { expect: { role: "listitem", hasText: "Remove Ubuntu-24.04's disk", within: { role: "list", name: "Steps restoring Ubuntu-24.04" } }, text: "Skipped" },
      { shot: "changed" },
      { press: "Escape" },
      { expect: { css: ".machine-rail-item" }, count: 3 },
      { expect: { css: ".machine-rail-item", hasText: "Before a restore" }, count: 0 },
    ],
  },
  {
    id: "sec-review-4-changed-snapshot-new",
    title: "A changed snapshot isn't restored as a new distro either",
    route: UBUNTU,
    flags: ["linux-machines"],
    scenario: "sec-review-4-changed-snapshot",
    steps: [
      { click: { role: "button", name: /^Restore the snapshot from/ } },
      { click: { text: "As a new WSL distro" } },
      { fill: { label: "Name", exact: true }, value: "node-before" },
      { click: { role: "button", name: "Restore", exact: true } },
      { expectIpc: { cmd: "machine_snapshot_restore", args: { mode: { mode: "new", name: "node-before" } } } },
      { expect: { text: CHANGED }, timeout: 10_000 },
      { expect: { role: "button", name: "Open node-before" }, count: 0 },
    ],
  },
  {
    id: "sec-review-4-agent-snapshot",
    title: "An agent's snapshot that deletes one names it, and asks every time",
    route: "#/machines",
    flags: ["linux-machines"],
    scenario: "sec-review-4-agent-snapshot",
    steps: [
      { waitFor: { role: "alertdialog", name: "Take a snapshot of Ubuntu-24.04?" } },
      { expect: { role: "alertdialog", name: "Take a snapshot of Ubuntu-24.04?" }, text: "Deletes the snapshot from 18 December, which an agent took." },
      { expect: { text: "Quayside asks every time an agent wants to delete or overwrite something." } },
      { expect: { role: "button", name: "Allow for This Session" }, count: 0 },
      { expect: { role: "button", name: "Deny" }, state: "focused" },
      { wait: 900 },
      { shot: "prompt" },
      { click: { role: "button", name: "Deny" } },
      { expectIpc: { cmd: "mcp_respond", args: { id: 11, decision: "deny" } } },
      { expect: { role: "alertdialog" }, count: 0 },
    ],
  },
  {
    id: "sec-review-4-small-window",
    title: "What Quayside left out, a changed snapshot's restore and an agent's prompt fit the smallest window in dark mode",
    route: SETTINGS,
    flags: ["local-domains", "linux-machines"],
    scenario: "sec-review-4-labels",
    viewport: { width: 960, height: 640 },
    theme: "dark",
    steps: [
      { waitFor: { css: ".domains-problems li", hasText: "checkout.shop.localhost" } },
      { hover: { role: "button", name: "Open promo.localhost", within: names } },
      noSideways(".domains-names, .domains-problems, .domains-problems li", "Names and what was left out"),
      { shot: "labels" },
      { go: `?flags=linux-machines&scenario=sec-review-4-changed-snapshot${UBUNTU}` },
      { click: { role: "button", name: /^Restore the snapshot from/ } },
      { click: { text: "In place of Ubuntu-24.04" } },
      { click: { role: "button", name: "Replace Ubuntu-24.04" } },
      { expect: { text: CHANGED }, timeout: 10_000 },
      { expect: { role: "button", name: "Close" }, state: "focused" },
      noSideways(".machine-run, .trace-steps, .trace-step", "The restore's steps"),
      { shot: "changed" },
      { go: "?flags=linux-machines&scenario=sec-review-4-agent-snapshot#/machines" },
      { waitFor: { role: "alertdialog", name: "Take a snapshot of Ubuntu-24.04?" } },
      noSideways(".mcp-confirm, .mcp-confirm .dialog-body", "The prompt"),
      { expect: { role: "button", name: "Allow" }, state: "visible" },
      { shot: "prompt" },
    ],
  },
];

export const a11y = [
  { id: "sec-review-4-labels", route: `?flags=local-domains&scenario=sec-review-4-labels${SETTINGS}`, probe: ".domains-problems" },
  {
    id: "sec-review-4-changed",
    route: `?flags=linux-machines&scenario=sec-review-4-changed-snapshot${UBUNTU}`,
    steps: [
      { wait: 800 },
      { click: { role: "button", name: /^Restore the snapshot from/ } },
      { wait: 400 },
      { click: '.choice:has-text("In place of Ubuntu-24.04")' },
      { click: { role: "button", name: "Replace Ubuntu-24.04" } },
      { wait: 1500 },
    ],
    probe: ".machine-run",
  },
  { id: "sec-review-4-agent-prompt", route: "?flags=linux-machines&scenario=sec-review-4-agent-snapshot#/machines", probe: "[role=alertdialog]" },
];
