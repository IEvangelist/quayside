// Long tables (docs/specs/retro-0.12.md, "retro-tables"): past 120 rows a table renders only the rows
// in view through React Aria's virtualizer, and still works as one table: it says how many rows it
// has, the keyboard reaches every row, and selecting and sorting cover the rows out of view. Volumes'
// 501 rows come from demo/fixtures/features/dialogs.ts, Containers' 300 from features/tables.ts.

const VOLUMES = "?scenario=dialogs-many#/volumes";
const CONTAINERS = "?scenario=tables-containers#/containers";
const GRID = { role: "grid", name: "Volumes" };
const SELECT_ALL = "[role=columnheader].col-select .checkbox-box";
const BAR = { role: "toolbar" };
/** A body row by its position: the header is row 1. */
const row = (index) => ({ css: `[role=grid] [role=row][aria-rowindex="${index}"]` });

/** How many of a table's rows are in the page, and how many it says it has. */
const rowsOf = (label) =>
  document.querySelector(`[role=grid][aria-label="${label}"]`) && {
    inPage: document.querySelectorAll(`[role=grid][aria-label="${label}"] [role=row][aria-rowindex]:not([aria-rowindex="1"])`).length,
    count: Number(document.querySelector(`[role=grid][aria-label="${label}"]`).getAttribute("aria-rowcount")) - 1,
  };

const onlyRowsInView = (label, count) => ({
  title: `Only the rows in view of ${label}'s ${count} are in the page`,
  run: async ({ page }) => {
    const rows = await page.evaluate(rowsOf, label);
    if (!rows) throw new Error(`There's no table named ${label}.`);
    if (rows.count !== count) throw new Error(`The table says it has ${rows.count} rows, not ${count}.`);
    if (rows.inPage >= 60) throw new Error(`${rows.inPage} of ${rows.count} rows are in the page; only the ones in view should be.`);
  },
});

/**
 * Opens Volumes again from Ports and prints how long its 501 rows took to show, from the route
 * changing to the frame after the first rows are drawn. The budget is 500 ms on the demo's production
 * build (docs/performance.md); hosted runners are too uneven to hold a page to that, so the flow
 * fails only past 2 seconds, where rendering every row would land.
 */
const timeOpen = {
  title: "Leave Volumes and come back: its 501 rows show in well under 2 seconds",
  timeout: 60_000,
  run: async ({ page }) => {
    await page.evaluate(() => (location.hash = "/ports"));
    await page.waitForFunction(() => location.hash === "#/ports" && !document.querySelector('[role=grid][aria-label="Volumes"]'), null, { timeout: 30_000 });
    await page.waitForTimeout(800);
    const ms = await page.evaluate(
      () =>
        new Promise((done) => {
          const start = performance.now();
          location.hash = "/volumes";
          const check = () => {
            const grid = document.querySelector('[role=grid][aria-label="Volumes"]');
            if (grid && grid.querySelectorAll("[role=row][aria-rowindex]").length >= 10) requestAnimationFrame(() => setTimeout(() => done(performance.now() - start), 0));
            else requestAnimationFrame(check);
          };
          check();
        }),
    );
    console.log(`    Volumes showed its 501 rows ${ms.toFixed(0)} ms after the route changed.`);
    if (ms > 2000) throw new Error(`Volumes took ${ms.toFixed(0)} ms to show its rows; the budget is 500 ms on the demo's production build.`);
  },
};

/** The page's JavaScript heap after a forced garbage collection, held to the 60 MB budget. */
const heapAfterGc = {
  title: "With 501 volumes listed, the page holds under 60 MB of JavaScript heap",
  run: async ({ page }) => {
    const cdp = await page.context().newCDPSession(page);
    for (let i = 0; i < 3; i++) await cdp.send("HeapProfiler.collectGarbage");
    const { usedSize } = await cdp.send("Runtime.getHeapUsage");
    await cdp.detach();
    const mb = usedSize / 1024 / 1024;
    console.log(`    JavaScript heap with 501 volumes listed: ${mb.toFixed(1)} MB after a forced collection.`);
    if (mb > 60) throw new Error(`The page holds ${mb.toFixed(1)} MB of JavaScript heap with 501 volumes listed; the budget is 60 MB.`);
  },
};

