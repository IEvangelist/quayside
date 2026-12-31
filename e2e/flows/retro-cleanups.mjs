// Cleanups that say what they remove and what they freed (docs/specs/retro-0.12.md, retro-cleanups):
// each confirmation lists what goes with its size and a total, then what stays and why, the cleanup
// takes exactly that list, and the toast gives the count and the space freed. From Storage and from
// Images, with nothing to remove, and for the build cache. The failure is in leftovers.mjs.

const LEFT_OVER = "?scenario=retro-cleanups-left-over";
const STAYS = "so it stays";

/**
 * The open confirmation's rows, each with its size or its reason. A toast can be an alertdialog too.
 * Rows skip painting until they're laid out in view (`content-visibility`), and their text reads as
 * empty until then, so this waits for it.
 */
async function rowsOf(page, name) {
  const items = page.getByRole("alertdialog", { name }).getByRole("listitem");
  for (let tries = 0; ; tries++) {
    const rows = await items.allInnerTexts();
    if ((rows.length && rows.every((row) => row.trim())) || tries >= 30) return rows;
    await page.waitForTimeout(100);
  }
}

/** Fails unless the confirmation named `name` lists each of `going` to go and each of `staying` with its reason. */
async function listed({ page }, name, going, staying = []) {
  const rows = await rowsOf(page, name);
  for (const [item, detail] of going) {
    if (!rows.some((r) => r.includes(item) && !r.includes(STAYS) && r.includes(detail))) throw new Error(`${item} isn't listed to go with ${detail}: ${rows.join(" | ")}`);
  }
  for (const [item, reason] of staying) {
    if (!rows.some((r) => r.includes(item) && r.includes(reason))) throw new Error(`${item} isn't listed as staying (${reason}): ${rows.join(" | ")}`);
  }
}

/** The Storage row for a kind of data, by its title. */
const storageRow = (title) => ({ css: ".storage-row", hasText: title });

export const a11y = [
  {
    id: "cleanups-images-unused",
    route: "#/images",
    steps: [{ click: { role: "button", name: "Clean Up", exact: true } }, { click: { role: "menuitem", name: "Remove Unused Images…" } }, { wait: 400 }],
    probe: "[role=alertdialog]",
  },
  {
    id: "cleanups-storage-stopped",
    route: `${LEFT_OVER}#/storage`,
    steps: [{ click: { role: "button", name: "Remove Stopped" } }, { wait: 400 }],
    probe: "[role=alertdialog]",
  },
  {
    id: "cleanups-storage-volumes",
    route: "?engine=docker#/storage",
    steps: [{ click: { role: "button", name: "Remove Unused", within: storageRow("Volumes") } }, { wait: 400 }],
    probe: "[role=alertdialog]",
  },
];

