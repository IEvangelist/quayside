// A Settings page that opens fast and keeps your place (docs/specs/retro-0.12.md#retro-settings):
// journeys for the flow runner (e2e/flows.mjs) and an extra route for the accessibility audit
// (e2e/a11y-demo.mjs).
//
// At 960x640 the side list can't show every group expanded at once, so it scrolls itself to keep the
// current group and section in view. Sections that wait for a Labs flag that's off are neither on the
// page nor in the list, and a link to one opens Labs at the flag.

const nav = { role: "navigation", name: "Settings sections" };
const inList = (name) => ({ role: "button", name, exact: true, within: nav });
const expand = (group) => ({ click: { role: "button", name: `Expand ${group}`, within: nav } });
const search = { role: "searchbox", name: "Search settings" };
const GROUPS = ["about", "general", "appearance", "engines", "images", "networking", "developer", "organization", "labs"];

/** Fails unless the side list marks `name`, a section or a group without a list of its own, and shows it inside its own box and the window. */
const listShows = (name) => ({
  run: async ({ page }) => {
    const shown = await page
      .waitForFunction(
        (name) => {
          const list = document.querySelector(".settings-nav");
          const current = list?.querySelector(".settings-subnav [aria-current]") ?? list?.querySelector("[aria-current]");
          if (!list || current?.textContent?.trim() !== name) return false;
          const box = list.getBoundingClientRect();
          const at = current.getBoundingClientRect();
          return at.top >= box.top - 1 && at.bottom <= box.bottom + 1 && at.top >= 0 && at.bottom <= innerHeight;
        },
        name,
        { timeout: 5_000, polling: 100 },
      )
      .then(
        () => true,
        () => false,
      );
    if (shown) return;
    const seen = await page.evaluate(() => {
      const list = document.querySelector(".settings-nav");
      const current = list?.querySelector(".settings-subnav [aria-current]") ?? list?.querySelector("[aria-current]");
      const box = list?.getBoundingClientRect();
      const at = current?.getBoundingClientRect();
      return `it marks ${current?.textContent?.trim() ?? "nothing"} at ${Math.round(at?.top ?? -1)} to ${Math.round(at?.bottom ?? -1)}px and shows ${Math.round(box?.top ?? -1)} to ${Math.round(box?.bottom ?? -1)}px, scrolled ${Math.round(list?.scrollTop ?? 0)} of ${list?.scrollHeight ?? 0}px`;
    });
    throw new Error(`The side list doesn't show ${name}: ${seen}.`);
  },
  title: `The side list marks ${name} and shows it`,
});

/** Fails unless the side list is taller than its box, so keeping a place in it means scrolling it. */
const listOverflows = {
  run: async ({ page }) => {
    const [height, room] = await page.evaluate(() => {
      const list = document.querySelector(".settings-nav");
      return [list.scrollHeight, list.clientHeight];
    });
    if (height <= room) throw new Error(`The side list fits (${height}px in ${room}px), so there's no place to lose.`);
  },
  title: "The side list is taller than its box",
};

/**
 * Each group's page, timed from a switch of the route to its heading on a second visit, as the
 * retrospective measured it on the production build (docs/retrospectives/0.12.md, W5). Hosted runners
 * are too uneven to hold the 120 ms budget, so this prints the faster of two timed visits to each group
 * and fails only past a second: a stall of the machine slows one visit, a slow page slows both.
 */
const groupsOpen = {
  run: async ({ page }) => {
    const visit = async (group) => {
      await page.evaluate(() => (location.hash = "#/ports"));
      await page.waitForFunction(() => document.querySelector("main h1")?.textContent?.trim() === "Ports", null, { timeout: 10_000 });
      await page.waitForTimeout(300);
      await page.evaluate(() => document.querySelectorAll("main h1").forEach((h) => h.setAttribute("data-stale", "")));
      const started = Date.now();
      await page.evaluate((group) => (location.hash = `#/settings?group=${group}`), group);
      await page.waitForFunction(() => !!document.querySelector("main h1:not([data-stale])"), null, { timeout: 10_000, polling: 16 });
      return Date.now() - started;
    };
    for (const group of GROUPS) await visit(group);
    const times = [];
    for (const group of GROUPS) times.push([group, Math.min(await visit(group), await visit(group))]);
    console.log(`    Settings groups, heading on a second visit: ${times.map(([g, ms]) => `${g} ${ms} ms`).join(", ")}`);
    const slow = times.filter(([, ms]) => ms > 1_000);
    if (slow.length) throw new Error(`Settings took more than a second to show its heading on ${slow.map(([g, ms]) => `${g} (${ms} ms)`).join(", ")}.`);
  },
  title: "Each Settings group shows its heading quickly on a second visit",
};

