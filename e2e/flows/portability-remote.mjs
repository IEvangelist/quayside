// Portability for remote engines and single containers (docs/specs/portability-remote.md): journeys
// for the flow runner (e2e/flows.mjs) and extra routes for the accessibility audit (e2e/a11y-demo.mjs).
//
// The demo runs on WSL Containers. This feature's scenarios add two remote engines: build-box runs
// Docker Engine on an arm64 host, and gpu-lab rootless Podman. The reports are what the Rust check
// gives for the demo (demo/fixtures/features/portability-remote.ts). The shop mounts two folders
// from this computer, which neither remote engine can reach; ?scenario=portability-remote-clean
// keeps its web content in a named volume instead, and ?scenario=portability-remote-untested leaves
// gpu-lab's host unread until Test Connection reads it.

const BUILD_BOX = "3f9a0c1e";
const GPU_LAB = "b71d24a0";
const chips = { role: "group", name: "How shop runs on each engine" };
const chip = (name) => ({ role: "link", name, within: chips });
const engineCard = (name) => ({ role: "radio", name: new RegExp(`^${name}`) });
const switcher = { role: "button", name: /Change engine$/ };
const remoteCard = (name) => ({ role: "button", name: new RegExp(`^${name}`) });
const FOLDERS = "web mounts ./web/nginx.conf, ./web/public from this computer";
const tile = (name) => ({ css: `.engine-tile:has(.engine-tile-name > .truncate:text-is("${name}"))` });
const inTile = (name, target) => ({ ...target, within: tile(name) });

