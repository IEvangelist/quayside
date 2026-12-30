// The final docs pass (docs/specs/w5-docs-polish.md). The docs site turns a chain of bold UI names,
// such as **Settings** > **Labs**, into a quayside://open link when the chain is a key in
// website/src/app-links.mjs. These flows hand the window each of those links the way the backend
// does, a quayside://link event and then link_take (demo/fixtures/features/w5-docs-polish.ts), and
// check that it opens the page, tab or Settings section the docs name, and that it refuses a link
// to anything else. The last ones check that the README's screenshots still show what the
// README's descriptions of them say.
import { APP_LINKS } from "../../website/src/app-links.mjs";

const routes = [...new Set(Object.values(APP_LINKS))];
const sectionOf = (route) => /^\/settings\?section=([a-z0-9-]+)$/.exec(route)?.[1];
const podman = (route) => route.startsWith("/pods");

/** Hands the window a docs link, as clicking it on the site does once Quayside is running. */
const open = (route) => [
  { run: ({ page }) => page.evaluate((r) => (window.__quaysideDocsLink = r), route), title: `Click quayside://open${route} in the docs` },
  { emit: "quayside://link" },
  { expectIpc: { cmd: "link_take" } },
];

/** Settings scrolled its pane to the section and marked it current in its list: the section, or a one-section group. */
const onSection = (id) => ({
  run: async ({ page }) => {
    const opened = await page
      .waitForFunction(
        (id) => {
          const top = document.getElementById(`settings-${id}`)?.getBoundingClientRect().top ?? -1;
          const title = document.getElementById(`settings-${id}-title`)?.textContent?.trim();
          const current = (document.querySelector('.settings-nav [aria-current="location"]') ?? document.querySelector('.settings-nav .settings-group:not(:has(.settings-subnav)) [aria-current="page"]'))?.textContent?.trim();
          // The last section of a short group can't reach the top half; the pane is scrolled to its end instead.
          const pane = document.getElementById("main");
          const atEnd = !!pane && pane.scrollTop + pane.clientHeight >= pane.scrollHeight - 2;
          return !!title && current === title && top >= 0 && (top < window.innerHeight / 2 || atEnd);
        },
        id,
        { timeout: 5000, polling: 100 },
      )
      .then(
        () => true,
        () => false,
      );
    if (opened) return;
    const seen = await page.evaluate((id) => ({ found: !!document.getElementById(`settings-${id}`), current: (document.querySelector('.settings-nav [aria-current="location"]') ?? document.querySelector('.settings-nav .settings-group:not(:has(.settings-subnav)) [aria-current="page"]'))?.textContent?.trim() }), id);
    throw new Error(`Settings didn't open on ${id}: ${seen.found ? `the current section is ${seen.current ?? "none"}` : `there's no #settings-${id}`}`);
  },
  title: `Settings opens on ${id}`,
});

const settingsLinks = routes.filter(sectionOf);
const pageLinks = routes.filter((r) => !sectionOf(r) && !podman(r));
const podmanLinks = routes.filter(podman);

export const flows = [
  {
    id: "docs-links-settings",
    title: "Open every Settings section the docs link to",
    route: "#/containers",
    flags: "all",
    timeout: 120_000,
    steps: settingsLinks.flatMap((route) => [...open(route), { expectUrl: `#${route}` }, onSection(sectionOf(route))]),
  },
  {
    id: "docs-links-pages",
    title: "Open every page and tab the docs link to",
    route: "#/containers",
    flags: "all",
    timeout: 90_000,
    steps: pageLinks.flatMap((route) => [...open(route), { expectUrl: `#${route}` }, { expect: { css: ".page h1" } }]),
  },
  {
    id: "docs-links-podman",
    title: "Open the Podman tabs the docs link to",
    route: "#/containers",
    query: { engine: "podman" },
    steps: [
      ...open("/pods?tab=secrets"),
      { expectUrl: "#/pods?tab=secrets" },
      { expect: { role: "tab", name: "Secrets" }, state: "selected" },
      ...open("/pods?tab=units"),
      { expectUrl: "#/pods?tab=units" },
      { expect: { role: "tab", name: "systemd Units" }, state: "selected" },
    ],
  },
  {
    id: "docs-links-refused",
    title: "Ignore a link to anything the docs can't open, and a link event with nothing in it",
    route: "#/images",
    steps: [
      ...open("/settings?section=../../etc"),
      { wait: 300 },
      { expectUrl: "#/images" },
      ...open("/apps/shop?tab=graph"),
      { wait: 300 },
      { expectUrl: "#/images" },
      ...open("javascript:alert(1)"),
      { wait: 300 },
      { expectUrl: "#/images" },
      { emit: "quayside://link" },
      { expectIpc: { cmd: "link_take" } },
      { wait: 300 },
      { expectUrl: "#/images" },
      { expect: { css: ".page h1", text: "Images" } },
    ],
  },
  {
    id: "readme-engines",
    title: "The README's Engines picture: five engines, two of them remote",
    route: "#/engines",
    scenario: "w2-remote-engines-added",
    steps: [
      { expect: { text: "4 of 5 engines running" } },
      { expect: { text: /^remote$/i }, count: 2 },
      { expect: { role: "button", name: "Use Docker Engine" } },
      { expect: { role: "button", name: /^Move Here/ }, count: { min: 3 } },
    ],
  },
  {
    id: "readme-sandbox",
    title: "The README's sandbox picture: a Claude Code sandbox's flight recorder",
    route: "#/sandboxes/c1a0de5b",
    scenario: "w3-sandboxes-v2",
    steps: [
      { expect: { role: "tab", name: "Flight Recorder" }, state: "selected" },
      { expect: { text: "3 commands (1 failed)" } },
      { expect: { text: "45 requests, 4 refused" } },
      { expect: { text: "34 file changes" } },
    ],
  },
  {
    id: "readme-updates",
    title: "The README's Updates picture: what the newer postgres:17-alpine changes",
    route: "#/images/postgres%3A17-alpine?tab=updates&expand=1",
    scenario: "w1-image-updates-trust",
    steps: [
      { expect: { text: "Update available" } },
      { expect: { text: "41.3 MB" } },
      { expect: { text: "6 changed" } },
      { expect: { text: "Not signed" } },
    ],
  },
  {
    id: "readme-labs",
    title: "The README's Labs picture: every Labs feature off, each with its switch",
    route: "#/settings?section=labs",
    steps: [
      { expect: { css: '#settings-labs input[role="switch"]' }, count: 15, state: "attached" },
      { expect: { css: '#settings-labs input[role="switch"]:checked' }, count: 0 },
      { expect: { text: "Change timeline", exact: true } },
    ],
  },
];
