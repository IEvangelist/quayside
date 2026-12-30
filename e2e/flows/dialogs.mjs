// Dialogs that fit their content and the window (docs/specs/dialogs.md): a bulk confirmation lists
// what it affects, one row each, and says which ones stay and why; a dialog taller than the window
// scrolls its body between a header and a footer that hold still. Scenarios come from
// demo/fixtures/features/dialogs.ts.

const VOLUMES = "?scenario=dialogs-volumes#/volumes";
const MANY = "?scenario=dialogs-many#/volumes";
const NETWORKS = "?scenario=dialogs-networks#/networks?view=list";
const RUN_FROM = "#/images/nginx%3A1.29-alpine";
// The header's checkbox, in a table (`th`) or a long table's virtualized header (a `div`).
const SELECT_ALL = "[role=columnheader].col-select .checkbox-box";
const BAR = { role: "toolbar" };
const DELETE_8 = { role: "alertdialog", name: "Delete 8 volumes?" };
// By name: a toast is an alertdialog too, and the demo's engine update toast comes when it likes.
const REMOVE_2_NETWORKS = { role: "alertdialog", name: "Remove 2 networks?" };
const REMOVE_3_IMAGES = { role: "alertdialog", name: "Remove 3 images?" };
const REMOVE_2_CONTAINERS = { role: "alertdialog", name: "Remove 2 containers?" };
const RUN = { role: "dialog", name: "Run a Container" };

/** What's wrong with the open dialog's frame: its title or buttons outside its box, the box past the window, or anything in it scrolling sideways. */
function frameProblems() {
  const modal = document.querySelector(".modal");
  if (!modal) return ["No dialog is open."];
  const box = modal.getBoundingClientRect();
  const inside = (el) => {
    const r = el.getBoundingClientRect();
    return r.top >= box.top - 1 && r.bottom <= box.bottom + 1 && r.left >= box.left - 1 && r.right <= box.right + 1;
  };
  const problems = [];
  if (box.top < 0 || box.bottom > innerHeight + 1 || box.left < 0 || box.right > innerWidth + 1) problems.push(`The dialog runs past the ${innerWidth}x${innerHeight} window: ${Math.round(box.left)},${Math.round(box.top)} to ${Math.round(box.right)},${Math.round(box.bottom)}.`);
  const title = modal.querySelector(".dialog-title");
  if (!title || !inside(title)) problems.push("The title isn't inside the dialog.");
  for (const button of modal.querySelectorAll(".dialog-actions button")) if (!inside(button)) problems.push(`${button.textContent.trim()} isn't inside the dialog.`);
  for (const el of [modal, ...modal.querySelectorAll(".dialog-body")]) {
    if (el.scrollWidth > el.clientWidth + 1) problems.push(`${el.className} scrolls sideways: ${el.scrollWidth}px of content in ${el.clientWidth}px.`);
  }
  if (modal.scrollTop > 0) problems.push("The dialog itself scrolled; only its body should.");
  return problems;
}

const framed = (title = "The title and the buttons are inside the dialog, which fits the window and scrolls nothing sideways") => ({
  title,
  run: async ({ page }) => {
    const problems = await page.evaluate(frameProblems);
    if (problems.length) throw new Error(problems.join("\n"));
  },
});

/**
 * Scrolls the open dialog's body to its end with the mouse wheel, and fails unless it gets there
 * while the title and the buttons hold still. One wheel covers the distance left, as a fast flick
 * does, and the page says when the scroll has settled. A tick of 400 px at a time took a round trip
 * each, about 40 for 500 rows, which ran past the step's 10 seconds on CI's runners. Rows drawn on
 * the way can make the body taller, so it flicks again until nothing is left.
 */
