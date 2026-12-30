// Accessibility gaps, part two (docs/specs/a11y-gaps.md): tooltips that stay while hover or focus
// is on their control (1.4.13), the language of the page and of English text in a translated one
// (3.1.1, 3.1.2), Add Remote Engine's User field (1.3.5), the Run dialog's column labels (3.3.2),
// Undo for a removed saved log query (3.3.4), an app graph's network letters (1.4.1, 1.3.1), and
// ways to set a column's or the Ask dock's width and to move a graph without dragging (2.5.7).
import { readFileSync } from "node:fs";

const APP_LOGS = "#/apps/shop?tab=logs";
const GRAPH = "#/apps/shop?tab=graph";
const RUN = "#/images/nginx%3A1.29-alpine";
const TOOLTIP = { role: "tooltip" };
const SAVED = { role: "button", name: /^Saved/ };
const SAVED_DIALOG = { role: "dialog", name: "Saved queries for the shop app" };
const SWITCHER = { role: "button", name: /^Engine/ };

const GERMAN = /strings\.de-[\w-]+\.js$/;
/** Pull an Image's field hint in German, as German's file has it. */
const HINT_DE = JSON.parse(readFileSync(new URL("../../src/locales/strings.de.json", import.meta.url), "utf8")).pullDialog.image.hint;

/** Serves German's file without the hint, so the hint is English however far translation has got. */
const withoutHint = async (route) => {
  const response = await route.fetch();
  const body = await response.text();
  const at = body.indexOf(`\`${HINT_DE}\``);
  if (at < 0) throw new Error("German's file has no entry with Pull an Image's hint");
  // The entry starts after the comma or brace before its key, and ends after its closing backtick.
  const start = Math.max(body.lastIndexOf(",", at), body.lastIndexOf("{", at)) + 1;
  let end = at + HINT_DE.length + 2;
  if (body[end] === ",") end++;
  await route.fulfill({ response, body: body.slice(0, start) + body.slice(end) });
};

/** Where the graph sits in its view, from its stage's transform. */
const stage = (page) =>
  page.locator(".graph-stage").evaluate((el) => {
    const m = el.style.transform.match(/translate\((-?[\d.]+)px, (-?[\d.]+)px\)/);
    return { x: Number(m[1]), y: Number(m[2]) };
  });
/** A run step that fails unless `check` holds for the graph's position before and after `act`. */
const moves = (title, act, check) => ({
  title,
  run: async (ctx) => {
    const before = await stage(ctx.page);
    await act(ctx);
    const after = await stage(ctx.page);
    if (!check(before, after)) throw new Error(`The graph went from ${JSON.stringify(before)} to ${JSON.stringify(after)}.`);
  },
});
/** The widths Quayside keeps for the Containers table, as a drag leaves them. */
const keptWidths = (page) => page.evaluate(() => JSON.parse(localStorage.getItem("quayside.columnWidths.v1") ?? "{}"));
/** The saved queries' names, top to bottom, with the Undo row's sentence in brackets. */
const savedRows = (page) =>
  page.locator(".saved-queries-list").evaluate((list) => [...list.querySelectorAll(".saved-query")].map((li) => (li.classList.contains("saved-query-removed") ? `(${li.querySelector(".truncate").textContent})` : li.querySelector(".saved-query-name").textContent)));
const rowsRead = (expected) => ({
  title: `The saved queries read ${expected.join(", ")}`,
  run: async ({ page }) => {
    const rows = await savedRows(page);
    if (JSON.stringify(rows) !== JSON.stringify(expected)) throw new Error(`The saved queries read ${JSON.stringify(rows)}.`);
  },
});
const ALL_SAVED = ["Slow checkouts", "Errors without health checks", "Worker failures"];

/** Extra routes for e2e/a11y-demo.mjs, in its ROUTES shape. `--only a11y2` runs them all. */
export const a11y = [
  {
    id: "a11y2-run-rows",
    route: RUN,
    steps: [{ click: { role: "button", name: "Run…" } }, { wait: 400 }, { click: { role: "button", name: /^More Options/ } }, { click: { role: "button", name: "Add Variable" } }, { click: { role: "button", name: "Add Volume" } }, { wait: 300 }],
    probe: ".run-table",
  },
  {
    id: "a11y2-saved-undo",
    route: APP_LOGS,
    steps: [{ wait: 600 }, { click: SAVED }, { wait: 400 }, { click: { role: "button", name: "Remove Errors without health checks" } }, { wait: 400 }],
    probe: ".saved-query-removed",
  },
  { id: "a11y2-graph", route: GRAPH, steps: [{ wait: 600 }], probe: ".graph-legend" },
  { id: "a11y2-column-menu", route: "#/containers", steps: [{ wait: 900 }, { click: { role: "columnheader", name: /^Name/ }, button: "right" }, { wait: 300 }], probe: ".context-menu" },
  { id: "a11y2-dock-width", route: "#/containers", steps: [{ press: "Control+j" }, { wait: 500 }, { click: { role: "button", name: "Dock width" } }, { wait: 300 }], probe: ".ask-dock" },
];

