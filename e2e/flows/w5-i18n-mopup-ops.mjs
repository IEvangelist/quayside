// Languages: portability, remote engines and container operations (docs/specs/w5-i18n-sweep.md, the
// w5-i18n-mopup-ops share of the mop-up). The pseudo-locale shows each message from the catalog
// accented and a third longer, in brackets, so these flows switch to it in Settings > Appearance and
// check that Move, a container's page and its operations, the command palette, Add a Remote Engine,
// Portability, resource saver's lines, Windows containers' words and what an empty search says come
// from the catalog. English is unchanged, so every other flow reads the same text as before.

const APPEARANCE = "#/settings?section=appearance";
const FLAGS = ["preview-languages"];
// Found by its place, since its own label changes with the language.
const trigger = { css: ".language-picker .select-trigger" };

// src/lib/pseudo.ts's letters.
const PLAIN = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
const ACCENTED = [..."áƀçðéƒĝĥîĵķļɱñöþǫŕšţûṽŵẋýžÅƁÇÐÉƑĜĤÎĴĶĻṀÑÖÞǪŔŠŢÛṼŴẊÝŽ"];
const accent = (text) => [...text].map((c) => (PLAIN.includes(c) ? ACCENTED[PLAIN.indexOf(c)] : c)).join("");
const escape = (text) => text.replace(/[\\^$.*+?()[\]{}|]/g, "\\$&");
/** A message as the pseudo-locale shows it: its own words accented, the values put into it as they are. */
const filled = (english, values) => english.split(/(\{\{\w+\}\})/).map((part, i) => escape(i % 2 ? String(values[part.slice(2, -2)]) : accent(part))).join("");
/** A name or text that starts as the message does in the pseudo-locale. */
const pseudo = (english, values = {}) => new RegExp(`^\\[${filled(english, values)}`);
/** Text that holds the message, such as one inside another or after NoResults' quip. */
const holding = (english, values = {}) => new RegExp(`\\[${filled(english, values)}`);

const pick = (language) => [{ click: trigger }, { click: { role: "option", name: new RegExp(`^${escape(language)}`) } }];
const toPseudo = [...pick("Pseudo-locale"), { expect: { css: "html" }, attr: { lang: "en-XA" } }];
const toEnglish = [...pick("English"), { expect: { css: "html" }, attr: { lang: "en" } }];
const mark = { run: ({ page }) => page.evaluate(() => (window.__opsSameLoad = true)), title: "Mark this page load" };
const sameLoad = {
  run: async ({ page }) => {
    if (!(await page.evaluate(() => window.__opsSameLoad === true))) throw new Error("The page loaded again; the language should change without a reload.");
  },
  title: "Check the page didn't load again",
};

/** Extra routes for e2e/a11y-demo.mjs: the states these messages added. Its pseudo mode finds an English name's accented form. */
export const a11y = [
  {
    id: "w5-ops-move-confirm",
    route: "#/move",
    steps: [{ wait: 800 }, { click: '.move-pick:has-text("storefront") .checkbox-box' }, { wait: 300 }, { click: { role: "button", name: "Move to WSL Containers" } }, { wait: 400 }],
  },
  {
    id: "w5-ops-move-done",
    route: "#/move",
    steps: [
      { wait: 800 },
      { click: '.move-pick:has-text("scratch") .checkbox-box' },
      { wait: 300 },
      { click: { role: "button", name: "Move to WSL Containers" } },
      { wait: 400 },
      { click: { role: "button", name: "Move", exact: true } },
      { wait: 1500 },
    ],
    probe: ".move-footer",
  },
  { id: "w5-ops-containers-empty", route: "#/containers", steps: [{ wait: 600 }, { type: "zzqx", into: { role: "searchbox", name: "Filter containers" } }, { wait: 400 }], probe: ".no-results" },
  { id: "w5-ops-images-empty", route: "#/images", steps: [{ wait: 600 }, { type: "zzqx", into: { role: "searchbox", name: "Filter images" } }, { wait: 400 }], probe: ".no-results" },
];

