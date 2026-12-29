// Every engine at once (docs/specs/w3-engine-overview.md): journeys for the flow runner
// (e2e/flows.mjs) and extra routes for the accessibility audit (e2e/a11y-demo.mjs).
//
// Fixtures are in demo/fixtures/features/w3-engine-overview.ts. The demo PC runs WSL Containers (in
// use) with Docker Engine ready beside it and Podman's machine stopped. Docker Engine runs the
// storefront app, the Aspire dashboard and a stopped pgAdmin; its storefront-worker-1 stopped with
// exit code 137 four minutes ago. With ?scenario=w2-remote-engines-added, build-box (Docker Engine)
// and gpu-lab (Podman) are on other computers.

const PAGE = "#/engines";
const tile = (name) => ({ css: `.engine-tile:has(.engine-tile-name > .truncate:text-is("${name}"))` });
const inTile = (name, target) => ({ ...target, within: tile(name) });
const results = (name) => ({ role: "region", name });
const search = { role: "searchbox", name: "Find on every engine" };
const switcher = { role: "button", name: /Change engine$/ };

/** Drags `what` from its row on `from`'s tile over the tile of the engine in use, without letting go. */
const dragOver = (from, what) => ({
  title: `Drag ${what} from ${from} onto the engine in use`,
  run: async ({ page }) => {
    const grip = page.locator(`.engine-tile:has(.engine-tile-name > .truncate:text-is("${from}")) .engine-cargo-row:has-text("${what}") .engine-cargo-grip`);
    const a = await grip.boundingBox();
    const b = await page.locator(".engine-tile[data-in-use]").boundingBox();
    if (!a || !b) throw new Error(`No grip for ${what}, or no engine in use, on the page.`);
    await page.mouse.move(a.x + a.width / 2, a.y + a.height / 2);
    await page.mouse.down();
    await page.mouse.move(a.x + 24, a.y + 12, { steps: 3 });
    await page.mouse.move(b.x + b.width / 2, b.y + b.height / 2, { steps: 8 });
  },
});

/** Extra routes for e2e/a11y-demo.mjs. `--only engines-overview` runs them all. */
export const a11y = [
  { id: "engines-overview", route: PAGE, steps: [{ wait: 1500 }], probe: ".engine-tiles" },
  { id: "engines-overview-search", route: `${PAGE}?q=postgres`, steps: [{ wait: 1500 }], probe: ".engines-results" },
  { id: "engines-overview-remote", route: `?scenario=w2-remote-engines-added${PAGE}`, steps: [{ wait: 2500 }], probe: ".engine-tiles" },
  { id: "engines-overview-failing", route: `?scenario=w3-engine-overview-failing${PAGE}`, steps: [{ wait: 1500 }], probe: ".engine-tiles" },
  { id: "engines-overview-windows", route: `?scenario=w3-windows-containers-ready&flags=windows-containers${PAGE}`, steps: [{ wait: 1500 }], probe: ".engine-tiles" },
  {
    id: "engines-overview-forwards",
    route: `?scenario=w3-engine-overview-forwards${PAGE}`,
    // From the keyboard and by place, so no hover tooltip stays up and the pseudo-locale's words still match.
    steps: [{ wait: 1500 }, { focus: '.engine-tile:has(.engine-tile-name > .truncate:text-is("build-box")) .engine-tile-foot .btn' }, { press: "Enter" }, { wait: 2000 }],
    probe: ".engine-forwards",
  },
];