export const flows = [
  {
    id: "a11y2-tooltip-stays-for-pointer",
    title: "A tooltip stays while the pointer is on its control, as the log scrolls and something else is pressed, and Esc closes it",
    route: APP_LOGS,
    steps: [
      { waitFor: ".log-format" },
      { hover: ".log-format" },
      { expect: TOOLTIP, timeout: 3_000 },
      {
        title: "The log scrolls under the tooltip's control's neighbor",
        run: async ({ page }) => {
          const moved = await page.locator(".logs-scroller").evaluate((el) => {
            const before = el.scrollTop;
            el.scrollTop = before > 0 ? 0 : el.scrollHeight;
            return el.scrollTop !== before;
          });
          if (!moved) throw new Error("The log didn't scroll; it has too few lines to.");
        },
      },
      { wait: 400 },
      { expect: TOOLTIP },
      {
        title: "Something else on the page is pressed, as with a pen or a second pointer, while the mouse rests",
        run: ({ page }) => page.locator(".statusbar").evaluate((el) => el.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, pointerType: "pen" }))),
      },
      { wait: 400 },
      { expect: TOOLTIP },
      { shot: "tooltip-stays" },
      { press: "Escape" },
      { expect: TOOLTIP, count: 0 },
    ],
  },
  {
    id: "a11y2-tooltip-stays-for-focus",
    title: "A tooltip keyboard focus opened stays while the pointer comes and goes, and goes once focus moves on",
    route: `${APP_LOGS}&summary=1`,
    steps: [
      { waitFor: ".log-top-row" },
      { focus: { css: ".log-top-row", nth: 0 } },
      { expect: TOOLTIP, text: /^Show only entries where/, timeout: 3_000 },
      // The pointer passes over the page and rests away from the control.
      { hover: "h1" },
      { wait: 600 },
      { expect: TOOLTIP, text: /^Show only entries where/ },
      { press: "Escape" },
      { expect: TOOLTIP, count: 0 },
      { expect: { css: ".log-top-row", nth: 0 }, state: "focused" },
    ],
  },
  {
    id: "a11y2-language-of-parts",
    title: "German marks the page as German, and English it hasn't translated yet as English",
    route: "#/settings?section=appearance",
    steps: [
      { run: ({ page }) => page.route(GERMAN, withoutHint), title: "Take Pull an Image's hint out of German's file" },
      { expect: { css: "html" }, attr: { lang: "en" } },
      { click: { role: "button", name: /Language$/ } },
      { click: { role: "option", name: /^Deutsch/ } },
      { expect: { css: "html" }, attr: { lang: "de" }, timeout: 10_000 },
      { go: "#/images" },
      { press: "Control+Shift+D" },
      { expect: { css: '[role="dialog"] .field-description span[lang="en"]' }, text: "Searches Docker Hub" },
      { axe: { include: '[role="dialog"]' } },
    ],
  },
  {
    id: "a11y2-remote-user-purpose",
    title: "Add Remote Engine's User field says it holds a user name, for autofill and assistive technology",
    route: "#/containers",
    steps: [
      { waitFor: SWITCHER },
      { click: SWITCHER },
      { click: { role: "button", name: "Add Remote Engine…" } },
      { waitFor: { role: "heading", name: "Add a Remote Engine" } },
      { expect: { role: "textbox", name: "User" }, attr: { autocomplete: "username" } },
      { expect: { role: "textbox", name: "Port" }, attr: { autocomplete: "off" } },
    ],
  },
  {
    id: "a11y2-run-dialog-labels",
    title: "The Run dialog labels each column of ports, variables and volumes, and names each field by its column and row",
    route: RUN,
    viewport: { width: 960, height: 640 },
    steps: [
      { click: { role: "button", name: "Run…" } },
      { expect: { role: "dialog", name: "Run a Container" } },
      // nginx exposes 80, so its port's row is there and labeled.
      { expect: { css: ".run-table-port .run-col", hasText: "Host port" } },
      { expect: { css: ".run-table-env" }, count: 0 },
      { click: { role: "button", name: "Add Port" } },
      { click: { role: "button", name: /^More Options/ } },
      { click: { role: "button", name: "Add Variable" } },
      { click: { role: "button", name: "Add Volume" } },
      { fill: { role: "textbox", name: "Host port 1", exact: true }, value: "8088" },
      { fill: { role: "textbox", name: "Host port 2", exact: true }, value: "8443" },
      { fill: { role: "textbox", name: "Container port 2", exact: true }, value: "443" },
      { fill: { role: "textbox", name: "Variable name 1", exact: true }, value: "NGINX_HOST" },
      { fill: { role: "textbox", name: "Value 1", exact: true }, value: "shop.localhost" },
      { fill: { role: "combobox", name: "Volume or folder 1", exact: true }, value: "web-cache" },
      { fill: { role: "textbox", name: "Path in container 1", exact: true }, value: "/var/cache/nginx" },
      // The box under Read-only, as a person clicks it.
      { click: { css: ".run-table-volume .checkbox-box" } },
      { expect: { role: "checkbox", name: "Read-only 1", exact: true }, state: "checked" },
      { expect: { role: "radiogroup", name: "Protocol 2", exact: true } },
      { expect: { role: "button", name: "Remove port 2", exact: true } },
      { shot: "run-dialog-labels" },
      { axe: { include: '[role="dialog"]' } },
      { click: { role: "button", name: "Run Container" } },
      {
        expectIpc: {
          cmd: "container_run",
          args: {
            spec: {
              ports: [
                { hostPort: 8088, containerPort: 80, protocol: "tcp" },
                { hostPort: 8443, containerPort: 443, protocol: "tcp" },
              ],
              env: [{ key: "NGINX_HOST", value: "shop.localhost" }],
              volumes: [{ source: "web-cache", target: "/var/cache/nginx", readOnly: true }],
            },
          },
        },
      },
    ],
  },
  {
    id: "a11y2-saved-query-undo",
    title: "Removing a saved query leaves Undo in its place, and Undo puts it back where it was",
    route: APP_LOGS,
    steps: [
      { click: SAVED },
      { expect: SAVED_DIALOG },
      rowsRead(ALL_SAVED),
      { click: { role: "button", name: "Remove Errors without health checks" } },
      { expectIpc: { cmd: "log_query_delete", args: { scope: { kind: "app", name: "shop" }, id: "q2" } } },
      rowsRead(["Slow checkouts", "(Removed Errors without health checks)", "Worker failures"]),
      { expect: { role: "button", name: "Undo", exact: true }, state: "focused" },
      { shot: "undo" },
      { axe: { include: ".saved-queries" } },
      { press: "Enter" },
      { expectIpc: { cmd: "log_query_restore", args: { query: { id: "q2", name: "Errors without health checks", scope: { kind: "app", name: "shop" } } } } },
      rowsRead(ALL_SAVED),
      { expect: { role: "button", name: /^Errors without health checks/ }, state: "focused" },
    ],
  },
  {
    id: "a11y2-saved-query-undo-refused",
    title: "Undo says why a removed query can't come back once its name was saved again",
    route: APP_LOGS,
    steps: [
      { fill: { role: "combobox", name: "Query logs for shop" }, value: "level>=warn" },
      { click: SAVED },
      { expect: SAVED_DIALOG },
      { click: { role: "button", name: "Remove Slow checkouts" } },
      { expect: { role: "button", name: "Undo", exact: true } },
      { fill: { label: "Save the current query as" }, value: "Slow checkouts" },
      { click: { role: "button", name: "Save", exact: true } },
      { expectIpc: { cmd: "log_query_save", args: { name: "Slow checkouts", query: "level>=warn" } } },
      { click: { role: "button", name: "Undo", exact: true } },
      { expect: { role: "alert" }, text: "Slow checkouts was saved again since, so the one you removed can't come back." },
      { expect: { role: "button", name: "Undo", exact: true }, count: 0 },
    ],
  },
  {
    id: "a11y2-graph-network-letters",
    title: "An app graph's network dots carry their network's letter, the legend names each network, and each service names its networks",
    route: GRAPH,
    steps: [
      { expect: { role: "list", name: "Networks" } },
      { expect: { css: ".graph-legend .graph-chip", hasText: "shop_frontend" }, text: /^F\s*shop_frontend$/ },
      { expect: { css: ".graph-legend .graph-chip", hasText: "shop_backend" }, text: /^B\s*shop_backend$/ },
      { expect: { css: '[data-node-id="api"] .graph-dot' }, count: 2 },
      { expect: { css: '[data-node-id="api"] .visually-hidden' }, text: /on networks shop_\w+ and shop_\w+/ },
      { expect: { css: '[data-node-id="web"] .visually-hidden' }, text: "on network shop_frontend" },
      { shot: "graph" },
    ],
  },
  {
    id: "a11y2-graph-pan-buttons",
    title: "A graph's pan buttons move it with a click, and from the keyboard",
    route: GRAPH,
    steps: [
      { waitFor: ".graph-stage" },
      moves(
        "Pan left moves the graph right, to show what's left of it",
        ({ page }) => page.getByRole("button", { name: "Pan left" }).click(),
        (a, b) => b.x > a.x && b.y === a.y,
      ),
      moves(
        "Pan right moves it back",
        ({ page }) => page.getByRole("button", { name: "Pan right" }).click(),
        (a, b) => b.x < a.x && b.y === a.y,
      ),
      moves(
        "Pan up, from the keyboard, moves it down",
        async ({ page }) => {
          await page.getByRole("button", { name: "Pan up" }).focus();
          await page.keyboard.press("Enter");
        },
        (a, b) => b.y > a.y && b.x === a.x,
      ),
      moves(
        "Pan down, with Space, moves it back up",
        async ({ page }) => {
          await page.getByRole("button", { name: "Pan down" }).focus();
          await page.keyboard.press("Space");
        },
        (a, b) => b.y < a.y && b.x === a.x,
      ),
    ],
  },
  {
    id: "a11y2-column-width-menu",
    title: "A column's header menu makes it wider or narrower without a drag, keeps the width, and fits it again",
    route: "#/containers",
    steps: [
      { expect: { role: "row", name: /shop-web-1/ } },
      { click: { role: "columnheader", name: /^Image/ }, button: "right" },
      { expect: { role: "menu", name: "Image column" } },
      { expect: { role: "menuitem", name: "Fit to Content" }, state: "disabled" },
      { shot: "column-menu" },
      { click: { role: "menuitem", name: "Wider" } },
      {
        title: "The wider width is kept, as a dragged one is",
        run: async ({ page }) => {
          const kept = (await keptWidths(page)).containers?.image;
          if (!(kept > 0)) throw new Error(`No width was kept for the Image column: ${JSON.stringify(await keptWidths(page))}.`);
        },
      },
      { go: "?#/containers" },
      { expect: { role: "row", name: /shop-web-1/ } },
      { click: { role: "columnheader", name: /^Image/ }, button: "right" },
      { click: { role: "menuitem", name: "Fit to Content" } },
      {
        title: "Fit to Content forgets the width",
        run: async ({ page }) => {
          const kept = await keptWidths(page);
          if (kept.containers?.image != null) throw new Error(`The Image column still has a kept width: ${JSON.stringify(kept)}.`);
        },
      },
    ],
  },
  {
    id: "a11y2-dock-width-menu",
    title: "The Ask dock's width menu widens and narrows it with clicks, and goes away in full screen",
    route: "#/containers",
    viewport: { width: 1600, height: 900 },
    steps: [
      { press: "Control+j" },
      { expect: { role: "separator", name: "Resize Ask Quayside" }, attr: { "aria-valuenow": "26" } },
      { click: { role: "button", name: "Dock width" } },
      { expect: { role: "menuitem", name: "Default Width" }, state: "disabled" },
      { shot: "dock-width-menu" },
      { click: { role: "menuitem", name: "Wider" } },
      { expect: { role: "separator", name: "Resize Ask Quayside" }, attr: { "aria-valuenow": "30" } },
      { expect: { role: "button", name: "Dock width" }, state: "focused" },
      { press: "Enter" },
      { click: { role: "menuitem", name: "Narrower" } },
      { click: { role: "button", name: "Dock width" } },
      { click: { role: "menuitem", name: "Narrower" } },
      { expect: { role: "separator", name: "Resize Ask Quayside" }, attr: { "aria-valuenow": "22" } },
      { click: { role: "button", name: "Full screen" } },
      { expect: { role: "button", name: "Dock width" }, count: 0 },
      { expect: { role: "button", name: "Exit full screen" }, state: "focused" },
      { click: { role: "button", name: "Exit full screen" } },
      { expect: { role: "button", name: "Full screen" }, state: "focused" },
      { click: { role: "button", name: "Dock width" } },
      { click: { role: "menuitem", name: "Default Width" } },
      { expect: { role: "separator", name: "Resize Ask Quayside" }, attr: { "aria-valuenow": "26" } },
    ],
  },
];