/** The focused element is a row that's on screen, not under the window's edge. */
const focusedRowOnScreen = {
  title: "The focused row is on screen",
  run: async ({ page }) => {
    const seen = await page.evaluate(() => {
      const el = document.activeElement;
      const main = document.querySelector("main").getBoundingClientRect();
      const r = el.getBoundingClientRect();
      return { role: el.getAttribute("role"), index: el.getAttribute("aria-rowindex"), top: r.top, bottom: r.bottom, mainTop: main.top, mainBottom: main.bottom };
    });
    if (seen.role !== "row") throw new Error(`Focus is on a ${seen.role ?? "element with no role"}, not a row.`);
    if (seen.top < seen.mainTop - 1 || seen.bottom > seen.mainBottom + 1) throw new Error(`Row ${seen.index} has focus but sits at ${Math.round(seen.top)} to ${Math.round(seen.bottom)}, outside the page's ${Math.round(seen.mainTop)} to ${Math.round(seen.mainBottom)}.`);
  },
};

/** Extra routes for e2e/a11y-demo.mjs, in its ROUTES shape: the long lists, as they first show. */
export const a11y = [
  { id: "tables-volumes-long", route: VOLUMES, steps: [{ wait: 1500 }] },
  { id: "tables-containers-long", route: CONTAINERS, steps: [{ wait: 1500 }] },
];