const scrollBody = {
  title: "Scroll the body to its end: the title and the buttons stay where they were",
  run: async ({ page }) => {
    const body = page.locator(".modal .dialog-body");
    const before = await page.evaluate(() => ({ title: document.querySelector(".modal .dialog-title").getBoundingClientRect().top, actions: document.querySelector(".modal .dialog-actions").getBoundingClientRect().top }));
    const sizes = await body.evaluate((b) => ({ scroll: b.scrollHeight, client: b.clientHeight }));
    if (sizes.scroll <= sizes.client) throw new Error(`The body doesn't overflow (${sizes.scroll}px of content in ${sizes.client}px), so there's nothing to scroll.`);
    await body.hover();
    let left = sizes.scroll - sizes.client;
    for (let i = 0; i < 5 && left > 1; i++) {
      await page.mouse.wheel(0, left);
      // Until it holds still for two frames, then what's left below.
      left = await body.evaluate(async (b) => {
        const frame = () => new Promise((done) => requestAnimationFrame(done));
        for (let last = -1, n = 0; n < 120 && b.scrollTop !== last; n++) {
          last = b.scrollTop;
          await frame();
          await frame();
        }
        return b.scrollHeight - b.clientHeight - b.scrollTop;
      });
    }
    if (left > 1) throw new Error(`The body stopped ${Math.round(left)}px short of its end.`);
    const after = await page.evaluate(() => ({ title: document.querySelector(".modal .dialog-title").getBoundingClientRect().top, actions: document.querySelector(".modal .dialog-actions").getBoundingClientRect().top, top: document.querySelector(".modal .dialog-body").scrollTop }));
    if (after.top === 0) throw new Error("The body didn't scroll.");
    if (Math.abs(after.title - before.title) > 1 || Math.abs(after.actions - before.actions) > 1) throw new Error(`The header or the footer moved: title ${before.title} -> ${after.title}, buttons ${before.actions} -> ${after.actions}.`);
  },
};

/** Selects the eight anonymous volumes and shop_pgdata, then opens the bulk confirmation. */
const openBulkDelete = [{ expect: { role: "row", name: /shop_pgdata/ } }, { click: SELECT_ALL }, { expect: BAR, text: "9 volumes selected" }, { click: { role: "button", name: "Delete…", within: BAR } }];

const bulkVolumes = (viewport) => ({
  id: `dialogs-bulk-volumes-${viewport.width}`,
  title: `Select eight volumes with 64-character names and press Delete… in a ${viewport.width}x${viewport.height} window: one row each, and the one in use says it stays`,
  route: VOLUMES,
  viewport,
  steps: [
    ...openBulkDelete,
    { expectIpc: { cmd: "volumes_used_by" } },
    { expect: DELETE_8 },
    { expect: { css: ".confirm-item", within: DELETE_8 }, count: 9 },
    // Each 64-character name shows as its first 12 characters, with the whole name in its tooltip.
    { expect: { css: ".confirm-item-name[title]", within: DELETE_8 }, count: 8 },
    { expect: { css: ".confirm-item", hasText: "shop_pgdata", within: DELETE_8 }, text: "In use by shop-db-1, so it stays" },
    { expect: { css: ".confirm-item", nth: "last", within: DELETE_8 }, text: "shop_pgdata" },
    framed(),
    { shot: "confirmation" },
    { click: { role: "button", name: "Delete 8 Volumes" } },
    { expectIpc: { cmd: "object_remove", args: { object: "volume" }, count: 8 } },
    { expectIpc: { cmd: "object_remove", args: { id: "shop_pgdata" }, count: 0 } },
  ],
});

/**
 * Opens the confirmation for 501 volumes and checks it arrives whole: when the dialog reaches the
 * page, every row is already in it. The time from Quayside knowing which volumes stay to the frame
 * that shows them is printed. CI's shared runners are too uneven to hold that to a frame, so it fails
 * only past 2 seconds, where the page behind rendering again lands (docs/testing.md). The press itself
 * isn't counted: the list behind takes its own time to notice focus leaving it.
 */
