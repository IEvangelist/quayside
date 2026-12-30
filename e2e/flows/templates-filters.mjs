// Filters for the Templates page (docs/specs/templates-filters.md): flows over the demo, and the
// states the accessibility audit visits in each of its modes, the pseudo-locale included. The
// catalog is the real one (demo/fixtures/features/w1-templates.ts); `w1-templates-arm` is a PC with
// an Arm processor, where SQL Server and the Service Bus emulator can't run.

const PAGE = "#/templates";
const FILTERED = `${PAGE}?kind=stack&has=web,no-license&sort=size`;
const BY_SIZE_NAME = "Templates by download size, smallest first";
const BY_SIZE = { role: "list", name: BY_SIZE_NAME };
const ON = { role: "list", name: "Filters that are on" };
const SEARCH = { role: "searchbox", name: "Filter templates" };
const chip = (name) => ({ role: "button", name: `Remove filter: ${name}` });
/** The title of the `n`th row of a list, from 1. */
const nthTitle = (list, n) => ({ css: `ul[aria-label="${list}"] > li:nth-child(${n}) .tpl-row-title` });
/** Opens a toolbar menu. React Aria names the menu after the button that opens it. */
const open = (button) => [{ click: { role: "button", name: button, exact: true } }, { waitFor: { role: "menu", name: button, exact: true } }];

/** Nothing in the toolbar or the chips under it runs past the page: the toolbar wraps instead. */
const fits = {
  run: async ({ page }) => {
    const past = await page.evaluate(() => {
      const edge = document.querySelector(".page")?.getBoundingClientRect().right ?? window.innerWidth;
      return [...document.querySelectorAll(".tpl-toolbar > *, .filter-chip, .filter-chips > .btn")]
        .filter((el) => el.getBoundingClientRect().right > edge + 0.5)
        .map((el) => (el.getAttribute("aria-label") || el.textContent || el.className).trim());
    });
    if (past.length) throw new Error(`These run past the page's edge: ${past.join(", ")}`);
  },
  title: "Nothing in the toolbar runs past the page",
};

/** Apps with a web page that need no license, then by download size. */
const narrow = [
  { waitFor: { role: "list", name: "Databases" } },
  { click: { role: "radio", name: "Apps" } },
  { expectUrl: /kind=stack/ },
  { expect: { role: "list", name: "Databases" }, count: 0 },
  ...open("Filters"),
  { expect: { role: "menuitemcheckbox", name: "Has a Web Page, 2 templates" } },
  { expect: { role: "menuitemcheckbox", name: "No Sign-In, 3 templates" } },
  { click: { role: "menuitemcheckbox", name: /^Has a Web Page/ } },
  { expect: { role: "menuitemcheckbox", name: /^Has a Web Page/ }, state: "checked" },
  // The menu stays open, and its counts follow what's picked.
  { expect: { role: "menuitemcheckbox", name: "No Sign-In, 1 template" } },
  { click: { role: "menuitemcheckbox", name: /^No License to Accept/ } },
  { press: "Escape" },
  { expect: { role: "menu" }, count: 0 },
  { expect: { role: "button", name: "Filters, 2 on" } },
  { expect: { role: "listitem", within: ON }, count: 3 },
  { expect: chip("Apps") },
  { expect: chip("Has a Web Page") },
  { expect: chip("No License to Accept") },
  { expect: { role: "list", name: "Stacks" } },
  { expect: { role: "list", name: "Cloud emulators" }, count: 0 },
  ...open("Sort: By Category"),
  { click: { role: "menuitemradio", name: "By Download Size" } },
  { waitFor: BY_SIZE },
  { expect: { role: "heading", name: "Stacks" }, count: 0 },
  { expect: { role: "listitem", within: BY_SIZE }, count: 2 },
  { expect: nthTitle(BY_SIZE_NAME, 1), text: "PostgreSQL with pgAdmin" },
  { expect: nthTitle(BY_SIZE_NAME, 2), text: "Kafka with a UI" },
  { expect: { role: "listitem", hasText: "Kafka with a UI", within: BY_SIZE }, text: "Stacks · Event streaming with a web UI" },
  { expectUrl: /has=web%2Cno-license/ },
  { expectUrl: /sort=size/ },
];