export const flows = [
  {
    id: "tables-volumes-long",
    title: "Open Volumes with 501 volumes: only the rows in view are in the page, and it opens and holds its memory within budget",
    route: VOLUMES,
    viewport: { width: 1280, height: 800 },
    timeout: 120_000,
    steps: [
      { expect: GRID, attr: { "aria-rowcount": "502" }, timeout: 30_000 },
      { expect: row(2) },
      onlyRowsInView("Volumes", 501),
      { shot: "long-list" },
      timeOpen,
      onlyRowsInView("Volumes", 501),
      heapAfterGc,
    ],
  },
  {
    id: "tables-volumes-keyboard",
    title: "Move through 501 volumes from the keyboard: End reaches the last row and brings it into view, and Home comes back",
    route: VOLUMES,
    steps: [
      { expect: GRID, attr: { "aria-rowcount": "502" }, timeout: 30_000 },
      { focus: row(2) },
      { press: "End" },
      { expect: row(502), state: "focused", text: "shop_pgdata" },
      focusedRowOnScreen,
      { shot: "last-row" },
      { press: "ArrowUp" },
      { expect: row(501), state: "focused" },
      { press: "Home" },
      { expect: row(2), state: "focused" },
      focusedRowOnScreen,
      { press: "PageDown" },
      {
        title: "PageDown moves focus a window's worth of rows down",
        run: async ({ page }) => {
          const index = Number(await page.evaluate(() => document.activeElement?.getAttribute("aria-rowindex")));
          if (!(index > 6)) throw new Error(`After PageDown focus is on row ${index}; it should be several rows down from row 2.`);
        },
      },
      focusedRowOnScreen,
    ],
  },
  {
    id: "tables-volumes-select-sort",
    title: "Select all 501 volumes and sort them: both cover the rows out of view",
    route: VOLUMES,
    steps: [
      { expect: GRID, attr: { "aria-rowcount": "502" }, timeout: 30_000 },
      { click: SELECT_ALL },
      { expect: BAR, text: "501 volumes selected" },
      { click: { role: "columnheader", name: /^Name/ } },
      { expect: { role: "columnheader", name: /^Name/ }, attr: { "aria-sort": "descending" } },
      { expect: row(2), text: "shop_pgdata" },
      { expect: BAR, text: "501 volumes selected" },
    ],
  },
  {
    id: "tables-volumes-narrow",
    title: "The long Volumes list at the smallest window: its columns fit, and nothing scrolls sideways",
    route: VOLUMES,
    viewport: { width: 960, height: 640 },
    steps: [
      { expect: GRID, attr: { "aria-rowcount": "502" }, timeout: 30_000 },
      onlyRowsInView("Volumes", 501),
      {
        title: "The table frame doesn't scroll sideways",
        run: async ({ page }) => {
          const frame = await page.evaluate(() => {
            const f = document.querySelector(".table-frame[data-virtualized]");
            return f && { scroll: f.scrollWidth, client: f.clientWidth };
          });
          if (!frame) throw new Error("The long table isn't in a virtualized frame.");
          if (frame.scroll > frame.client + 1) throw new Error(`The frame scrolls sideways: ${frame.scroll}px of table in ${frame.client}px.`);
        },
      },
      { shot: "narrow" },
    ],
  },
  {
    id: "tables-containers-long",
    title: "Open Containers with 300 running containers: the rows in view show, and their CPU and memory follow each sample",
    route: CONTAINERS,
    viewport: { width: 1600, height: 1000 },
    timeout: 90_000,
    steps: [
      { expect: { role: "grid", name: "Containers" }, timeout: 30_000 },
      {
        title: "Only the rows in view of the long table are in the page",
        run: async ({ page }) => {
          const rows = await page.evaluate(rowsOf, "Containers");
          if (!rows || rows.count < 300) throw new Error(`The long table has ${rows?.count ?? 0} rows; it should have the 300 and more.`);
          if (rows.inPage >= 60) throw new Error(`${rows.inPage} of ${rows.count} rows are in the page; only the ones in view should be.`);
        },
      },
      { expect: { role: "columnheader", name: "CPU" } },
      {
        title: "load-000's CPU and memory change with the next samples",
        timeout: 30_000,
        run: async ({ page }) => {
          // Read afresh each time: the row's cells are React Aria's to replace.
          const readings = () => {
            const row = [...document.querySelectorAll('[role=grid][aria-label="Containers"] [role=row]')].find((r) => r.textContent.includes("load-000"));
            return row ? [...row.querySelectorAll("[data-live]")].map((c) => c.textContent).join(" | ") : "";
          };
          await page.waitForFunction(() => {
            const row = [...document.querySelectorAll('[role=grid][aria-label="Containers"] [role=row]')].find((r) => r.textContent.includes("load-000"));
            return /\d.*\|.*\d/.test(row ? [...row.querySelectorAll("[data-live]")].map((c) => c.textContent).join(" | ") : "");
          }, null, { timeout: 15_000 });
          const first = await page.evaluate(readings);
          await page.waitForFunction(
            (was) => {
              const row = [...document.querySelectorAll('[role=grid][aria-label="Containers"] [role=row]')].find((r) => r.textContent.includes("load-000"));
              return (row ? [...row.querySelectorAll("[data-live]")].map((c) => c.textContent).join(" | ") : was) !== was;
            },
            first,
            { timeout: 15_000 },
          );
        },
      },
      { shot: "live" },
      {
        title: "Scroll to the end of the page: the last rows come into the page",
        run: async ({ page }) => {
          await page.evaluate(() => document.querySelector("main").scrollTo({ top: 1e7 }));
          await page.waitForFunction(() => {
            const grid = document.querySelector('[role=grid][aria-label="Containers"]');
            const count = Number(grid.getAttribute("aria-rowcount"));
            return !!grid.querySelector(`[role=row][aria-rowindex="${count}"]`);
          }, null, { timeout: 10_000 });
        },
      },
      { expect: { role: "row", name: /load-299/ } },
    ],
  },
];