const timeMany = {
  title: "Press Delete… for 501 volumes: the confirmation arrives with every row, soon after its rows are known",
  timeout: 90_000,
  run: async ({ page }) => {
    await page.evaluate(() => {
      const ipc = window.__TAURI_INTERNALS__;
      const invoke = ipc.invoke;
      ipc.invoke = async (cmd, ...rest) => {
        const answer = await invoke(cmd, ...rest);
        if (cmd === "volumes_used_by") {
          window.__dialogsAnswered = performance.now();
          // The frames drawn from here until the dialog is in the page.
          window.__dialogsFrames = 0;
          const tick = () => {
            if (window.__dialogsRows !== undefined) return;
            window.__dialogsFrames++;
            requestAnimationFrame(tick);
          };
          requestAnimationFrame(tick);
        }
        return answer;
      };
      new MutationObserver((_, observer) => {
        if (!document.querySelector(".modal")) return;
        observer.disconnect();
        window.__dialogsRows = document.querySelectorAll(".modal .confirm-item").length;
        // The frame after the dialog is in the page, once it's drawn.
        requestAnimationFrame(() => setTimeout(() => (window.__dialogsShown = performance.now()), 0));
      }).observe(document.body, { childList: true, subtree: true });
    });
    await page.locator(".selection-bar").getByRole("button", { name: "Delete…" }).click({ timeout: 60_000 });
    await page.waitForFunction(() => window.__dialogsShown, null, { timeout: 60_000 });
    const { ms, rows, frames } = await page.evaluate(() => ({ ms: window.__dialogsShown - window.__dialogsAnswered, rows: window.__dialogsRows, frames: window.__dialogsFrames }));
    console.log(`    The confirmation for ${rows} volumes was on screen ${ms.toFixed(1)} ms after its rows were known, ${frames} frame(s) after.`);
    if (rows !== 501) throw new Error(`The confirmation arrived with ${rows} rows, not 501: it should arrive whole.`);
    if (ms > 2000) throw new Error(`The confirmation took ${ms.toFixed(1)} ms to show after its rows were known; on the bench PC it takes about 230 ms.`);
  },
};

/** Extra routes for e2e/a11y-demo.mjs, in its ROUTES shape: the tall Run dialog and the bulk confirmation. */
export const a11y = [
  {
    id: "dialogs-bulk-volumes",
    route: VOLUMES,
    steps: [{ wait: 600 }, { click: SELECT_ALL }, { wait: 300 }, { click: '.selection-bar button:has-text("Delete")' }, { wait: 600 }],
  },
  {
    id: "dialogs-bulk-images",
    route: "#/images",
    steps: [{ wait: 600 }, { click: SELECT_ALL }, { wait: 300 }, { click: '.selection-bar button:has-text("Remove")' }, { wait: 600 }],
  },
  {
    id: "dialogs-run-tall",
    route: RUN_FROM,
    steps: [
      { click: { role: "button", name: /^Run/ } },
      { wait: 400 },
      { click: { role: "button", name: /^More Options/ } },
      ...["Add Port", "Add Port", "Add Variable", "Add Variable", "Add Variable", "Add Volume", "Add Volume"].map((name) => ({ click: { role: "button", name } })),
      { wait: 300 },
    ],
  },
];