/** Extra routes for e2e/a11y-demo.mjs, in its ROUTES shape. `--only templates-filters` runs them all. */
export const a11y = [
  { id: "templates-filters", route: FILTERED },
  { id: "templates-filters-menu", route: FILTERED, steps: [{ wait: 600 }, { click: { role: "button", name: "Filters, 2 on" } }, { wait: 300 }], probe: "[role=menu]" },
  // A pattern, since in the pseudo-locale the category's name is a message inside the button's, in brackets of its own.
  { id: "templates-filters-category", route: `${PAGE}?kind=stack&has=runs-here,web`, steps: [{ wait: 600 }, { click: { role: "button", name: /^Category/ } }, { wait: 300 }], probe: "[role=menu]" },
  { id: "templates-filters-none", route: `${PAGE}?q=redis&kind=stack&has=web`, probe: ".no-results" },
];

export const flows = [
  {
    id: "templates-filters",
    title: "Narrow the templates to apps with a web page that need no license, sort them by size, reload, go away and back, then clear the filters",
    route: PAGE,
    steps: [
      ...narrow,
      { shot: "filtered" },
      { axe: true },
      { run: ({ page }) => page.reload(), title: "Reload the window" },
      { waitFor: BY_SIZE },
      { expect: { role: "listitem", within: ON }, count: 3 },
      { expect: { role: "radio", name: "Apps" }, state: "checked" },
      { expect: { role: "button", name: "Filters, 2 on" } },
      { expect: { role: "button", name: "Sort: By Download Size" } },
      { expect: nthTitle(BY_SIZE_NAME, 1), text: "PostgreSQL with pgAdmin" },
      { click: { role: "link", name: "Explore", exact: true } },
      { expectUrl: "#/explore" },
      { run: ({ page }) => page.goBack(), title: "Go back" },
      { waitFor: BY_SIZE },
      { expect: { role: "listitem", within: ON }, count: 3 },
      { click: { role: "button", name: "Clear Filters" } },
      { expect: ON, count: 0 },
      { expect: SEARCH, state: "focused" },
      { expect: { role: "button", name: "Filters", exact: true } },
      { expect: { role: "radio", name: "All" }, state: "checked" },
      // Clear Filters keeps the sort.
      { expect: { role: "listitem", within: BY_SIZE }, count: 22 },
      ...open("Sort: By Download Size"),
      { click: { role: "menuitemradio", name: "By Category" } },
      { waitFor: { role: "list", name: "Databases" } },
      { expectUrl: /#\/templates$/ },
    ],
  },
  {
    id: "templates-filters-small-window",
    title: "The filters fit the smallest window, the toolbar wrapping rather than running past it",
    route: PAGE,
    viewport: { width: 960, height: 640 },
    steps: [
      ...narrow,
      fits,
      { shot: "filtered-small" },
      { axe: true },
      ...open("Filters, 2 on"),
      { shot: "menu-small" },
      { axe: { include: "[role=menu]" } },
      { press: "Escape" },
      ...open("Category: All Categories"),
      { expect: { role: "menuitemradio", name: "Databases, 0 templates" } },
      { click: { role: "menuitemradio", name: "Databases, 0 templates" } },
      { waitFor: { role: "status", text: "No templates match these filters: Apps, Databases, Has a Web Page, No License to Accept." } },
      fits,
      { shot: "none-small" },
    ],
  },
  {
    id: "templates-filters-no-results",
    title: "When the text and the filters match nothing, the page says which filters are on, and Clear Filters brings everything back",
    route: `${PAGE}?q=redis&kind=stack&has=web`,
    steps: [
      { waitFor: { role: "status", text: "No templates match “redis” with these filters on: Apps, Has a Web Page." } },
      { expect: SEARCH, value: "redis" },
      { shot: "none" },
      { click: { role: "button", name: "Clear Filters", within: { css: ".no-results" } } },
      { waitFor: { role: "list", name: "Databases" } },
      { expect: SEARCH, value: "" },
      { expect: SEARCH, state: "focused" },
      { expect: ON, count: 0 },
      { expectUrl: /#\/templates$/ },
    ],
  },
  {
    id: "templates-filters-runs-here",
    title: "On a PC where some templates can't run, the page starts on those that can, with a chip saying so",
    route: PAGE,
    scenario: "w1-templates-arm",
    steps: [
      { waitFor: { role: "list", name: "Databases" } },
      { expect: chip("Runs on This Computer") },
      { expect: { role: "button", name: "Launch SQL Server…" }, count: 0 },
      ...open("Filters, 1 on"),
      { expect: { role: "menuitemcheckbox", name: "Runs on This Computer, 20 templates" }, state: "checked" },
      { press: "Escape" },
      { shot: "runs-here" },
      { click: chip("Runs on This Computer") },
      { expect: { role: "button", name: "Launch SQL Server…" }, state: "disabled" },
      { expect: { text: "SQL Server runs on x64 only, and this computer is Arm." } },
      { expect: { role: "button", name: "Filters", exact: true } },
      { expect: SEARCH, state: "focused" },
      // Off is in the URL, so a reload keeps every template showing.
      { expectUrl: /has=$/ },
      { run: ({ page }) => page.reload(), title: "Reload the window" },
      { waitFor: { role: "button", name: "Launch SQL Server…" } },
      { expect: ON, count: 0 },
    ],
  },
  {
    id: "templates-filters-keyboard",
    title: "Reach every filter from the keyboard in the toolbar's order, and remove one by its chip",
    route: PAGE,
    steps: [
      { waitFor: { role: "list", name: "Databases" } },
      { focus: SEARCH },
      { press: "Tab" },
      { expect: { role: "radio", name: "All" }, state: "focused" },
      { press: "ArrowRight" },
      { press: "Space" },
      { expect: { role: "radio", name: "Containers" }, state: "checked" },
      { press: "Tab" },
      { expect: { role: "button", name: "Category: All Categories" }, state: "focused" },
      { press: "Enter" },
      { waitFor: { role: "menu", name: "Category: All Categories" } },
      { press: "ArrowDown" },
      { press: "ArrowDown" },
      { expect: { role: "menuitemradio", name: /^Messaging/ }, state: "focused" },
      { press: "Enter" },
      { expect: { role: "menu" }, count: 0 },
      { expect: { role: "button", name: "Category: Messaging" }, state: "focused" },
      { expect: { role: "list", name: "Messaging" } },
      { expect: { role: "list", name: "Databases" }, count: 0 },
      { press: "Tab" },
      { expect: { role: "button", name: "Filters", exact: true }, state: "focused" },
      { press: "Enter" },
      { waitFor: { role: "menu", name: "Filters", exact: true } },
      { press: "ArrowDown" },
      { expect: { role: "menuitemcheckbox", name: /^Has a Web Page/ }, state: "focused" },
      { press: "Space" },
      { expect: { role: "menuitemcheckbox", name: /^Has a Web Page/ }, state: "checked" },
      { press: "Escape" },
      { expect: { role: "button", name: "Filters, 1 on" }, state: "focused" },
      { expect: { role: "listitem", within: { role: "list", name: "Messaging" } }, count: 2 },
      { press: "Tab" },
      { expect: { role: "button", name: "Sort: By Category" }, state: "focused" },
      { press: "Tab" },
      { expect: chip("Containers"), state: "focused" },
      { press: "Enter" },
      { expect: chip("Messaging"), state: "focused" },
      { expect: { role: "radio", name: "All" }, state: "checked" },
      { expect: { role: "listitem", within: ON }, count: 2 },
    ],
  },
];
