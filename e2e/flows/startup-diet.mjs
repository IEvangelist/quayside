// Startup without what the first paint doesn't use (docs/specs/startup-diet.md): the Activity panel,
// the MCP confirmation dialog and the no-results art load after startup. Each flow reloads with that
// part's chunk held back, so its steps run in the moment before it arrives, then lets it through:
// the panel opens from the one press, an agent's requests wait for their dialog, and an empty list
// shows its yard whole. Each runs in English and again in the pseudo-locale.
import { pseudoName } from "../lib/pseudoName.mjs";
import { appReady } from "../lib/steps.mjs";

/** Holds a chunk back from the moment the page asks for it until `release` runs. */
function held(chunk) {
  let release = () => {};
  return {
    hold: {
      run: ({ page }) => {
        const gate = new Promise((open) => (release = open));
        return page.route(new RegExp(`/assets/${chunk}-[\\w-]+\\.js$`), async (route) => {
          await gate;
          await route.continue();
        });
      },
      title: `Hold back ${chunk}'s chunk`,
    },
    release: { run: () => release(), title: `Let ${chunk}'s chunk through` },
  };
}

const LANGUAGES = [
  { suffix: "", label: "", name: (english) => english },
  // Matches the accented form and the English, so the steps read the same as in English.
  { suffix: "-pseudo", label: ", in the pseudo-locale", flags: ["preview-languages"], name: (english, exact) => pseudoName(english, exact) },
];

/** Reloads, so the page asks for the chunk again, in the flow's language. */
const reload = (lang) => [
  {
    run: async ({ page }) => {
      if (lang.flags)
        await page.addInitScript(() => {
          const key = "quayside.preferences.v1";
          localStorage.setItem(key, JSON.stringify({ ...JSON.parse(localStorage.getItem(key) ?? "{}"), language: "pseudo" }));
        });
      await page.reload({ waitUntil: "load" });
      await appReady(page);
    },
    title: lang.flags ? "Reload in the pseudo-locale" : "Reload",
  },
  ...(lang.flags ? [{ expect: { css: "html" }, attr: { lang: "en-XA" } }] : []),
];
function activity(lang) {
  const { hold, release } = held("ActivityPanel");
  const N = lang.name;
  const panel = { role: "dialog", name: N("Activity", true) };
  return {
    id: `startup-diet-activity${lang.suffix}`,
    title: `Open Activity from the keyboard while its panel is still loading, then from the status bar${lang.label}`,
    route: "#/containers",
    ...(lang.flags ? { flags: lang.flags } : {}),
    steps: [
      hold,
      ...reload(lang),
      { press: "Control+Shift+A" },
      // The panel waits for its chunk rather than opening empty.
      { expect: { css: ".popover-activity" }, count: 0 },
      release,
      { expect: panel },
      { expect: { role: "tab", name: N("Activity", true) } },
      { expect: { role: "tab", name: N("Notifications", true) } },
      { shot: "panel" },
      { press: "Escape" },
      { expect: panel, state: "hidden" },
      { click: { role: "button", name: N(/and notifications$/) } },
      { expect: panel },
    ],
  };
}

/** An agent's second request, sent the way the backend does, expiring by the page's clock. */
const askAgain = {
  run: ({ page }) =>
    page.evaluate(() =>
      window.__TAURI_INTERNALS__.invoke("plugin:event|emit", {
        event: "mcp://confirm",
        payload: {
          id: 8,
          client: "Claude Code",
          tool: "stop_container",
          title: "Stop shop-web-1",
          detail: "Stops the container shop-web-1 (shop / web) on WSL Containers. Its data is kept.",
          destructive: false,
          engine: "wslc",
          expiresMs: Date.now() + 10 * 60_000,
        },
      }),
    ),
  title: "Another agent asks to stop shop-web-1",
};

function mcp(lang) {
  const { hold, release } = held("McpConfirmDialog");
  const N = lang.name;
  return {
    id: `startup-diet-mcp${lang.suffix}`,
    title: `An agent's request at startup and one that arrives before the dialog has loaded both wait for it, then Escape denies each${lang.label}`,
    route: "#/containers",
    scenario: "mcp-confirm",
    ...(lang.flags ? { flags: lang.flags } : {}),
    steps: [
      hold,
      ...reload(lang),
      askAgain,
      // Both requests are kept while the dialog is on its way.
      { expect: { css: ".mcp-confirm" }, count: 0 },
      release,
      { expect: { role: "alertdialog", name: "Restart shop-api-1" } },
      { expect: { css: ".mcp-confirm" }, text: N(/1 more waiting after this one/) },
      { expect: { role: "button", name: N("Deny", true) }, state: "focused" },
      { shot: "queued" },
      { press: "Escape" },
      { expectIpc: { cmd: "mcp_respond", args: { id: 7, decision: "deny" } } },
      { expect: { role: "alertdialog", name: "Stop shop-web-1" } },
      { press: "Escape" },
      { expectIpc: { cmd: "mcp_respond", args: { id: 8, decision: "deny" } } },
      { expect: { css: ".mcp-confirm" }, count: 0 },
    ],
  };
}

function noResults(lang) {
  const { hold, release } = held("NoResultsArt");
  const N = lang.name;
  return {
    id: `startup-diet-no-results${lang.suffix}`,
    title: `Filter the containers to nothing while the empty state's art is still loading: the yard shows whole when it arrives, and Clear Filters brings the list back${lang.label}`,
    route: "#/containers",
    ...(lang.flags ? { flags: lang.flags } : {}),
    steps: [
      hold,
      ...reload(lang),
      { expect: { role: "row", name: /shop-api-1/ } },
      { fill: { role: "searchbox", name: N("Filter containers") }, value: "zz-nothing" },
      { expect: { role: "row", name: /shop-api-1/ }, count: 0 },
      // No fact without its picture: nothing shows until the art arrives.
      { expect: { css: ".no-results" }, count: 0 },
      release,
      { expect: { css: ".no-results .no-results-art" } },
      { expect: { css: ".no-results .no-results-quip" } },
      { expect: { css: ".no-results .no-results-fact" }, text: "zz-nothing" },
      { shot: "yard" },
      { click: { role: "button", name: N("Clear Filters") } },
      { expect: { css: ".no-results" }, count: 0 },
      { expect: { role: "row", name: /shop-api-1/ } },
    ],
  };
}

export const flows = LANGUAGES.flatMap((lang) => [activity(lang), mcp(lang), noResults(lang)]);

export const a11y = [
  {
    id: "startup-diet-no-results",
    route: "#/containers",
    steps: [{ wait: 600 }, { fill: { role: "searchbox", name: "Filter containers", value: "zz-nothing" } }, { wait: 900 }],
    probe: ".no-results",
  },
];
