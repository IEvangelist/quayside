// The 0.12 retrospective's layout findings (docs/specs/retro-0.12.md, retro-layout): tabs that scroll
// instead of wrapping, toasts that keep clear of Ask Quayside, one Refresh on every list page,
// actions that say why they can't run, filter hints that fit, and a network map that stays readable
// at the smallest window.
const SMALL = { width: 960, height: 640 };
const header = { css: "main .page-header" };
const toast = (text) => ({ css: ".toast", hasText: text });

/** Fails when two boxes overlap by more than a pixel. */
const apart = (a, b, what) => {
  const w = Math.min(a.right, b.right) - Math.max(a.left, b.left);
  const h = Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top);
  if (w > 1 && h > 1) throw new Error(`${what} overlap by ${Math.round(w)}×${Math.round(h)}px`);
};

/** Whether a filter box's placeholder shows whole: its text measured in the field's own font. */
const hintFits = (label) => async ({ page }) => {
  const m = await page.getByRole("searchbox", { name: label }).evaluate((input) => {
    const cs = getComputedStyle(input);
    const ctx = document.createElement("canvas").getContext("2d");
    ctx.font = `${cs.fontStyle} ${cs.fontWeight} ${cs.fontSize} ${cs.fontFamily}`;
    const room = input.getBoundingClientRect().width - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight) - parseFloat(cs.borderLeftWidth) - parseFloat(cs.borderRightWidth);
    return { text: input.placeholder, width: ctx.measureText(input.placeholder).width, room };
  });
  if (m.width > m.room) throw new Error(`"${m.text}" needs ${Math.round(m.width)}px and the field has ${Math.round(m.room)}px`);
};