export const flows = [
  {
    id: "cleanups-storage-remove-stopped",
    title: "Remove stopped containers from Storage: see each one's size, the cluster's server staying and the total, then what it freed",
    route: `${LEFT_OVER}#/storage`,
    steps: [
      { click: { role: "button", name: "Remove Stopped" } },
      { expect: { role: "alertdialog", name: "Remove 3 stopped containers?" }, text: "These containers are deleted with the files they wrote. Their images and volumes stay." },
      {
        title: "It lists each stopped container with its size, and the cluster's server with why it stays",
        run: (ctx) =>
          listed(
            ctx,
            "Remove 3 stopped containers?",
            [
              ["node-test-run", "186 MB"],
              ["db-migrate", "2.4 MB"],
              ["scratchpad", "41 kB"],
            ],
            [["k3d-quayside-server-0", "Part of Quayside's Kubernetes cluster, so it stays"]],
          ),
      },
      { expect: { css: ".confirm-total" }, text: "189 MB" },
      { shot: "confirm" },
      { click: { role: "button", name: "Remove 3 Containers" } },
      { expectIpc: { cmd: "prune", args: { target: "containers", ids: (ids) => Array.isArray(ids) && ids.length === 3 } } },
      { expect: { role: "alertdialog", name: "Removed 3 stopped containers, freed 189 MB" }, timeout: 10_000 },
      { shot: "done" },
      {
        title: "With only the cluster's server left stopped, there's nothing to remove, and the toast says why",
        run: ({ page }) => page.getByRole("button", { name: "Remove Stopped" }).click(),
      },
      { expect: { role: "alertdialog", name: "No stopped containers to remove" }, text: "part of Quayside's Kubernetes cluster" },
      { expectIpc: { cmd: "prune", count: 0 } },
    ],
  },
  {
    id: "cleanups-images-remove-unused",
    title: "Remove unused images from Images: see what goes with its size and the total, why the pinned and used ones stay, then what it freed",
    route: "#/images",
    steps: [
      { click: { role: "button", name: "Clean Up", exact: true } },
      { click: { role: "menuitem", name: "Remove Unused Images…" } },
      { expect: { role: "alertdialog", name: "Remove 3 unused images?" }, text: "No container uses these images, running or stopped." },
      {
        title: "It lists node, python and the untagged build to go, and says why the others stay",
        run: (ctx) =>
          listed(
            ctx,
            "Remove 3 unused images?",
            [
              ["node:22-alpine", "MB"],
              ["python:3.12-slim", "MB"],
            ],
            [
              ["mcr.microsoft.com/aspire/nightly/dashboard:latest", "Pinned, so it stays"],
              ["nginx:1.29-alpine", "In use by shop-web-1, so it stays"],
              ["ubuntu:24.04", "In use by scratchpad, so it stays"],
            ],
          ),
      },
      { expect: { css: ".confirm-total" }, text: "Total" },
      { shot: "confirm" },
      { click: { role: "button", name: "Remove 3 Images" } },
      { expectIpc: { cmd: "prune", args: { target: "unusedImages", ids: (ids) => Array.isArray(ids) && ids.length === 3 } } },
      { expect: { role: "alertdialog", name: /^Removed 3 images, freed [\d.]+ [kMG]B$/ }, timeout: 10_000 },
      { expect: { role: "row", name: /node/ }, count: 0, timeout: 10_000 },
      { expect: { role: "row", name: /nginx/ } },
      { shot: "done" },
    ],
  },
  {
    id: "cleanups-images-remove-untagged",
    title: "Remove untagged images from Images' Clean Up menu",
    route: "#/images",
    steps: [
      { click: { role: "button", name: "Clean Up", exact: true } },
      { click: { role: "menuitem", name: "Remove Untagged Images…" } },
      { expect: { role: "alertdialog", name: "Remove 1 untagged image?" }, text: "The image has no tag, and no container uses it." },
      { click: { role: "button", name: "Remove 1 Image" } },
      { expectIpc: { cmd: "prune", args: { target: "danglingImages" } } },
      { expect: { role: "alertdialog", name: /^Removed 1 image, freed / }, timeout: 10_000 },
      { expect: { role: "menuitem", name: "Remove Untagged Images…" }, count: 0 },
    ],
  },
  {
    id: "cleanups-storage-remove-unused-volumes",
    title: "Delete unused volumes from Storage on Docker Engine, which measures them: the anonymous one goes with its size, the others stay with why",
    route: "?engine=docker#/storage",
    steps: [
      { click: { role: "button", name: "Remove Unused", within: storageRow("Volumes") } },
      { expect: { role: "alertdialog", name: "Delete 1 unused volume?" } },
      {
        title: "It lists the anonymous volume nothing uses with its size, and the volumes containers use with who uses them",
        run: (ctx) =>
          listed(
            ctx,
            "Delete 1 unused volume?",
            [["9f3c1e2d7a5b", "44 MB"]],
            [
              ["shop_pgdata", "In use by shop-db-1, so it stays"],
              ["scratch-home", "In use by scratchpad, so it stays"],
            ],
          ),
      },
      { expect: { css: ".confirm-total" }, text: "44 MB" },
      { click: { role: "button", name: "Delete 1 Volume" } },
      { expect: { role: "alertdialog", name: "Deleted 1 volume, freed 44 MB" }, timeout: 10_000 },
      { expect: { css: ".storage-row-reclaim", within: storageRow("Volumes") }, count: 0 },
    ],
  },
  {
    id: "cleanups-storage-clear-build-cache",
    title: "Clear the build cache from Storage and see what it freed",
    route: "#/storage",
    steps: [
      { expect: { css: ".storage-row-reclaim", within: storageRow("Build cache") } },
      { click: { role: "button", name: "Clear Cache" } },
      { expect: { role: "alertdialog", name: "Clear the build cache?" } },
      { click: { role: "button", name: "Clear Cache", within: { role: "alertdialog", name: "Clear the build cache?" } } },
      { expectIpc: { cmd: "prune", args: { target: "buildCache" } } },
      { expect: { role: "alertdialog", name: "Cleared the build cache, freed 1.1 GB" }, timeout: 10_000 },
      { expect: { css: ".storage-row-reclaim", within: storageRow("Build cache") }, count: 0 },
    ],
  },
];
