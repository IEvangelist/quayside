// Will this app run on that engine? (docs/specs/w2-portability.md): journeys for the flow runner
// (e2e/flows.mjs) and extra routes for the accessibility audit (e2e/a11y-demo.mjs).
//
// The demo runs on WSL Containers with Docker Engine ready beside it, and its reports are what the
// Rust check gives for the demo's compose files (demo/fixtures/features/w2-portability.ts). The shop
// app is ready on WSL Containers and Docker Engine, Podman's limits aren't checked, and Apple's
// containers never report healthy, which stops api and worker there. With
// ?scenario=w2-portability-blockers its worker asks for init: true, which WSL Containers refuses.

const SHOP_FILE = "C:\\Users\\dev\\src\\shop\\compose.yaml";
const chips = { role: "group", name: "How shop runs on each engine" };
const chip = (name) => ({ role: "link", name, within: chips });
const engineCard = (name) => ({ role: "radio", name: new RegExp(`^${name}`) });
const switcher = { role: "button", name: /Change engine$/ };

export const flows = [
  {
    id: "portability-chips",
    title: "An app's header says how it runs on every engine, and a chip opens that engine's findings",
    route: "#/apps/shop",
    steps: [
      { expect: chip("WSL Containers: ready") },
      { expect: chip("Docker: ready") },
      { expect: chip("Podman: 1 not checked") },
      { expect: chip("Apple: 1 blocker") },
      // The check reads the compose file once; it never asks an engine.
      { expectIpc: { command: "app_portability", args: { file: SHOP_FILE }, count: 1 } },
      { shot: "chips" },
      { click: chip("Apple: 1 blocker") },
      { expectUrl: "#/apps/shop?tab=portability&engine=apple" },
      { expect: { role: "tab", name: "Portability" }, state: "selected" },
      { expect: { role: "heading", name: "shop on Apple Containers" } },
      { expect: engineCard("Apple Containers"), state: "checked" },
      { expect: { text: "api and worker wait for cache and db to be healthy" } },
      { expect: { text: "this is what such a Mac would find" } },
      { expect: { text: "condition: service_started" } },
      // Every engine at a glance, with a word in each cell.
      { expect: { role: "row", name: /depends_on with condition: service_healthy/ } },
      { expect: { role: "cell", name: "Blocker" } },
      // The tab reads what the chips read: no second call.
      { expectIpc: { command: "app_portability", count: 0 } },
      { shot: "apple" },
    ],
  },
  {
    id: "portability-fix-blocker",
    title: "A blocker Quayside can fix shows its diff first, is written on asking, and Undo puts the file back",
    route: "#/apps/shop?tab=portability",
    scenario: "w2-portability-blockers",
    steps: [
      { expect: { role: "heading", name: "shop on WSL Containers" } },
      { expect: chip("WSL Containers: 1 blocker") },
      { expect: { text: "worker asks for an init process" } },
      { expect: { text: "WSL Containers can't run an init process in a container." } },
      { click: { role: "button", name: "Remove init: true from worker…" } },
      { expect: { role: "dialog", name: "Change compose.yaml?" } },
      { expectIpc: { command: "portability_fix_preview", args: { file: SHOP_FILE, fixes: ["remove:worker:init"] } } },
      { expect: { role: "figure", name: "Change to compose.yaml" } },
      { expect: { text: "Removed:" } },
      { expectIpc: { command: "portability_fix_apply", count: 0 } },
      { shot: "diff" },
      { click: { role: "button", name: "Make Change", exact: true } },
      { expectIpc: { command: "portability_fix_apply", args: { file: SHOP_FILE, fixes: ["remove:worker:init"], hash: "0c89e394af3edf33" } } },
      { expect: { role: "dialog" }, count: 0 },
      { expect: chip("WSL Containers: ready") },
      { expect: { text: "worker asks for an init process" }, count: 0 },
      { expect: { css: ".portability .banner", hasText: "Removed init: true from worker in compose.yaml" } },
      { click: { role: "button", name: "Undo", within: { css: ".portability .banner" } } },
      { expectIpc: { command: "portability_fix_undo" } },
      { expect: chip("WSL Containers: 1 blocker") },
      { expect: { css: ".portability .banner" }, count: 0 },
    ],
  },
  {
    id: "portability-fix-ports",
    title: "Ports without an address get one change for every service, written as the file writes them",
    route: "#/apps/shop?tab=portability&engine=docker",
    steps: [
      { expect: { role: "heading", name: "shop on Docker Engine" } },
      { expect: { text: "web and api publish ports without an address" } },
      { expect: { text: "Docker Engine opens the port on every address it has (0.0.0.0)." } },
      { click: { role: "button", name: "Publish the ports of web and api on 127.0.0.1…" } },
      { expect: { role: "dialog", name: "Make 2 changes to compose.yaml?" } },
      { expect: { text: '- "127.0.0.1:8080:80"' } },
      { click: { role: "button", name: "Make 2 Changes" } },
      { expectIpc: { command: "portability_fix_apply", args: { fixes: ["loopback:web", "loopback:api"] } } },
      { expect: { text: "Docker Engine runs everything in compose.yaml as written." } },
      { expect: { text: "Made 2 changes for other engines in compose.yaml" } },
    ],
  },
  {
    id: "portability-switch",
    title: "Switching engines goes straight on when nothing's in the way, and asks first when an app has a blocker there",
    route: "#/apps",
    scenario: "w2-portability-blockers",
    steps: [
      { expectIpc: { command: "apps_list", args: { engine: "wslc" } } },
      { click: switcher },
      { click: { role: "button", name: /Use Docker Engine/ } },
      { expectIpc: { command: "engine_select", args: { kind: "docker" } } },
      // The Apps page lists Docker Engine's apps, which the next switch reads.
      { expectIpc: { command: "apps_list", args: { engine: "docker" } } },
      // No question before the switch. Docker Engine's update notice may show: a toast, which is an alertdialog too.
      { expect: { role: "alertdialog", name: /^Switch to / }, count: 0 },
      { expect: switcher, attr: { "aria-label": /^Engine Docker Engine/ } },
      { click: switcher },
      { click: { role: "button", name: /Use WSL Containers/ } },
      { expect: { role: "alertdialog", name: "Switch to WSL Containers?" } },
      { expect: { text: "shop won't start on WSL Containers as it's written." } },
      { expect: { text: "shop: worker asks for an init process" } },
      { expect: { role: "button", name: "Cancel" }, state: "focused" },
      { shot: "ask" },
      { click: { role: "button", name: "Cancel" } },
      { expectIpc: { command: "engine_select", count: 0 } },
      { expect: switcher, attr: { "aria-label": /^Engine Docker Engine/ } },
      // The palette asks the same way.
      { press: "Control+k" },
      { type: "Switch to WSL" },
      { click: { role: "menuitem", name: "Switch to WSL Containers" } },
      { expect: { role: "alertdialog", name: "Switch to WSL Containers?" } },
      { click: { role: "button", name: "Switch Anyway" } },
      { expectIpc: { command: "engine_select", args: { kind: "wslc" } } },
      { expect: switcher, attr: { "aria-label": /^Engine WSL Containers/ } },
    ],
  },
  {
    id: "portability-move",
    title: "Move shows how each app and container runs on the target, lists what's in the way, and asks before moving it anyway",
    route: "#/move",
    scenario: "w2-portability-blockers",
    steps: [
      { waitFor: { role: "checkbox", name: /storefront/ } },
      { expect: { role: "checkbox", name: /storefront.*1 blocker on WSL Containers/ } },
      { expect: { role: "checkbox", name: /aspire-dashboard.*Ready on WSL Containers/ } },
      { expect: { role: "region", name: "On WSL Containers" }, count: 0 },
      { press: "Space", on: { role: "checkbox", name: /storefront/ } },
      { expect: { role: "heading", name: "On WSL Containers" } },
      { expect: { text: "worker asks for an init process" } },
      { expect: { role: "link", name: "Open Portability" } },
      { shot: "report" },
      { click: { role: "button", name: "Move to WSL Containers" } },
      { expect: { role: "alertdialog", name: /^Move 1 app, / } },
      { expect: { text: "storefront won't start on WSL Containers as it's written." } },
      { expect: { role: "button", name: "Move Anyway" } },
      { click: { role: "button", name: "Cancel" } },
      { expectIpc: { command: "move_run", count: 0 } },
      { click: { role: "link", name: "Open Portability" } },
      { expectUrl: "#/apps/storefront?tab=portability&engine=wslc" },
    ],
  },
  {
    id: "portability-move-clear",
    title: "With nothing in the way, Move asks as it always has",
    route: "#/move",
    steps: [
      { waitFor: { role: "checkbox", name: /storefront/ } },
      { expect: { role: "checkbox", name: /storefront.*Ready on WSL Containers/ } },
      { press: "Space", on: { role: "checkbox", name: /storefront/ } },
      { expect: { role: "heading", name: "On WSL Containers" }, count: 0 },
      { click: { role: "button", name: "Move to WSL Containers" } },
      { expect: { role: "alertdialog", name: /^Move 1 app/ } },
      { expect: { role: "button", name: "Move", exact: true } },
      { expect: { role: "button", name: "Move Anyway" }, count: 0 },
      { click: { role: "button", name: "Cancel" } },
    ],
  },
  {
    id: "portability-error",
    title: "A compose file Quayside can't read says why on the tab, hides the chips, and Try Again reads it again",
    route: "#/apps/shop?tab=portability",
    scenario: "w2-portability-error",
    steps: [
      { expect: { text: "Couldn't check shop" } },
      { expect: { text: /being used by another process/ } },
      { expect: chips, count: 0 },
      { click: { role: "button", name: "Try Again" } },
      { expectIpc: { command: "app_portability", args: { file: SHOP_FILE }, count: 1 } },
    ],
  },
  {
    id: "portability-engines",
    title: "Choosing an engine shows only its findings, and each card says how bad it is in a word",
    route: "#/apps/blog?tab=portability",
    steps: [
      { expect: { role: "heading", name: "blog on WSL Containers" } },
      { expect: engineCard("WSL Containers"), state: "checked" },
      { expect: { text: "ghost waits for mysql to be healthy" }, count: 0 },
      { expect: { css: '.portability-engine[data-status="blockers"]', hasText: "1 blocker" } },
      { click: engineCard("Apple Containers") },
      { expectUrl: "#/apps/blog?tab=portability&engine=apple" },
      { expect: { text: "ghost waits for mysql to be healthy" } },
      { expect: { text: "Not on this computer" } },
      // Arrow keys move between the engines, as in any radio group.
      { press: "ArrowLeft" },
      { press: "Space" },
      { expect: { role: "heading", name: "blog on Podman" } },
    ],
  },
  {
    id: "portability-small-window",
    title: "The chips wrap and the tab fits the smallest window",
    route: "#/apps/shop?tab=portability&engine=apple",
    viewport: { width: 960, height: 640 },
    steps: [
      { expect: chip("Apple: 1 blocker") },
      { expect: { role: "heading", name: "shop on Apple Containers" } },
      {
        run: async ({ page }) => {
          const wide = await page.evaluate(() =>
            [...document.querySelectorAll(".portability-chips, .portability-engines, .portability-findings, .portability-matrix-frame")].filter((el) => el.scrollWidth > el.clientWidth + 1).map((el) => el.className),
          );
          if (wide.length) throw new Error(`These scroll sideways at 960x640: ${wide.join(", ")}`);
          const chipsBox = await page.locator(".portability-chips").boundingBox();
          const tabs = await page.locator(".tabs-bar").boundingBox();
          if (chipsBox && tabs && chipsBox.y + chipsBox.height > tabs.y + 1) throw new Error("The chips run into the tabs.");
        },
        title: "Nothing scrolls sideways or overlaps",
      },
      { shot: "small-window" },
    ],
  },
];

export const a11y = [
  { id: "app-portability", route: "?scenario=w2-portability-blockers#/apps/shop?tab=portability" },
  { id: "app-portability-apple", route: "#/apps/shop?tab=portability&engine=apple" },
  {
    id: "app-portability-fix",
    route: "?scenario=w2-portability-blockers#/apps/shop?tab=portability",
    steps: [{ wait: 600 }, { click: { role: "button", name: "Remove init: true from worker…" } }, { wait: 400 }],
  },
  {
    id: "move-portability",
    route: "?scenario=w2-portability-blockers#/move",
    steps: [{ wait: 800 }, { click: '.move-pick:has-text("storefront") .checkbox-box' }, { wait: 300 }],
  },
];