export const flows = [
  {
    id: "retro-layout-tabs-scroll",
    title: "At the smallest window, an app's tabs stay on one line, and the keyboard reaches the last one",
    route: "#/apps/shop",
    flags: "all",
    viewport: SMALL,
    steps: [
      { expect: { role: "tab", name: /^Graph/ }, state: "selected" },
      {
        title: "Every tab is one line, and the row scrolls sideways with a fade at its end",
        run: async ({ page }) => {
          const m = await page.locator("main [role=tablist]").first().evaluate((list) => {
            const heights = [...list.querySelectorAll("[role=tab]")].map((tab) => Math.round(tab.getBoundingClientRect().height));
            const cs = getComputedStyle(list);
            return { heights, overflow: list.scrollWidth - list.clientWidth, mask: cs.maskImage || cs.webkitMaskImage };
          });
          if (new Set(m.heights).size !== 1) throw new Error(`Tabs are different heights, so some wrap: ${m.heights.join(", ")}`);
          if (m.overflow <= 0) throw new Error("The tabs fit, so this flow no longer shows a row that scrolls");
          if (!/gradient/.test(m.mask)) throw new Error(`The row has no fade: mask is ${m.mask}`);
        },
      },
      { shot: "start" },
      { focus: { role: "tab", name: /^Graph/ } },
      { press: "End" },
      { expect: { role: "tab", name: /^Notes/ }, state: "focused" },
      {
        title: "The last tab scrolled whole into view",
        run: async ({ page }) => {
          const m = await page.locator("main [role=tablist]").first().evaluate((list) => {
            const box = list.getBoundingClientRect();
            const last = [...list.querySelectorAll("[role=tab]")].pop().getBoundingClientRect();
            return { past: last.right - box.right, before: box.left - last.left };
          });
          if (m.past > 1 || m.before > 1) throw new Error(`The last tab is cut off by ${Math.round(Math.max(m.past, m.before))}px`);
        },
      },
      { shot: "end" },
    ],
  },
  {
    id: "retro-layout-toast-beside-ask",
    title: "With Ask Quayside open at the smallest window, a notification sits to its left, clear of the question field and the sidebar",
    route: "#/containers",
    query: { engine: "docker" },
    viewport: SMALL,
    steps: [
      { press: "Control+j" },
      { expect: { role: "complementary", name: "Ask Quayside" } },
      { waitFor: toast("Docker Engine 28.5.2 is available") },
      {
        title: "The toast clears the composer, Send and the sidebar",
        run: async ({ page }) => {
          const box = (selector) => page.locator(selector).first().evaluate((el) => el.getBoundingClientRect().toJSON());
          const shown = await box(".toast");
          apart(shown, await box(".ask-dock"), "The toast and Ask Quayside");
          apart(shown, await box(".ask-dock textarea"), "The toast and the question field");
          apart(shown, await box(".sidebar"), "The toast and the sidebar");
        },
      },
      { shot: "toast-beside-ask" },
    ],
  },
  {
    id: "retro-layout-engine-update-in-use",
    title: "The engine in use says it can be updated, and Open Settings goes to Settings > Engines",
    route: "#/containers",
    query: { engine: "docker" },
    steps: [
      { waitFor: toast("Docker Engine 28.5.2 is available") },
      { click: { role: "button", name: "Open Settings", within: toast("Docker Engine 28.5.2 is available") } },
      { expectUrl: "#/settings?section=engines" },
      { expect: { text: "28.5.2 is available." } },
    ],
  },
  {
    id: "retro-layout-engine-update-elsewhere",
    title: "An update for an engine that isn't in use waits on its tile, without a toast",
    route: "#/engines",
    steps: [
      { expect: { css: ".engine-tile", hasText: "Docker Engine" }, text: "28.5.2 is available." },
      { expect: { role: "button", name: "Update to 28.5.2" } },
      { expect: { role: "button", name: "Release Notes" } },
      // The versions that drew the tile are the ones the toast would come from.
      { expect: toast("is available"), count: 0 },
      { shot: "engines-update" },
    ],
  },
  {
    id: "retro-layout-unavailable-says-why",
    title: "Remove Unused with nothing to remove keeps its place in the tab order and says why",
    route: "#/networks?view=list",
    steps: [
      { expect: { role: "button", name: "Remove Unused", within: header }, attr: { "aria-disabled": "true", disabled: null } },
      { focus: { role: "button", name: "Refresh", exact: true, within: header } },
      { press: "Tab" },
      { expect: { role: "button", name: "Docs for this page", within: header }, state: "focused" },
      { press: "Tab" },
      { expect: { role: "button", name: "Remove Unused", within: header }, state: "focused" },
      { expect: { role: "tooltip" }, text: "No unused networks" },
      { shot: "tooltip" },
      { press: "Enter" },
      { expect: { role: "alertdialog" }, count: 0 },
      { expectIpc: { cmd: "prune", count: 0 } },
    ],
  },
  {
    id: "retro-layout-one-refresh",
    title: "Every list page has the same Refresh in its header, and on Ports it asks each port again",
    route: "#/sandboxes",
    flags: ["local-models"],
    steps: [
      ...["#/sandboxes", "#/storage", "#/move", "#/ports", "#/models", "#/tests", "#/engines"].flatMap((route) => [
        { go: route },
        { expect: { role: "button", name: "Refresh", exact: true, within: header } },
        { expect: { role: "button", name: "Check Again", within: header }, count: 0 },
      ]),
      { go: "#/ports" },
      { waitFor: { text: "Checked at" } },
      { press: "F5" },
      { expectIpc: { cmd: "endpoints_probe", args: { fresh: true } } },
    ],
  },
  {
    id: "retro-layout-network-list-when-narrow",
    title: "At the smallest window, Networks opens on the list, and its map keeps the names readable",
    route: "#/networks",
    viewport: SMALL,
    steps: [
      { expect: { role: "grid", name: "Networks" } },
      { expect: { role: "radio", name: "List" }, state: "checked" },
      { click: { role: "radio", name: "Map" } },
      { expectUrl: /[?&]view=map(&|$)/ },
      { expect: { role: "button", name: "Zoom 85%. Reset to actual size" } },
      { shot: "map" },
    ],
  },
  {
    id: "retro-layout-network-map-when-wide",
    title: "In a wide window, Networks opens on the map",
    route: "#/networks",
    viewport: { width: 1280, height: 800 },
    steps: [{ expect: { role: "toolbar", name: "Network map view" } }, { expect: { role: "grid", name: "Networks" }, count: 0 }],
  },
  {
    id: "retro-layout-move-wraps-names",
    title: "Move wraps a long image name inside its card",
    route: "#/move",
    viewport: SMALL,
    steps: [
      { waitFor: { css: ".move-pick-detail", hasText: "mcr.microsoft.com/aspire/nightly/dashboard:latest" } },
      {
        title: "No name or detail runs past its card",
        run: async ({ page }) => {
          const cut = await page.evaluate(() =>
            [...document.querySelectorAll(".move-pick-name, .move-pick-detail, .move-pick-note")].flatMap((el) => {
              const card = el.closest(".move-list").getBoundingClientRect();
              const range = document.createRange();
              range.selectNodeContents(el);
              const right = Math.max(...[...range.getClientRects()].map((r) => r.right));
              return right > card.right + 0.5 ? [`"${el.textContent.trim()}" runs ${Math.round(right - card.right)}px past its card`] : [];
            }),
          );
          if (cut.length) throw new Error(cut.join("; "));
        },
      },
      { shot: "move" },
    ],
  },
  {
    id: "retro-layout-filter-hints-fit",
    title: "At the smallest window, the filter boxes on Apps and Ports show their whole hint",
    route: "#/apps",
    viewport: SMALL,
    steps: [
      { expect: { role: "searchbox", name: "Filter apps" } },
      { run: hintFits("Filter apps"), title: "The Apps hint fits" },
      { go: "#/ports" },
      { expect: { role: "searchbox", name: "Filter ports" } },
      { run: hintFits("Filter ports"), title: "The Ports hint fits" },
    ],
  },
];

// The map is no longer what Networks opens on at the minimum window, so the audit opens it on purpose,
// and the dock with a toast beside it.
export const a11y = [
  { id: "networks-map", route: "#/networks?view=map" },
  { id: "ask-dock-toast", route: "?engine=docker#/containers", steps: [{ press: "Control+j" }, { wait: 1500 }], probe: ".toast-region" },
];