export const flows = [
  {
    id: "portability-remote-switch",
    title: "Switching to a remote engine asks first when an app mounts a folder from this computer, and names the folder",
    route: "#/apps/shop",
    scenario: "portability-remote-switch",
    steps: [
      // Each remote engine has a chip of its own after this computer's engines.
      { expect: chip("build-box: 1 blocker") },
      { expect: chip("gpu-lab: 2 blockers") },
      { click: switcher },
      { click: remoteCard("build-box") },
      { expect: { role: "alertdialog", name: "Switch to build-box?" } },
      { expect: { text: "shop won't start on build-box as it's written." } },
      { expect: { text: `shop: ${FOLDERS}` } },
      { expect: { text: "Use a named volume, or a folder on build-box like /srv/app." } },
      { expect: { role: "button", name: "Cancel" }, state: "focused" },
      { shot: "ask" },
      { click: { role: "button", name: "Cancel" } },
      { expectIpc: { command: "remote_engine_select", count: 0 } },
      { expect: switcher, attr: { "aria-label": /^Engine WSL Containers/ } },
      // The palette asks the same way, and Switch Anyway goes ahead.
      { press: "Control+k" },
      { type: "build-box" },
      { click: { role: "menuitem", name: /Switch to build-box/ } },
      { expect: { role: "alertdialog", name: "Switch to build-box?" } },
      { click: { role: "button", name: "Switch Anyway" } },
      { expectIpc: { command: "remote_engine_select", args: { id: BUILD_BOX } } },
      { expect: { css: ".statusbar .remote-status", text: "dev@build-box" } },
    ],
  },
  {
    id: "portability-remote-no-ask",
    title: "Switching to a remote engine goes straight on when nothing in the open apps is in the way there",
    route: `#/apps/shop?tab=portability&engine=remote:${BUILD_BOX}`,
    scenario: "portability-remote-clean",
    steps: [
      { expect: { role: "heading", name: "shop on build-box" } },
      { expect: chip("build-box: 1 not checked") },
      { expect: { text: "from this computer" }, count: 0 },
      { click: switcher },
      { click: remoteCard("build-box") },
      { expectIpc: { command: "remote_engine_select", args: { id: BUILD_BOX } } },
      // By name: the engine update toast is an alertdialog too, and may still be up.
      { expect: { role: "alertdialog", name: "Switch to build-box?" }, count: 0 },
      { expect: { css: ".statusbar .remote-status", text: "dev@build-box" } },
    ],
  },
  {
    id: "portability-remote-untested",
    title: "A remote engine whose host Quayside hasn't read says Not checked, and Test Connection reads it",
    route: `#/apps/shop?tab=portability&engine=remote:${GPU_LAB}`,
    scenario: "portability-remote-untested",
    steps: [
      { expect: { role: "heading", name: "shop on gpu-lab" } },
      { expect: engineCard("gpu-lab"), state: "checked" },
      { expect: { text: "Quayside hasn't read gpu-lab's details since it was added" } },
      { expect: { role: "cell", name: "Not checked", within: { role: "row", name: /Memory and CPU limits/ } } },
      // What doesn't depend on the host is known already: the folders and the build.
      { expect: { text: FOLDERS } },
      { expect: { text: "api and worker build from a folder on this computer" } },
      { shot: "untested" },
      { click: { role: "button", name: "Test Connection…" } },
      { expect: { role: "dialog", name: "Edit gpu-lab" } },
      { expectIpc: { command: "remote_engine_test", args: { draft: { host: "gpu-lab", kind: "podman", port: 2222 } } } },
      { waitFor: { text: "Podman 5.4.1 on gpu-lab works, 180 ms away." } },
      { click: { role: "button", name: "Cancel" } },
      { expect: { role: "dialog" }, count: 0 },
      { expect: { text: "From gpu-lab's podman info: linux/amd64, rootless, cgroup v2." } },
      { expect: { role: "button", name: "Test Connection…" }, count: 0 },
      { expect: { role: "cell", name: "Works", within: { role: "row", name: /Memory and CPU limits/ } } },
    ],
  },
  {
    id: "portability-remote-check-images",
    title: "On a remote host with another processor, Check Images asks the registries which processors each image comes for",
    route: `#/apps/shop?tab=portability&engine=remote:${BUILD_BOX}`,
    scenario: "portability-remote-switch",
    steps: [
      { expect: { role: "heading", name: "shop on build-box" } },
      { expect: { text: "From build-box's docker info: linux/arm64, cgroup v2." } },
      { expect: { text: "Whether web, db and cache's images come for arm64 isn't known" } },
      // The check itself asks nothing: no registry until Check Images.
      { expectIpc: { command: "portability_image_platforms", count: 0 } },
      { click: { role: "button", name: "Check Images" } },
      { expectIpc: { command: "portability_image_platforms", args: { images: ["nginx:1.29-alpine", "postgres:17-alpine", "redis:8-alpine"] } } },
      { expect: { text: "Whether web, db and cache's images come for arm64 isn't known" }, count: 0 },
      { expect: chip("build-box: 1 blocker") },
      { expect: { text: FOLDERS } },
    ],
  },
  {
    id: "portability-remote-container",
    title: "A container's Portability tab checks it when it opens, and fixes a finding with Duplicate with This Changed",
    route: "#/containers/aspire-dashboard",
    scenario: "portability-remote-switch",
    steps: [
      { expect: { role: "tab", name: "Portability" } },
      // Nothing is checked until the tab opens.
      { expectIpc: { command: "container_portability", count: 0 } },
      { click: { role: "tab", name: "Portability" } },
      { expectIpc: { command: "container_portability", args: { engine: "wslc" }, count: 1 } },
      { expect: { role: "heading", name: "aspire-dashboard on WSL Containers" } },
      { expect: { text: "aspire-dashboard publishes ports without an address" } },
      { expect: engineCard("build-box"), attr: { "data-status": "unchecked" } },
      { expect: { role: "row", name: /A bind of a folder on this computer/ }, count: 0 },
      { click: { role: "button", name: "Duplicate with This Changed…" } },
      { expect: { role: "dialog", name: "Duplicate aspire-dashboard" } },
      { expect: { role: "group", name: "Changed for WSL Containers" } },
      { expect: { role: "checkbox", name: "Publish its ports on 127.0.0.1 only" }, state: "checked" },
      { expect: { text: "127.0.0.1:" } },
      { shot: "duplicate" },
      { click: { role: "button", name: "Duplicate", exact: true } },
      { expectIpc: { command: "container_duplicate", args: { request: { changes: { loopback: true, drop: [], restart: null } } } } },
      // A remote engine's column has its own findings, with Check Images for its processor.
      { click: engineCard("build-box") },
      { expect: { role: "heading", name: "aspire-dashboard on build-box" } },
      { expect: { text: "Whether aspire-dashboard's image comes for arm64 isn't known" } },
      { expect: { role: "button", name: "Check Images" } },
      { expect: { role: "button", name: "Duplicate with This Changed…" }, count: 0 },
    ],
  },
  {
    id: "portability-remote-move",
    title: "Moving to a remote engine shows each verdict there, and the confirmation lists what crosses SSH with its size",
    route: `#/move?to=remote:${BUILD_BOX}`,
    scenario: "portability-remote-switch",
    steps: [
      { expect: { role: "radio", name: /^build-box/, within: { role: "radiogroup", name: "Move to" } }, state: "checked" },
      { expect: { role: "radio", name: /^WSL Containers/, within: { role: "radiogroup", name: "Move from" } }, state: "checked" },
      { expectIpc: { command: "move_plan", args: { engine: "wslc", remote: null } } },
      { waitFor: { role: "checkbox", name: /storefront/ } },
      { expect: { role: "checkbox", name: /storefront.*1 blocker on build-box/ } },
      { expect: { role: "checkbox", name: /aspire-dashboard.*1 not checked on build-box/ } },
      { press: "Space", on: { role: "checkbox", name: /storefront/ } },
      { expect: { role: "heading", name: "On build-box" } },
      { expect: { text: FOLDERS } },
      { click: { role: "button", name: "Move to build-box" } },
      { expect: { role: "alertdialog", name: /^Move 1 app, 1 volume, 2 images to build-box\?/ } },
      { expect: { text: "storefront won't start on build-box as it's written." } },
      { expect: { role: "group", name: "Over SSH" } },
      { expect: { text: "Images and volumes cross SSH between this computer and build-box" } },
      { expectIpc: { command: "move_volume_sizes", args: { engine: "wslc", remote: null, volumes: ["storefront_db-data"] } } },
      { expect: { css: ".move-ssh-total", text: /in all\.$/ } },
      { shot: "ssh" },
      { click: { role: "button", name: "Cancel" } },
      { expectIpc: { command: "move_run", count: 0 } },
      { click: { role: "button", name: "Move to build-box" } },
      { click: { role: "button", name: "Move Anyway" } },
      { expectIpc: { command: "move_run", args: { request: { source: "wslc", target: "docker", targetRemote: BUILD_BOX, apps: ["storefront"] } } } },
      { expect: { css: ".move-route", text: "WSL Containers" } },
      { expect: { css: ".move-route", text: "build-box" } },
    ],
  },
  {
    id: "portability-remote-move-here",
    title: "Move Here on a remote engine's tile opens Move from it, with the container ticked and what crosses SSH listed",
    route: "#/engines",
    scenario: "portability-remote-switch",
    timeout: 60_000,
    steps: [
      { expect: inTile("build-box", { role: "button", name: "Move Here: registry" }), timeout: 10_000 },
      { expect: inTile("build-box", { text: /^Move works between engines on this computer/ }), count: 0 },
      { click: inTile("build-box", { role: "button", name: "Move Here: registry" }) },
      { expectUrl: new RegExp(`^#/move\\?from=remote%3A${BUILD_BOX}&to=wslc&container=registry$`) },
      { expect: { role: "radio", name: /^build-box/, within: { role: "radiogroup", name: "Move from" } }, state: "checked" },
      { expect: { role: "radio", name: /^WSL Containers/, within: { role: "radiogroup", name: "Move to" } }, state: "checked" },
      { expectIpc: { command: "move_plan", args: { engine: "docker", remote: BUILD_BOX } } },
      { expect: { role: "checkbox", name: /^registry/ }, state: "checked" },
      { expect: { role: "checkbox", name: /^nightly-build/ }, state: "unchecked" },
      // An app started from a folder on build-box can't start here from its compose file.
      { expect: { text: `Its compose file, /srv/ci/compose.yaml, isn't on this computer, so Quayside can't start it on another engine.` } },
      { click: { role: "button", name: "Move to WSL Containers" } },
      { expect: { role: "alertdialog", name: /^Move 1 container, 1 volume, 1 image to WSL Containers\?/ } },
      { expect: { role: "group", name: "Over SSH" } },
      { expectIpc: { command: "move_volume_sizes", args: { engine: "docker", remote: BUILD_BOX, volumes: ["registry-data"] } } },
      { expect: { css: ".move-ssh", text: "registry-data" } },
      { click: { role: "button", name: "Cancel" } },
      { expectIpc: { command: "move_run", count: 0 } },
    ],
  },
  {
    id: "portability-remote-small-window",
    title: "Remote engines' chips, cards and columns fit the smallest window, and the table scrolls by keyboard when they don't",
    route: `#/apps/shop?tab=portability&engine=remote:${BUILD_BOX}`,
    scenario: "portability-remote-switch",
    viewport: { width: 960, height: 640 },
    steps: [
      { expect: chip("gpu-lab: 2 blockers") },
      { expect: { role: "heading", name: "shop on build-box" } },
      {
        run: async ({ page }) => {
          const wide = await page.evaluate(() =>
            [...document.querySelectorAll(".portability-chips, .portability-engines, .portability-findings")].filter((el) => el.scrollWidth > el.clientWidth + 1).map((el) => el.className),
          );
          if (wide.length) throw new Error(`These scroll sideways at 960x640: ${wide.join(", ")}`);
          const frame = await page.locator(".portability-matrix-frame").evaluate((el) => ({ tab: el.tabIndex, role: el.getAttribute("role") }));
          if (frame.tab !== 0 || frame.role !== "region") throw new Error(`The table's frame can't take focus: ${JSON.stringify(frame)}`);
          const chipsBox = await page.locator(".portability-chips").boundingBox();
          const tabs = await page.locator(".tabs-bar").boundingBox();
          if (chipsBox && tabs && chipsBox.y + chipsBox.height > tabs.y + 1) throw new Error("The chips run into the tabs.");
        },
        title: "Nothing but the table scrolls sideways, and the table's frame takes focus",
      },
      { shot: "small-window" },
    ],
  },
];

