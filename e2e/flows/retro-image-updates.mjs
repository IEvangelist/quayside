// Image Update and Roll Back keep every setting and volume (docs/specs/retro-0.12.md#retro-image-updates):
// the Updates tab says how Update and Recreate replaces each container on the image and what one
// recreated on its own leaves out, and the question before it says the same. The scenario comes from
// demo/fixtures/features/w1-image-updates-trust.ts.

const SCENARIO = "w1-image-updates-trust-recreate";
const tab = (reference) => `#/images/${encodeURIComponent(reference)}?tab=updates`;
const POSTGRES = tab("postgres:17-alpine");
const LIST = { role: "region", name: "Containers it recreates" };
const LEFT_OUT = "the limit of 5 restarts and every port the image exposes, on a random host port (--publish-all)";
const SCRATCH = { role: "list", name: "Left out of pg-scratch" };

/** Extra routes for e2e/a11y-demo.mjs, in its ROUTES shape. */
export const a11y = [
  { id: "image-updates-recreate", route: `?scenario=${SCENARIO}${POSTGRES}`, steps: [{ wait: 2200 }], probe: ".upd-recreate" },
  {
    id: "image-updates-recreate-confirm",
    route: `?scenario=${SCENARIO}${POSTGRES}`,
    steps: [{ wait: 1600 }, { click: { role: "button", name: "Update and Recreate 4 Containers" } }, { wait: 300 }],
  },
];

export const flows = [
  {
    id: "image-updates-recreate-list",
    title: "See how Update and Recreate replaces each container on postgres and what one leaves out, then take the update and see which one stayed",
    route: POSTGRES,
    scenario: SCENARIO,
    steps: [
      { waitFor: LIST },
      { expect: { text: "shop's Apply Changes recreates it from the compose file, and it keeps its anonymous volumes.", within: LIST } },
      { expect: { text: "Through its app", within: LIST } },
      { expect: { text: "It keeps every setting, network, alias and volume it was created with, anonymous volumes included.", within: LIST } },
      { expect: { text: "Keeps everything", within: LIST } },
      { expect: { text: "It keeps its settings, networks, aliases and volumes, anonymous volumes included, except:", within: LIST } },
      { expect: { role: "listitem", within: SCRATCH }, count: 2 },
      { expect: { role: "listitem", hasText: "the limit of 5 restarts", within: SCRATCH } },
      { expect: { role: "listitem", hasText: "every port the image exposes, on a random host port", within: SCRATCH }, text: "--publish-all" },
      { expect: { text: "2 settings left out", within: LIST } },
      { expect: { text: /^It stays on the current image: This container is a sandbox\./, within: LIST } },
      { expect: { text: "Not recreated", within: LIST } },
      { expect: { role: "link", name: "pg-scratch", within: LIST } },
      { shot: "list", of: LIST },
      { axe: true },
      { click: { role: "button", name: "Update and Recreate 4 Containers" } },
      { expect: { role: "alertdialog", name: "Update postgres:17-alpine and recreate 4 containers?" } },
      { expect: { text: "anonymous volumes included, except what's named below." } },
      { expect: { text: `Leaves out ${LEFT_OUT}` } },
      { expect: { text: /^Stays on the current image: This container is a sandbox\./ } },
      { expect: { text: "Through shop's Apply Changes" } },
      { shot: "confirm" },
      { axe: { include: "[role=alertdialog]" } },
      { click: { role: "button", name: "Update and Recreate", exact: true } },
      { expectIpc: { cmd: "image_update", args: { reference: "postgres:17-alpine", recreate: true } } },
      { waitFor: { text: "Updated postgres:17-alpine, but 1 container wasn't recreated" }, timeout: 12_000 },
    ],
  },
  {
    id: "image-updates-recreate-keeps-everything",
    title: "Every container on nginx goes through its app, so the question names no setting left out",
    route: tab("nginx:1.29-alpine"),
    scenario: SCENARIO,
    steps: [
      { waitFor: LIST },
      { expect: { text: "Through its app", within: LIST } },
      { expect: { text: "left out", within: LIST }, count: 0 },
      { click: { role: "button", name: "Update and Recreate 1 Container" } },
      { expect: { role: "alertdialog", name: "Update nginx:1.29-alpine and recreate 1 container?" } },
      { expect: { text: "anonymous volumes included." } },
      { expect: { text: "except what's named below" }, count: 0 },
      { click: { role: "button", name: "Cancel" } },
      { expectIpc: { cmd: "image_update", count: 0 } },
    ],
  },
  {
    id: "image-updates-recreate-none",
    title: "An image no container uses shows no list of containers to recreate",
    route: tab("cgr.dev/chainguard/nginx:latest"),
    scenario: SCENARIO,
    steps: [{ waitFor: { text: "published 14 hours ago" } }, { waitFor: { text: /1 of 1 layer new/ } }, { expect: LIST, count: 0 }, { expect: { role: "button", name: /Update and Recreate/ }, count: 0 }],
  },
  {
    id: "image-updates-recreate-small-window",
    title: "In the smallest window, each container's lamp, sentence and left-out settings still fit",
    route: POSTGRES,
    scenario: SCENARIO,
    viewport: { width: 960, height: 640 },
    steps: [
      { waitFor: LIST },
      { expect: { role: "listitem", within: SCRATCH }, count: 2 },
      { expect: { text: "--publish-all", within: SCRATCH } },
      { shot: "scratch", of: { css: ".upd-recreate-item", hasText: "pg-scratch" } },
    ],
  },
];
