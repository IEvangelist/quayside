// Detail pages and the sidebar in a short window (docs/specs/retro-0.12.md#retro-small-window). Below
// 760px of window height a detail page's fact tiles fold into one line that opens them, the tabs
// start high enough to use, focus mode is remembered per tab, and the sidebar keeps more pages and
// every group's heading in view.
const small = { width: 960, height: 640 };
const API = "#/containers/shop-api-1";
const show = { role: "button", name: "Show Details", exact: true };
const hide = { role: "button", name: "Hide Details", exact: true };
const focusOn = { role: "button", name: "Focus on This Panel", exact: true };
const focusOff = { role: "button", name: "Exit Focus Mode", exact: true };

/** Fails unless the page's tab bar starts above `limit` pixels from the top of the window. */
const tabsAbove = (limit) => ({
  title: `The tab bar starts above ${limit}px`,
  run: async ({ page }) => {
    const tabs = page.locator("main [role=tablist]").first();
    await tabs.waitFor();
    const top = await tabs.evaluate((el) => Math.round(el.getBoundingClientRect().top));
    if (top >= limit) throw new Error(`The tab bar starts at ${top}px of ${page.viewportSize().height}`);
  },
});

/** Fails unless `count` log lines show whole, inside the log's viewport and above the status bar. */
const linesShown = (count) => ({
  title: `${count} log lines show whole`,
  run: async ({ page }) => {
    const shown = () =>
      page.evaluate(() => {
        const view = document.querySelector("main .logs-scroller")?.getBoundingClientRect();
        if (!view) return 0;
        const bottom = Math.min(view.bottom, document.querySelector(".statusbar")?.getBoundingClientRect().top ?? innerHeight);
        return [...document.querySelectorAll("main .log-line")].filter((line) => {
          const r = line.getBoundingClientRect();
          return r.height > 0 && r.top >= view.top - 0.5 && r.bottom <= bottom + 0.5;
        }).length;
      });
    const settled = await page.waitForFunction((n) => document.querySelectorAll("main .log-line").length >= n, count, { timeout: 5000 }).catch(() => null);
    for (let i = 0; i < 20; i++) {
      if ((await shown()) >= count) return;
      await page.waitForTimeout(100);
    }
    throw new Error(`${await shown()} log lines show${settled ? "" : " (the log never had that many)"}`);
  },
});

const DETAIL_PAGES = ["#/apps/shop", "#/images/postgres%3A17-alpine", "#/volumes/shop_pgdata", "#/networks/shop_backend", "#/builds/3f9c2a71-5b8e-4d0a-9c61-2e7b8f4d1a90", "?engine=podman#/pods/ledger"];

export const flows = [
  {
    id: "small-window-container",
    title: "In the smallest window a container's facts fold into one line, so its tabs and newest log lines show without scrolling",
    route: `${API}?tab=logs`,
    viewport: small,
    steps: [
      { expect: show, attr: { "aria-expanded": "false" } },
      { expect: { css: ".facts-line" }, text: "shop-api:latest" },
      { expect: { css: "main dl.facts" }, state: "hidden" },
      tabsAbove(300),
      linesShown(6),
      { shot: "folded" },
      { click: show },
      { expect: hide, attr: { "aria-expanded": "true" } },
      { expect: { css: "main dl.facts" }, text: /Container ID/i },
      { axe: { include: "main" } },
      { shot: "opened" },
      // The rest of the line folds them again, as the chevron does.
      { click: { css: ".facts-line-items" } },
      { expect: { css: "main dl.facts" }, state: "hidden" },
      { expect: show, attr: { "aria-expanded": "false" } },
    ],
  },
  {
    id: "small-window-focus-logs",
    title: "Focus mode on a container's Logs shows 15 lines in the smallest window, and every container's Logs opens that way until you leave it",
    route: `${API}?tab=logs`,
    viewport: small,
    steps: [
      { click: focusOn },
      { expect: focusOff },
      linesShown(15),
      { shot: "focused" },
      // Each tab remembers its own: Inspect wasn't left in focus mode.
      { click: { role: "tab", name: "Inspect" } },
      { expect: focusOn },
      { click: { role: "tab", name: "Logs" } },
      { expect: focusOff },
      { go: "#/containers/shop-web-1?tab=logs" },
      { expect: focusOff },
      // Apps remember their own tabs.
      { go: "#/apps/shop?tab=logs" },
      { expect: focusOn },
      { go: `${API}?tab=logs` },
      { press: "Escape" },
      { expect: focusOn },
      { go: "#/containers/shop-web-1?tab=logs" },
      { expect: focusOn },
    ],
  },
  {
    id: "small-window-detail-pages",
    title: "In the smallest window every kind of detail page starts its tabs above 360px, where they started at 450 to 740",
    route: "#/containers",
    viewport: small,
    steps: DETAIL_PAGES.flatMap((route) => [{ go: route }, { expect: show }, tabsAbove(360)]),
  },
  {
    id: "small-window-tall",
    title: "A window 760px or taller shows a detail page's facts as tiles, as always",
    route: `${API}?tab=logs`,
    viewport: { width: 1280, height: 800 },
    steps: [
      { expect: { css: "main dl.facts" }, text: /Container ID/i },
      { expect: { css: ".facts-line" }, state: "hidden" },
    ],
  },
  {
    id: "small-window-sidebar",
    title: "In the smallest window the sidebar shows 13 of its 16 pages in 28px rows, and More holds the other 3",
    route: "#/containers",
    viewport: small,
    steps: [
      { expect: { role: "button", name: "More, 3 pages", exact: true } },
      { expect: { role: "link", name: "Tests", exact: true } },
      {
        title: "Each page's row is 28px",
        run: async ({ page }) => {
          const heights = await page.locator(".nav-groups .nav-link").evaluateAll((links) => [...new Set(links.filter((l) => l.offsetParent).map((l) => Math.round(l.getBoundingClientRect().height)))]);
          if (heights.join() !== "28") throw new Error(`Rows are ${heights.join(", ")}px`);
        },
      },
      { click: { role: "button", name: "More, 3 pages", exact: true } },
      { expect: { role: "menuitem" }, count: 3 },
      { click: { role: "menuitem", name: "Engines" } },
      { expectUrl: "#/engines" },
      { expect: { role: "button", name: "More, 3 pages", exact: true }, attr: { "data-active": "true" } },
    ],
  },
  {
    id: "small-window-sidebar-flags",
    title: "With every Labs page on, the smallest window still shows each sidebar group's heading and first pages",
    route: "#/containers",
    flags: "all",
    viewport: small,
    steps: [
      { expect: { role: "button", name: "Engine", exact: true } },
      { expect: { role: "button", name: "Workflows", exact: true } },
      { expect: { role: "button", name: "Extensions", exact: true } },
      { expect: { role: "link", name: "Explore", exact: true } },
      { expect: { role: "link", name: "Templates", exact: true } },
      { expect: { role: "link", name: "Containers 8" } },
      { shot: "flags" },
    ],
  },
];

export const a11y = [
  // Focus mode, which tightens in a short window (narrow, pseudo) and is unchanged at 200% text.
  { id: "small-window-focus", route: `${API}?tab=logs&expand=1` },
  // Every Labs page on: a short window keeps three groups' headings in the sidebar.
  { id: "small-window-flags", route: "?flags=all#/containers" },
];