export const flows = [
  bulkVolumes({ width: 960, height: 640 }),
  bulkVolumes({ width: 1920, height: 1080 }),
  {
    id: "dialogs-bulk-volumes-cancel",
    title: "Cancel the bulk confirmation: nothing is deleted and the selection stays",
    route: VOLUMES,
    steps: [...openBulkDelete, { expect: DELETE_8 }, { press: "Escape" }, { expect: DELETE_8, count: 0 }, { expectIpc: { cmd: "object_remove", count: 0 } }, { expect: BAR, text: "9 volumes selected" }],
  },
  {
    id: "dialogs-bulk-volumes-all-in-use",
    title: "Select only a volume in use and press Delete…: no confirmation, a note that it's in use",
    route: VOLUMES,
    steps: [
      { click: 'tr:has-text("shop_pgdata") .checkbox-box' },
      { click: { role: "button", name: "Delete…", within: BAR } },
      { expect: { role: "alertdialog", name: /in use, so it can't be deleted/ } },
      { expect: DELETE_8, count: 0 },
      { expectIpc: { cmd: "object_remove", count: 0 } },
    ],
  },
  {
    id: "dialogs-bulk-many",
    title: "Select 501 volumes and press Delete…: the confirmation lists them all, its body scrolls and its title and buttons stay in view",
    route: MANY,
    viewport: { width: 1280, height: 800 },
    timeout: 120_000,
    steps: [
      // 501 rows: the list shows only the ones in view, so shop_pgdata, the last, isn't in the page yet.
      { expect: { role: "grid", name: "Volumes" }, attr: { "aria-rowcount": "502" }, timeout: 30_000 },
      { click: SELECT_ALL, timeout: 60_000 },
      { expect: BAR, text: "501 volumes selected", timeout: 60_000 },
      timeMany,
      { expect: { role: "alertdialog", name: "Delete 500 volumes?" } },
      framed(),
      scrollBody,
      framed("After scrolling, the title and the buttons are still inside the dialog"),
      { expect: { role: "button", name: "Delete 500 Volumes" } },
      // The body scrolls and holds no control, so it takes focus itself, named after the dialog, and the keyboard can scroll it.
      { expect: { role: "region", name: "Delete 500 volumes?" } },
    ],
  },
  {
    id: "dialogs-run-tall",
    title: "Fill the Run dialog past the window's height at 960x640, scroll it, and reach Run from the keyboard",
    route: RUN_FROM,
    viewport: { width: 960, height: 640 },
    steps: [
      { click: { role: "button", name: /^Run/ } },
      { expect: RUN },
      { click: { role: "button", name: /^More Options/ } },
      ...["Add Port", "Add Port", "Add Port", "Add Variable", "Add Variable", "Add Variable", "Add Volume", "Add Volume", "Add Volume"].map((name) => ({ click: { role: "button", name } })),
      framed(),
      scrollBody,
      framed("After scrolling, the title and the buttons are still inside the dialog"),
      { shot: "scrolled" },
      {
        title: "Tab from the first field to Run Container, which is on screen when it gets focus",
        run: async ({ page }) => {
          await page.getByRole("textbox", { name: "Name", exact: true }).focus();
          for (let i = 0; i < 120; i++) {
            if (await page.evaluate(() => document.activeElement?.textContent?.trim() === "Run Container")) break;
            await page.keyboard.press("Tab");
          }
          const seen = await page.evaluate(() => {
            const el = document.activeElement;
            const r = el.getBoundingClientRect();
            const top = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
            return { name: el.textContent.trim(), onScreen: r.top >= 0 && r.bottom <= innerHeight, uncovered: !!top && el.contains(top) };
          });
          if (seen.name !== "Run Container") throw new Error(`Tab never reached Run Container; focus is on "${seen.name}".`);
          if (!seen.onScreen || !seen.uncovered) throw new Error("Run Container has focus but is off screen or covered.");
        },
      },
      { expect: { role: "button", name: "Run Container" }, state: "focused" },
    ],
  },
  {
    id: "dialogs-bulk-networks",
    title: "Select every network and press Remove…: built-in networks and ones in use stay, each saying why",
    route: NETWORKS,
    steps: [
      { expect: { role: "row", name: /old-blog_default/ } },
      { click: SELECT_ALL },
      { click: { role: "button", name: "Remove…", within: BAR } },
      { expect: REMOVE_2_NETWORKS },
      { expect: { css: ".confirm-item", hasText: "none", within: REMOVE_2_NETWORKS }, text: "Built-in, so it stays" },
      { expect: { css: ".confirm-item", hasText: "shop_backend", within: REMOVE_2_NETWORKS }, text: /In use by .*, so it stays/ },
      framed(),
      { click: { role: "button", name: "Remove 2 Networks" } },
      { expectIpc: { cmd: "object_remove", args: { object: "network" }, count: 2 } },
      { expect: { role: "alertdialog", name: "Removed 2 networks" } },
    ],
  },
  {
    id: "dialogs-bulk-images",
    title: "Select every image and press Remove…: pinned images and images in use stay, each saying why",
    route: "#/images",
    steps: [
      { expect: { role: "row", name: /python/ } },
      { click: SELECT_ALL },
      { click: { role: "button", name: "Remove…", within: BAR } },
      { expect: REMOVE_3_IMAGES },
      { expect: { css: ".confirm-item", hasText: "dashboard:latest", within: REMOVE_3_IMAGES }, text: "Pinned, so it stays" },
      { expect: { css: ".confirm-item", hasText: "shop-api:latest", within: REMOVE_3_IMAGES }, text: "In use by shop-api-1, so it stays" },
      framed(),
      { click: { role: "button", name: "Remove 3 Images" } },
      { expectIpc: { cmd: "object_remove", args: { object: "image" }, count: 3 } },
    ],
  },
  {
    id: "dialogs-bulk-containers",
    title: "Select two containers and press Remove…: a row for each with its image",
    route: "#/containers",
    steps: [
      { click: 'tr:has-text("scratchpad") .checkbox-box' },
      { click: 'tr:has-text("shop-web-1") .checkbox-box' },
      { click: { role: "button", name: "Remove…", within: BAR } },
      { expect: REMOVE_2_CONTAINERS },
      { expect: { css: ".confirm-item", hasText: "shop-web-1", within: REMOVE_2_CONTAINERS }, text: "nginx" },
      framed(),
      { click: { role: "button", name: "Cancel" } },
      { expectIpc: { cmd: "object_remove", count: 0 } },
    ],
  },
];
