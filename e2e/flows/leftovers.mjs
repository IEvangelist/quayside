// Networks and volumes that say where they came from (docs/specs/leftovers.md): each one's app,
// linked; a network and a volume whose app has no containers left; the parts of Quayside's
// Kubernetes cluster, which Remove Unused leaves and a removal by hand warns about; anonymous
// volumes, shortened, with the container that made them; and what Remove Unused lists and takes.

import { paintedTexts } from "../lib/steps.mjs";

const LEFT = "?scenario=leftovers-left-behind&engine=docker";
const FAILS = "?scenario=leftovers-prune-fails&engine=docker";
/** The scenario's anonymous volumes (demo/fixtures/features/leftovers.ts): one the registry made, two nothing uses. */
const MADE = "7a3e9c41d2b05f86e1c4a7b39d2e8f60a5c1b7d94e3f2a8c6b0d1e5f7a9c3b2d";

/** The open cleanup confirmation's rows, each with its reason when it stays. A toast can be an alertdialog too. */
const confirmRows = ({ page }) => paintedTexts(page.getByRole("alertdialog", { name: / unused (networks?|volumes?)\?$/ }).getByRole("listitem"));
const STAYS = "so it stays";

/** Fails unless every name in `going` has a row without a reason, and each of `staying` a row with `reason`. */
async function listed(ctx, going, staying) {
  const rows = await confirmRows(ctx);
  for (const name of going) if (!rows.some((r) => r.includes(name) && !r.includes(STAYS))) throw new Error(`The cleanup doesn't list ${name} to go: ${rows.join(" | ")}`);
  for (const [name, reason] of staying) if (!rows.some((r) => r.includes(name) && r.includes(reason))) throw new Error(`The cleanup doesn't say ${name} stays (${reason}): ${rows.join(" | ")}`);
}

export const a11y = [
  { id: "leftovers-networks", route: `${LEFT}#/networks?view=list` },
  { id: "leftovers-networks-remove-unused", route: `${LEFT}#/networks?view=list`, steps: [{ click: { role: "button", name: "Remove Unused" } }, { wait: 300 }], probe: "[role=alertdialog]" },
  { id: "leftovers-volumes", route: `${LEFT}#/volumes`, steps: [{ wait: 600 }] },
  { id: "leftovers-volumes-remove-unused", route: `${LEFT}#/volumes`, steps: [{ wait: 600 }, { click: { role: "button", name: "Remove Unused" } }, { wait: 300 }], probe: "[role=alertdialog]" },
  { id: "leftovers-network-cluster", route: `${LEFT}#/networks/k3d-quayside` },
  { id: "leftovers-network-orphan", route: `${LEFT}#/networks/todo_default` },
  { id: "leftovers-volume-anonymous", route: `${LEFT}#/volumes/${MADE}`, steps: [{ wait: 600 }] },
];