export const flows = [
  {
    id: "overview-tiles",
    title: "See every engine at once: what each runs, how busy it is and what changed last, reading only the running ones every 10 seconds",
    route: PAGE,
    timeout: 60_000,
    steps: [
      { expect: { role: "heading", name: "Engines", exact: true } },
      { expect: { css: ".page-meta" }, text: "2 of 3 engines running" },
      { expect: inTile("WSL Containers", { text: "In use", exact: true }) },
      { expect: inTile("WSL Containers", { text: /^This computer · / }) },
      { expect: inTile("Docker Engine", { role: "button", name: "Use Docker Engine" }) },
      { expect: inTile("Docker Engine", { text: "5 of 7 running" }) },
      { expect: inTile("Docker Engine", { text: "storefront-worker-1 stopped with exit code 137" }) },
      { expect: inTile("Docker Engine", { role: "list", name: "Apps and containers on Docker Engine" }) },
      { expect: inTile("Podman", { text: /The podman-machine-default machine is stopped/ }) },
      { expect: inTile("Podman", { role: "button", name: "Start" }) },
      // Apple's engine runs on a Mac only, so it's listed apart, with why.
      { expect: { role: "region", name: "Not on this computer" }, text: /Apple Containers/ },
      { expectIpc: { cmd: "overview_glance", args: { engine: "wslc" }, count: 1 } },
      { expectIpc: { cmd: "overview_glance", args: { engine: "docker" }, count: 1 } },
      { expectIpc: { cmd: "overview_glance", args: { engine: "podman" }, count: 0 } },
      { expectIpc: { cmd: "engine_prepare", count: 0 } },
      { shot: "tiles" },
      // The disk is measured in the background after the first glance, and the next glance has it.
      { expect: inTile("Docker Engine", { text: "Measuring…" }) },
      { expect: inTile("Docker Engine", { text: "23.8 GB" }), timeout: 15_000 },
      { expectIpc: { cmd: "overview_glance", args: { engine: "docker" }, count: 2 } },
      { expect: inTile("Docker Engine", { role: "img", name: /^CPU on Docker Engine: .+ at first, .+ now, highest / }) },
      { expect: inTile("Docker Engine", { role: "img", name: /^Memory on Docker Engine: / }) },
      { expect: { css: ".engines-foot" }, text: /reads each running engine every 10 seconds while this page is open, and starts none\. The slowest read took \d+ ms\./ },
      { shot: "trends" },
      { axe: { include: ".engines-page" } },
    ],
  },
  {
    id: "overview-move-here",
    title: "Move an app from another engine to the one in use from its tile, and Move opens with it ticked and its verdict",
    route: PAGE,
    steps: [
      // The engine in use has nothing to move to itself: its rows open instead.
      { expect: inTile("WSL Containers", { role: "button", name: /^Move Here/ }), count: 0 },
      { expect: inTile("WSL Containers", { role: "link", name: /^Open / }), count: { min: 1 } },
      { click: inTile("Docker Engine", { role: "button", name: "Move Here: storefront" }) },
      { expectUrl: "#/move?from=docker&to=wslc&app=storefront" },
      { expect: { role: "radio", name: "Docker Engine", within: { role: "radiogroup", name: "Move from" } }, state: "checked" },
      { expect: { role: "radio", name: "WSL Containers", within: { role: "radiogroup", name: "Move to" } }, state: "checked" },
      { expect: { role: "checkbox", name: /storefront/ }, state: "checked" },
      { expect: { role: "checkbox", name: /storefront.*Ready on WSL Containers/ } },
      { expect: { role: "checkbox", name: /aspire-dashboard/ }, state: "unchecked" },
      { expectIpc: { cmd: "move_run", count: 0 } },
      { shot: "move" },
    ],
  },
  {
    id: "overview-drag",
    title: "Drag a container onto the engine in use, and Move opens with it ticked; Esc puts a drag back",
    route: PAGE,
    steps: [
      { waitFor: inTile("Docker Engine", { role: "button", name: "Move Here: aspire-dashboard" }) },
      dragOver("Docker Engine", "pgadmin"),
      { expect: { css: ".engine-tile[data-over]" }, text: "Drop to move pgadmin to WSL Containers" },
      { press: "Escape" },
      { expect: { css: ".engine-tile[data-dropping]" }, count: 0 },
      { run: async ({ page }) => page.mouse.up(), title: "Let go after Esc" },
      { expectUrl: PAGE },
      dragOver("Docker Engine", "aspire-dashboard"),
      { expect: { css: ".engine-tile[data-over]" }, text: "Drop to move aspire-dashboard to WSL Containers" },
      { expect: { css: ".engine-drag-ghost" }, text: "aspire-dashboard" },
      { shot: "dragging" },
      { run: async ({ page }) => page.mouse.up(), title: "Drop it" },
      { expectUrl: "#/move?from=docker&to=wslc&container=aspire-dashboard" },
      { expect: { role: "checkbox", name: /aspire-dashboard/ }, state: "checked" },
    ],
  },
  {
    id: "overview-search",
    title: "Find an image on every running engine: it says which engines have it, and which engines it didn't search and why",
    route: PAGE,
    steps: [
      { type: "postgres", into: search },
      { expectUrl: `${PAGE}?q=postgres` },
      { expect: results("Images"), text: /postgres:17-alpine is on WSL Containers and Docker Engine/ },
      { expect: { css: ".engine-tiles" }, count: 0 },
      { expect: { role: "region", name: "Containers" }, text: /storefront-db-1/ },
      { expect: { role: "region", name: "Not searched" }, text: /Podman.*The podman-machine-default machine is stopped\. Quayside doesn't start an engine to search it\./ },
      { expectIpc: { cmd: "overview_images", args: { engine: "wslc" } } },
      { expectIpc: { cmd: "overview_images", args: { engine: "docker" } } },
      { expectIpc: { cmd: "overview_images", args: { engine: "podman" }, count: 0 } },
      { expectIpc: { cmd: "engine_prepare", count: 0 } },
      { shot: "search" },
      // The image is here already, so it opens; the container on Docker Engine moves.
      { expect: { role: "link", name: "Open postgres:17-alpine", within: results("Images") } },
      { expect: { role: "button", name: "Move Here: storefront", within: results("Containers") } },
      { type: "no-such-thing", into: search },
      { expect: { text: /No containers or images match/ } },
      { click: { role: "button", name: "Clear Search" } },
      { expectUrl: PAGE },
      { expect: tile("Docker Engine") },
    ],
  },
  {
    id: "overview-palette",
    title: "Find something on every engine from the command palette",
    route: "#/containers",
    steps: [
      { press: "Control+k" },
      { type: "pgadmin", into: { placeholder: "Type a command or container name…" } },
      { click: { role: "menuitem", name: "Find on Every Engine: pgadmin" } },
      { expectUrl: `${PAGE}?q=pgadmin` },
      { expect: results("Images"), text: /dpage\/pgadmin4:9\.10 is on Docker Engine/ },
      { expect: { role: "button", name: "Move Here: dpage/pgadmin4:9.10", within: results("Images") } },
      { expect: { role: "button", name: "Move Here: pgadmin", within: results("Containers") } },
    ],
  },
  {
    id: "overview-switch",
    title: "Switch engines from a tile, the way the engine switcher does, and open the page from the switcher",
    route: "#/containers",
    steps: [
      { click: switcher },
      { click: { role: "button", name: "All Engines" } },
      { expectUrl: PAGE },
      { expect: { role: "dialog" }, count: 0 },
      { click: inTile("Docker Engine", { role: "button", name: "Use Docker Engine" }) },
      { expectIpc: { cmd: "engine_select", args: { kind: "docker" } } },
      { expect: inTile("Docker Engine", { text: "In use", exact: true }) },
      { expect: inTile("WSL Containers", { role: "button", name: "Use WSL Containers" }) },
      { expect: switcher, attr: { "aria-label": /^Engine Docker Engine/ } },
      // What's on WSL Containers now moves to Docker Engine.
      { expect: inTile("WSL Containers", { role: "button", name: /^Move Here: / }), count: { min: 1 } },
    ],
  },
  {
    id: "overview-start",
    title: "Start a stopped engine from its tile, and the page reads it once it runs",
    route: PAGE,
    timeout: 60_000,
    steps: [
      { click: inTile("Podman", { role: "button", name: "Start" }) },
      { expectIpc: { cmd: "engine_prepare", args: { kind: "podman" } } },
      { expectIpc: { cmd: "overview_glance", args: { engine: "podman" } }, timeout: 20_000 },
      { expect: inTile("Podman", { text: "inventory" }), timeout: 10_000 },
      { expect: { css: ".page-meta" }, text: "3 of 3 engines running" },
    ],
  },
  {
    id: "overview-away",
    title: "Leaving the page stops its reads",
    route: PAGE,
    timeout: 60_000,
    steps: [
      { expectIpc: { cmd: "overview_glance", args: { engine: "docker" } } },
      {
        title: "Leave the page, and wait past when its next read would come",
        timeout: 15_000,
        run: async ({ page }) => {
          await page.evaluate(() => (location.hash = "#/containers"));
          await page.waitForTimeout(10_500);
        },
      },
      { expect: { role: "heading", name: "Containers", exact: true } },
      { expectIpc: { cmd: "overview_glance", count: 0 } },
      { expectIpc: { cmd: "overview_images", count: 0 } },
    ],
  },
  {
    id: "overview-remote",
    title: "Remote engines get tiles of their own, read through their connections, and a search names them",
    route: PAGE,
    scenario: "w2-remote-engines-added",
    timeout: 60_000,
    steps: [
      { expect: inTile("build-box", { text: "Remote" }) },
      { expect: inTile("build-box", { text: /^dev@build-box · Docker Engine/ }) },
      { expectIpc: { cmd: "overview_glance", args: { remote: "3f9a0c1e" } }, timeout: 10_000 },
      { expectIpc: { cmd: "overview_glance", args: { remote: "b71d24a0" } }, timeout: 10_000 },
      { expect: inTile("build-box", { text: "4 of 5 running" }), timeout: 10_000 },
      { expect: inTile("gpu-lab", { text: "ollama" }) },
      { expect: inTile("build-box", { role: "button", name: "Use build-box" }) },
      // Move reaches engines on this computer, so a remote engine's rows don't offer it.
      { expect: inTile("build-box", { role: "button", name: /^Move Here/ }), count: 0 },
      { expect: inTile("build-box", { text: "Move works between engines on this computer, so what's on build-box stays there." }) },
      { expect: { css: ".page-meta" }, text: "4 of 5 engines running" },
      { shot: "remote" },
      { type: "postgres", into: search },
      { expect: results("Images"), text: /postgres:17-alpine is on WSL Containers, Docker Engine,? and build-box/ },
      { expect: { role: "region", name: "Containers" }, text: /ci-db-1/ },
      { expectIpc: { cmd: "overview_images", args: { remote: "3f9a0c1e" } } },
      { shot: "remote-search" },
    ],
  },
  {
    id: "overview-windows",
    title: "Windows Containers gets a tile like any engine, which says plainly that it runs Windows images only",
    route: PAGE,
    scenario: "w3-windows-containers-ready",
    flags: ["windows-containers"],
    steps: [
      { expect: inTile("Windows Containers", { text: "Runs Windows images only. Linux images need one of your other engines." }) },
      { expectIpc: { cmd: "overview_glance", args: { engine: "windows" } } },
      { expect: inTile("Windows Containers", { text: /orders/ }) },
      // Its Windows apps can't move to a Linux engine, so it offers no Move Here.
      { expect: inTile("Windows Containers", { role: "button", name: /^Move Here/ }), count: 0 },
      { expect: inTile("Windows Containers", { role: "button", name: "Use Windows Containers" }) },
      { shot: "windows" },
      { type: "nanoserver", into: search },
      { expect: results("Images"), text: /mcr\.microsoft\.com\/windows\/nanoserver:ltsc2025 is on Windows Containers/ },
      // A Windows image doesn't run on WSL Containers, so there's nothing to pull here either.
      { expect: { role: "button", name: /^(Pull|Move) Here/, within: results("Images") }, count: 0 },
    ],
  },
  {
    id: "overview-failing",
    title: "An engine that stops answering says why on its tile, with Try Again, and a search leaves it out and says so",
    route: PAGE,
    scenario: "w3-engine-overview-failing",
    steps: [
      { expect: inTile("Docker Engine", { text: /Cannot connect to the Docker daemon/ }) },
      { expect: inTile("WSL Containers", { text: /running/ }) },
      { shot: "failing" },
      { click: inTile("Docker Engine", { role: "button", name: "Try Again" }) },
      { expectIpc: { cmd: "overview_glance", args: { engine: "docker" }, count: 1 } },
      { type: "postgres", into: search },
      { expect: { role: "region", name: "Not searched" }, text: /Docker Engine.*Didn't answer: Cannot connect to the Docker daemon/ },
      { expect: results("Images"), text: /postgres:17-alpine is on WSL Containers/ },
    ],
  },
  {
    id: "overview-stopped-distro",
    title: "A Docker Engine whose WSL distro stopped says so, and nothing starts it",
    route: PAGE,
    scenario: "w3-engine-overview-stopped",
    steps: [
      { expect: inTile("Docker Engine", { text: "Its WSL distro, Ubuntu-24.04, is stopped." }) },
      { expectIpc: { cmd: "engine_prepare", count: 0 } },
      { type: "redis", into: search },
      { expect: { role: "region", name: "Not searched" }, text: /Docker Engine.*Its WSL distro, Ubuntu-24\.04, is stopped\. Quayside doesn't start an engine to search it\./ },
    ],
  },
  {
    id: "overview-quiet",
    title: "An engine with no containers says so, and reads zero",
    route: PAGE,
    scenario: "w3-engine-overview-quiet",
    steps: [
      { expect: inTile("Docker Engine", { text: "0 of 0 running" }) },
      { expect: inTile("Docker Engine", { text: "No containers." }) },
      { expect: inTile("Docker Engine", { text: "Nothing yet" }) },
    ],
  },
  {
    id: "overview-resting",
    title: "An engine Resource saver rests isn't read until Wake Now wakes it",
    route: PAGE,
    scenario: "w2-resource-saver-resting",
    flags: ["resource-saver"],
    timeout: 60_000,
    steps: [
      { expect: inTile("Docker Engine", { text: /It wakes when you start something on it\./ }) },
      { expectIpc: { cmd: "overview_glance", args: { engine: "wslc" } } },
      { expectIpc: { cmd: "overview_glance", args: { engine: "docker" }, count: 0 } },
      { shot: "resting" },
      { click: inTile("Docker Engine", { role: "button", name: "Wake Now" }) },
      { expectIpc: { cmd: "engine_wake", args: { engine: "docker" } } },
      { expectIpc: { cmd: "overview_glance", args: { engine: "docker" } }, timeout: 20_000 },
    ],
  },
  {
    id: "overview-small-window",
    title: "The tiles fit the smallest window, in dark",
    route: PAGE,
    scenario: "w2-remote-engines-added",
    theme: "dark",
    viewport: { width: 960, height: 640 },
    steps: [
      { expect: inTile("Docker Engine", { text: "5 of 7 running" }) },
      {
        title: "Nothing scrolls sideways or spills out of its tile",
        run: async ({ page }) => {
          const wide = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
          if (wide > 0) throw new Error(`The page scrolls ${wide}px sideways at 960x640`);
          const spilled = await page.evaluate(() =>
            [...document.querySelectorAll(".engine-tile")].filter((el) => el.scrollWidth > el.clientWidth + 1).map((el) => el.querySelector("h2")?.textContent),
          );
          if (spilled.length) throw new Error(`These tiles spill sideways: ${spilled.join(", ")}`);
        },
      },
      { shot: "small-dark" },
      { axe: { include: ".engines-page" } },
    ],
  },
  {
    id: "overview-forwards",
    title: "The remote engine in use counts its ports forwarded here, and the count opens the Ports page",
    route: PAGE,
    scenario: "remote-ports-forwarded",
    steps: [
      // Only the remote engine in use has forwards, so no tile counts any before switching to it.
      { waitFor: inTile("build-box", { role: "button", name: "Use build-box" }) },
      { expect: { css: ".engine-forwards" }, count: 0 },
      { click: inTile("build-box", { role: "button", name: "Use build-box" }) },
      { expectIpc: { cmd: "remote_engine_select", args: { id: "3f9a0c1e" } } },
      { expect: inTile("build-box", { text: "In use", exact: true }), timeout: 10_000 },
      { expect: inTile("build-box", { role: "link", name: "2 ports forwarded here, on the Ports page" }) },
      { expect: inTile("build-box", { css: ".engine-forwards" }), text: "2 ports" },
      { expect: inTile("WSL Containers", { css: ".engine-forwards" }), count: 0 },
      { click: inTile("build-box", { role: "link", name: "2 ports forwarded here, on the Ports page" }) },
      { expectUrl: "#/ports" },
      { expect: { text: "2 forwarded here" } },
    ],
  },
  {
    id: "overview-forwards-trouble",
    title: "A forward that's reconnecting and one the host refused show as lamps beside the count",
    route: PAGE,
    scenario: "w3-engine-overview-forwards",
    steps: [
      { click: inTile("build-box", { role: "button", name: "Use build-box" }) },
      { expect: inTile("build-box", { text: "In use", exact: true }), timeout: 10_000 },
      { expect: inTile("build-box", { role: "link", name: "3 ports forwarded here, on the Ports page" }) },
      { expect: inTile("build-box", { css: ".engine-forwards" }), text: /3 ports.*1 reconnecting.*1 can't forward/ },
      { shot: "forwards", of: tile("build-box") },
      { axe: { include: ".engine-tile[data-in-use]" } },
    ],
  },
  {
    id: "overview-forwards-none",
    title: "With nothing forwarded, the remote engine in use says so, and a refused forward shows once it's tried",
    route: PAGE,
    scenario: "remote-ports-refused",
    steps: [
      { click: inTile("build-box", { role: "button", name: "Use build-box" }) },
      { expect: inTile("build-box", { text: "In use", exact: true }), timeout: 10_000 },
      { expect: inTile("build-box", { css: ".engine-forwards" }), text: "None" },
      { go: "#/containers/shop-api-1" },
      { click: { role: "button", name: "Forward to This Computer" } },
      { expectIpc: { cmd: "remote_port_forward" } },
      { go: PAGE },
      { expect: inTile("build-box", { css: ".engine-forwards" }), text: /None.*1 can't forward/ },
    ],
  },
];