export const flows = [
  {
    id: "w5-i18n-mopup-ops-move",
    title: "In the pseudo-locale, Move counts what it moves, asks and reports in whole messages, and English comes back without a reload",
    route: APPEARANCE,
    flags: FLAGS,
    steps: [
      mark,
      ...toPseudo,
      { go: "#/move" },
      { expect: { role: "heading", name: pseudo("Move to Another Engine") } },
      { expect: { role: "radiogroup", name: pseudo("Move from") } },
      { expect: { role: "region", name: pseudo("Volumes") } },
      { expect: { text: pseudo("Choose what to move.") } },
      { click: '.move-pick:has-text("scratch") .checkbox-box' },
      // One volume, as one whole sentence for the count.
      { expect: { text: pseudo("{{count}} item. What moves is stopped on", { count: 1 }) } },
      { click: { role: "button", name: pseudo("Move to ") } },
      { expect: { role: "alertdialog", name: pseudo("Move ") } },
      { expect: { text: pseudo("Quayside stops what moves on") } },
      { click: { role: "button", name: pseudo("Move"), within: { role: "alertdialog" } } },
      { expectIpc: { cmd: "move_run", args: { request: (r) => r.volumes.includes("scratch") } } },
      { expect: { role: "list", name: pseudo("What's moving") } },
      { expect: { css: ".move-item-status", text: pseudo("Moved") }, timeout: 10_000 },
      { expect: { css: ".move-footer", text: holding("Everything is still on") } },
      { expect: { css: ".move-footer", text: holding("{{count}} item moved.", { count: 1 }) } },
      { shot: "moved" },
      { click: { role: "button", name: pseudo("Move More") } },
      { go: APPEARANCE },
      ...toEnglish,
      { go: "#/move" },
      { expect: { role: "heading", name: "Move to Another Engine", exact: true } },
      { expect: { text: "Choose what to move. Volumes and images an app or container uses come with it." } },
      sameLoad,
    ],
  },
  {
    id: "w5-i18n-mopup-ops-container",
    title: "In the pseudo-locale, a container's page and its Duplicate dialog show their text from the catalog",
    route: APPEARANCE,
    flags: FLAGS,
    steps: [
      ...toPseudo,
      { go: "#/containers/shop-api-1?tab=stats" },
      { expect: { role: "tab", name: pseudo("Stats") } },
      { expect: { role: "group", name: pseudo("Container actions") } },
      { expect: { text: pseudo("Sampled every {{seconds}} seconds while Quayside is visible.", { seconds: 3 }) } },
      { click: { role: "button", name: pseudo("More actions for {{name}}", { name: "shop-api-1" }) } },
      { click: { role: "menuitem", name: pseudo("Duplicate…") } },
      { expect: { role: "dialog", name: pseudo("Duplicate {{name}}", { name: "shop-api-1" }) } },
      { expect: { role: "textbox", name: pseudo("Name") } },
      { expect: { role: "checkbox", name: pseudo("Start it after creating it") } },
      { axe: { include: "[role=dialog]" } },
      { shot: "duplicate", of: { role: "dialog" } },
      { press: "Escape" },
    ],
  },
  {
    id: "w5-i18n-mopup-ops-palette",
    title: "In the pseudo-locale, the command palette's commands come from the catalog, and so does what it offers for any text typed",
    route: APPEARANCE,
    flags: FLAGS,
    steps: [
      ...toPseudo,
      { go: "#/containers/shop-api-1" },
      { press: "Control+k" },
      { expect: { role: "searchbox", name: pseudo("Search commands") } },
      { expect: { role: "menuitem", name: pseudo("Go to Containers") } },
      { expect: { role: "menuitem", name: pseudo("Rename {{name}}…", { name: "shop-api-1" }) } },
      { type: "zzqx" },
      // Something typed can always be looked for on every engine, so the palette is never empty.
      { expect: { role: "menuitem", name: pseudo("Find on Every Engine: {{text}}", { text: "zzqx" }) } },
      { shot: "typed", of: ".palette-list" },
      { press: "Escape" },
    ],
  },
  {
    id: "w5-i18n-mopup-ops-remote",
    title: "In the pseudo-locale, Add a Remote Engine and its connection test speak the language",
    route: APPEARANCE,
    flags: FLAGS,
    timeout: 90_000,
    steps: [
      ...toPseudo,
      { go: "#/settings?section=remote-engines" },
      { click: { role: "button", name: pseudo("Add Remote Engine…") } },
      { expect: { role: "dialog", name: pseudo("Add a Remote Engine") } },
      { fill: { role: "combobox", name: pseudo("Host") }, value: "build-box" },
      { press: "Tab" },
      { click: { role: "button", name: pseudo("Test Connection") } },
      { expect: { role: "list", name: pseudo("Testing ") } },
      { expect: { role: "button", name: pseudo("Add and Use") }, state: "enabled", timeout: 20_000 },
      { expect: { role: "button", name: pseudo("Test Again") } },
      { axe: { include: "[role=dialog]" } },
      { shot: "tested", of: { role: "dialog" } },
      { click: { role: "button", name: pseudo("Cancel"), within: { role: "dialog" } } },
    ],
  },
  {
    id: "w5-i18n-mopup-ops-portability",
    title: "In the pseudo-locale, an app's Portability tab, its chips and its table come from the catalog",
    route: APPEARANCE,
    flags: FLAGS,
    steps: [
      ...toPseudo,
      { go: "#/apps/shop?tab=portability" },
      { expect: { role: "group", name: pseudo("How {{name}} runs on each engine", { name: "shop" }) } },
      { expect: { role: "radiogroup", name: pseudo("Engines") } },
      { expect: { role: "heading", name: pseudo("Every engine") } },
      { expect: { text: pseudo("Quayside read {{file}} and checked the", { file: "compose.yaml" }) } },
      { shot: "portability" },
    ],
  },
  {
    id: "w5-i18n-mopup-ops-saver",
    title: "In the pseudo-locale, a resting engine's banner says when and why Quayside stopped it in a whole message",
    route: APPEARANCE,
    flags: [...FLAGS, "resource-saver"],
    scenario: "w2-resource-saver-resting",
    steps: [
      ...toPseudo,
      { go: "#/containers" },
      // The rest line is one message, with the idle time's own plural inside it.
      { expect: { text: holding("Quayside stopped it at ") } },
      { expect: { text: holding("{{count}} minutes", { count: 10 }) } },
      { shot: "resting" },
    ],
  },
  {
    id: "w5-i18n-mopup-ops-windows",
    title: "In the pseudo-locale, Windows containers' verdict and each image's fit come from the catalog",
    route: APPEARANCE,
    flags: [...FLAGS, "windows-containers"],
    query: { engine: "windows" },
    steps: [
      ...toPseudo,
      { go: "#/images" },
      { expect: { text: pseudo("Runs here") }, count: { min: 1 } },
      { type: "zzqx", into: { role: "searchbox", name: pseudo("Filter images") } },
      { expect: { role: "status", text: holding("No images match “{{query}}”.", { query: "zzqx" }) } },
    ],
  },
];