export const a11y = [
  { id: "app-portability-remote", route: `?scenario=portability-remote-switch#/apps/shop?tab=portability&engine=remote:${BUILD_BOX}` },
  { id: "app-portability-untested", route: `?scenario=portability-remote-untested#/apps/shop?tab=portability&engine=remote:${GPU_LAB}` },
  { id: "container-portability", route: "?scenario=portability-remote-switch#/containers/aspire-dashboard?tab=portability" },
  {
    id: "container-portability-duplicate",
    route: "?scenario=portability-remote-switch#/containers/aspire-dashboard?tab=portability",
    // By its place, since the pseudo-locale mode accents the button's name.
    steps: [{ wait: 800 }, { click: ".finding-assist button" }, { wait: 800 }],
  },
  {
    id: "switch-ask-remote",
    route: "?scenario=portability-remote-switch#/apps",
    steps: [{ wait: 900 }, { click: { role: "button", name: "Change engine" } }, { click: { role: "button", name: /^build-box/ } }, { wait: 800 }],
  },
  {
    id: "move-remote",
    route: `?scenario=portability-remote-switch#/move?to=remote:${BUILD_BOX}`,
    steps: [{ wait: 900 }, { click: '.move-pick:has-text("storefront") .checkbox-box' }, { wait: 300 }, { click: { role: "button", name: "Move to build-box" } }, { wait: 1400 }],
  },
];