export const flows = [
  {
    id: "settings-side-list-follows",
    title: "Move around Settings in the smallest window, and the side list keeps the current group and section in view",
    route: "#/settings?group=general",
    viewport: { width: 960, height: 640 },
    steps: [
      { expect: inList("Startup") },
      expand("Engines"),
      expand("Images and storage"),
      expand("Networking"),
      expand("Developer tools"),
      listOverflows,
      { go: "#/settings?section=labs" },
      listShows("Labs"),
      { shot: "labs" },
      { go: "#/settings?section=logs" },
      listShows("Logs"),
      { go: "#/settings?section=about" },
      listShows("About"),
      // Scrolling to the end of a long group marks its last section, and the list follows it down.
      { go: "#/settings?group=developer" },
      { run: ({ page }) => page.mouse.move(640, 400).then(() => page.mouse.wheel(0, 20_000)), title: "Scroll to the end of Developer tools" },
      listShows("AI and Agents"),
      { shot: "developer-end" },
      { click: inList("Test sessions") },
      listShows("Test sessions"),
    ],
  },
  {
    id: "settings-labs-sections-hidden",
    title: "With their Labs flags off, Settings leaves out the sections that wait for them, and a search or a link finds the flag in Labs",
    route: "#/settings?group=engines",
    steps: [
      { waitFor: "#settings-engines" },
      expand("Networking"),
      expand("Developer tools"),
      ...["Windows containers", "Resource saver", "Linux machines", "Local domains", "Alert rules"].map((name) => ({ expect: inList(name), count: 0 })),
      ...["Remote engines", "Docker API", "Logs"].map((name) => ({ expect: inList(name) })),
      ...["windows-containers", "resource-saver", "machines"].map((id) => ({ expect: { css: `#settings-${id}` }, count: 0 })),
      { shot: "engines" },
      { type: "linux machines", into: search },
      { expect: { css: "#labs-flag-linux-machines" } },
      { expect: { css: "#settings-machines" }, count: 0 },
      { fill: search, value: "" },
      { go: "#/settings?section=machines" },
      { expectUrl: "#/settings?section=labs&flag=linux-machines" },
      { expect: inList("Labs"), attr: { "aria-current": "page" } },
      { expect: { css: "#labs-flag-linux-machines .labs-switch" } },
    ],
  },
  {
    id: "settings-labs-section-appears",
    title: "Turn on Linux machines in Labs, and its section joins Engines in the side list and on the page",
    route: "#/settings?section=labs&flag=linux-machines",
    steps: [
      { click: { css: "#labs-flag-linux-machines .labs-switch" } },
      { expect: { role: "group", name: "Turn on Linux machines?" } },
      { click: { role: "button", name: "Turn On", exact: true } },
      { expectIpc: { cmd: "features_set", args: { id: "linux-machines", on: true } } },
      expand("Engines"),
      { click: inList("Linux machines") },
      { expectUrl: "#/settings?section=machines" },
      { expect: { css: "#settings-machines" } },
      listShows("Linux machines"),
    ],
  },
  {
    id: "settings-every-flag-on",
    title: "With every Labs flag on, each section that waits for one is in the side list",
    route: "#/settings?group=engines",
    flags: "all",
    steps: [
      { waitFor: "#settings-engines" },
      expand("Networking"),
      expand("Developer tools"),
      ...["Windows containers", "Resource saver", "Linux machines", "Local domains", "Alert rules"].map((name) => ({ expect: inList(name) })),
    ],
  },
  {
    id: "settings-groups-open",
    title: "Open each Settings group a second time, and each shows its heading at once",
    route: "#/settings",
    timeout: 120_000,
    steps: [{ ...groupsOpen, timeout: 100_000 }],
  },
];

/** Extra routes for e2e/a11y-demo.mjs. `--only settings-side-list` runs it. */
const chevron = (group) => ({ click: `.settings-group-row:has([data-group="${group}"]) [aria-expanded]` });
export const a11y = [
  {
    id: "settings-side-list",
    route: "#/settings?section=logs",
    steps: [chevron("engines"), chevron("images"), chevron("networking"), { wait: 600 }],
  },
];
