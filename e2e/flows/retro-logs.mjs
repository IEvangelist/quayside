// Following a flood (docs/specs/retro-0.12.md, retro-logs): journeys for the flow runner
// (e2e/flows.mjs) and extra routes for the accessibility audit (e2e/a11y-demo.mjs).
//
// The demo caps shop-api-1's follow as the backend caps every follow (demo/fixtures/features/
// retro-logs.ts): `retro-logs-flood` has its health check write 22,345 lines in one tick, so the
// tab gets 5,000 of them, then "Skipped 12,345 lines to keep up" and the newest 5,000.
// `retro-logs-full` fills the tab to its 50,000-line cap, then follows a line a second.

const LOGS = "#/containers/shop-api-1?tab=logs";
const API = { role: "combobox", name: "Query logs for shop-api-1" };
const GAP = { role: "row", name: "Skipped 12,345 lines to keep up" };
const FOOT = { css: ".logs-foot" };

/** Fails unless the Logs tab is scrolled to its newest line. */
const atNewest = {
  run: async ({ page }) => {
    const seen = await page.locator(".logs-scroller").evaluate((el) => {
      const rows = [...el.querySelectorAll(".log-entry")];
      const bottoms = rows.map((r) => parseFloat(/translateY\(([-\d.]+)px\)/.exec(r.style.transform)?.[1] ?? "0") + r.getBoundingClientRect().height);
      return { left: el.scrollHeight - el.scrollTop - el.clientHeight, scrollHeight: el.scrollHeight, scrollTop: el.scrollTop, clientHeight: el.clientHeight, list: el.querySelector(".log-rows")?.style.height, rows: rows.length, lowest: Math.max(...bottoms) };
    });
    if (seen.left > 2) throw new Error(`The log is ${Math.round(seen.left)} px from its newest line: ${JSON.stringify(seen)}.`);
  },
  title: "The log shows its newest line",
};

export const flows = [
  {
    id: "retro-logs-skipped",
    title: "A container floods its log: the tab says how many lines it skipped to keep up, and a query keeps the gap in view",
    route: LOGS,
    scenario: "retro-logs-flood",
    steps: [
      { waitFor: { css: ".log-entry" } },
      { expect: FOOT, text: /^[\d,]+ lines · 12,345 skipped to keep up/, timeout: 15_000 },
      { expect: { text: "Following" } },
      atNewest,
      // The health checks are the noise; hiding them brings the gap down to the lines around it.
      { fill: API, value: "-health" },
      { expect: GAP, timeout: 10_000 },
      { expect: { css: ".log-entry", hasText: "/health" }, count: 0 },
      { expect: FOOT, text: /^[\d,]+ of [\d,]+ lines · queried in .* · 12,345 skipped to keep up/ },
      { shot: "skipped" },
      { axe: { include: ".logs" } },
      // A gap is a row of its own: the arrow keys land on it, and it doesn't open.
      { focus: GAP },
      { press: "Enter" },
      { expect: GAP, attr: { "aria-expanded": null } },
      { press: "ArrowUp" },
      { expect: { css: ".log-entry:focus" }, count: 1 },
      { click: { role: "button", name: "Clear query" } },
      { expect: { css: ".log-entry", hasText: "/health" }, count: { min: 1 } },
    ],
  },
  {
    id: "retro-logs-skipped-levels",
    title: "The gap shows whatever levels are picked, since the lines it stands for could have been any",
    route: LOGS,
    scenario: "retro-logs-flood",
    steps: [
      { expect: FOOT, text: /12,345 skipped to keep up/, timeout: 15_000 },
      { click: { role: "button", name: /^Warnings/ } },
      { expect: { css: ".log-entry[data-level=info]" }, count: 0 },
      { expect: GAP },
      { expect: { css: ".log-entry[data-level=warnings]" }, count: { min: 1 } },
    ],
  },
  {
    id: "retro-logs-at-cap",
    title: "A tab at its 50,000-line cap keeps following, dropping the oldest line for each new one",
    route: LOGS,
    scenario: "retro-logs-full",
    timeout: 90_000,
    steps: [
      { waitFor: { css: ".log-entry" } },
      { expect: FOOT, text: /^50,\d{3} lines · [\d,]+ earlier trimmed/, timeout: 30_000 },
      { expect: { text: "Following" } },
      atNewest,
      { expect: { css: ".log-entry", hasText: /GET \/health|POST|GET|slow query/ }, count: { min: 10 } },
      { shot: "at-cap" },
      // Scrolling up with the wheel pauses following; Jump to Latest picks it up again at the newest line.
      { hover: ".logs-scroller" },
      { run: ({ page }) => page.mouse.wheel(0, -4_000), title: "Scroll up with the mouse wheel" },
      { expect: { text: "Paused while you scroll" } },
      {
        title: "The rows being read stay put while older lines leave the top",
        run: async ({ page }) => {
          const rowAtTop = () =>
            page.locator(".logs-scroller").evaluate((el) => {
              const box = el.getBoundingClientRect();
              return document.elementFromPoint(box.left + 60, box.top + 30)?.closest(".log-entry")?.getAttribute("data-id");
            });
          const before = await rowAtTop();
          await page.waitForTimeout(3_000);
          const after = await rowAtTop();
          if (!before || before !== after) throw new Error(`The row at the top changed from ${before} to ${after}.`);
        },
      },
      { click: { role: "button", name: "Jump to Latest" } },
      { expect: { text: "Following" } },
      { wait: 2_500 },
      atNewest,
    ],
  },
  {
    id: "retro-logs-follow-small",
    title: "In the smallest window, following keeps the newest line in view as lines arrive",
    route: LOGS,
    viewport: { width: 960, height: 640 },
    steps: [
      { waitFor: { css: ".log-entry" } },
      { wait: 3_000 },
      atNewest,
      { shot: "small" },
    ],
  },
];

export const a11y = [
  { id: "logs-skipped", route: `?scenario=retro-logs-flood${LOGS}&q=-health`, steps: [{ wait: 2_500 }] },
  { id: "logs-at-cap", route: `?scenario=retro-logs-full${LOGS}`, steps: [{ wait: 3_500 }] },
];