export const flows = [
  {
    id: "leftovers-networks-say-their-app",
    title: "See which app each network belongs to, spot one whose app has no containers, and open the app from its menu",
    route: `${LEFT}#/networks?view=list`,
    steps: [
      { expect: { role: "row", name: /shop_backend/ }, text: "Network of the app shop" },
      { expect: { role: "row", name: /todo_default/ }, text: "Network of the app todo · Its app has no containers" },
      { expect: { role: "row", name: /k3d-quayside/ }, text: "Part of Quayside's Kubernetes cluster" },
      { expect: { role: "row", name: /for bridge\b/ }, text: "Built-in" },
      { shot: "networks" },
      { click: { role: "button", name: "More actions for todo_default" } },
      { click: { role: "menuitem", name: "Open App" } },
      { expectUrl: "#/apps/todo" },
      { expect: { text: "This app isn't here anymore" } },
    ],
  },
  {
    id: "leftovers-cluster-link",
    title: "Open the Kubernetes page from the cluster's network",
    route: `${LEFT}#/networks?view=list`,
    steps: [
      { click: { role: "button", name: "More actions for k3d-quayside" } },
      { click: { role: "menuitem", name: "Open Kubernetes" } },
      { expectUrl: "#/kubernetes" },
    ],
  },
  {
    id: "leftovers-remove-unused-networks",
    title: "Remove Unused lists the network whose app has no containers to go, says why the cluster's and the shop app's stay, and takes it",
    route: `${LEFT}#/networks?view=list`,
    steps: [
      { click: { role: "button", name: "Remove Unused" } },
      { expect: { role: "alertdialog", name: "Remove 1 unused network?" }, text: "No container is on the network, running or stopped." },
      {
        title: "The confirmation lists todo_default to go, and the cluster's network and the shop app's with why they stay",
        run: (ctx) =>
          listed(
            ctx,
            ["todo_default"],
            [
              ["k3d-quayside", "Part of Quayside's Kubernetes cluster, so it stays"],
              ["shop_frontend", "In use by shop-web-1 and shop-api-1, so it stays"],
              ["shop_backend", "In use by"],
            ],
          ),
      },
      { shot: "confirm" },
      { click: { role: "button", name: "Remove 1 Network" } },
      { expectIpc: { cmd: "prune", args: { target: "networks", ids: (ids) => JSON.stringify(ids) === '["todo_default"]' } } },
      { expect: { role: "alertdialog", name: "Removed 1 network" }, timeout: 10_000 },
      { expect: { role: "row", name: /todo_default/ }, count: 0, timeout: 10_000 },
      { expect: { role: "row", name: /k3d-quayside/ } },
      { expect: { role: "button", name: "Remove Unused" }, state: "disabled" },
    ],
  },
  {
    id: "leftovers-remove-cluster-network-warns",
    title: "Removing the cluster's network by hand says the cluster can't start without it",
    route: `${LEFT}#/networks/k3d-quayside`,
    steps: [
      { expect: { text: "Part of Quayside's Kubernetes cluster" } },
      { click: { role: "button", name: "Remove network k3d-quayside" } },
      { expect: { role: "alertdialog", name: "Remove network k3d-quayside?" }, text: "Quayside's Kubernetes cluster uses this network. Without it, the cluster can't start." },
      { shot: "warning" },
      { click: { role: "button", name: "Cancel" } },
      { expect: { role: "alertdialog", name: "Remove network k3d-quayside?" }, count: 0 },
    ],
  },
  {
    id: "leftovers-volumes-anonymous",
    title: "Anonymous volumes show a short name and the container that made them, and Remove Unused takes only the ones nothing uses",
    route: `${LEFT}#/volumes`,
    viewport: { width: 1440, height: 900 },
    steps: [
      { expect: { role: "row", name: /7a3e9c41d2b0/ }, text: "Anonymous, made by registry" },
      { expect: { role: "row", name: /5e1d0c3b8a7f/ }, text: "Anonymous" },
      { expect: { role: "row", name: /todo_db-data/ }, text: "Volume of the app todo · Its app has no containers" },
      { expect: { role: "row", name: /k3d-quayside-server-0-data/ }, text: "Part of Quayside's Kubernetes cluster" },
      { expect: { css: `[title="${MADE}"]` } },
      { shot: "volumes" },
      { click: { role: "button", name: "Remove Unused" } },
      { expect: { role: "alertdialog", name: "Delete 3 unused volumes?" }, text: "No container uses these anonymous volumes. They're deleted with their data, which can't be undone." },
      {
        title: "The confirmation lists the unused anonymous volumes to go, and the registry's, the named ones and the cluster's with why they stay",
        run: (ctx) =>
          listed(
            ctx,
            ["5e1d0c3b8a7f", "c07a58e2b94d", "9f3c1e2d7a5b"],
            [
              ["7a3e9c41d2b0", "In use by registry, so it stays"],
              ["todo_db-data", "Named, so it stays"],
              ["k3d-quayside-server-0-data", "Part of Quayside's Kubernetes cluster, so it stays"],
              ["shop_pgdata", "In use by shop-db-1, so it stays"],
            ],
          ),
      },
      { expect: { css: ".confirm-total" }, text: "Total" },
      { click: { role: "button", name: "Delete 3 Volumes" } },
      { expectIpc: { cmd: "prune", args: { target: "volumes", ids: (ids) => Array.isArray(ids) && ids.length === 3 } } },
      { expect: { role: "alertdialog", name: /^Deleted 3 volumes, freed / }, timeout: 10_000 },
      { expect: { role: "row", name: /5e1d0c3b8a7f/ }, count: 0, timeout: 10_000 },
      { expect: { role: "row", name: /7a3e9c41d2b0/ } },
      { expect: { role: "row", name: /todo_db-data/ } },
    ],
  },
  {
    id: "leftovers-anonymous-volume-page",
    title: "An anonymous volume's page says it's anonymous and links the container that made it",
    route: `${LEFT}#/volumes/${MADE}`,
    steps: [
      { expect: { role: "heading", name: "7a3e9c41d2b0", exact: true } },
      { expect: { text: "Anonymous, made by registry" } },
      { click: { role: "link", name: "registry", exact: true } },
      { expectUrl: /#\/containers\// },
    ],
  },
  {
    id: "leftovers-nothing-to-remove",
    title: "With every custom network in use, Remove Unused has nothing to take",
    route: "#/networks?view=list",
    steps: [
      { expect: { role: "row", name: /shop_backend/ }, text: "Network of the app shop" },
      { expect: { role: "button", name: "Remove Unused" }, state: "disabled" },
    ],
  },
  {
    id: "leftovers-remove-unused-fails",
    title: "When the engine refuses Remove Unused, the failure says which network and why, and the row stays",
    route: `${FAILS}#/networks?view=list`,
    steps: [
      { click: { role: "button", name: "Remove Unused" } },
      { click: { role: "button", name: "Remove 1 Network" } },
      { expect: { role: "alertdialog", name: "Couldn't remove unused networks" }, timeout: 10_000 },
      { expect: { text: "network todo_default has active endpoints" } },
      { shot: "failed" },
      { expect: { role: "row", name: /todo_default/ } },
    ],
  },
];
