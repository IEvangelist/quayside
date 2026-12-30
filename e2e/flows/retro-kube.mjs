// The cluster's status without wsl.exe or needless polling, and Kubernetes apps read when their pods
// change (docs/specs/retro-0.12.md#retro-kube): end-to-end flows over the demo. Scenarios come from
// demo/fixtures/features/retro-kube.ts.

const APP = "#/apps/k8s/shop/shop?tab=workloads";
const OLD_POD = "web-7d9f8c6b5-x2k4q";
const NEW_POD = "web-5c4b3a2d1-r7t8y";
const pods = { role: "list", name: "Pods of web" };

export const flows = [
  {
    id: "retro-kube-rollout",
    title: "A Kubernetes app's page shows a rollout's new pod when its pods change, without being refreshed",
    route: APP,
    scenario: "retro-kube-rollout",
    steps: [
      { expect: { role: "listitem", hasText: OLD_POD, within: pods } },
      // One watch of the namespace's pods for the page, besides its first read.
      { expectIpc: { cmd: "kube_apps_watch", args: { context: "kind-quayside", namespace: "shop" }, count: 1 } },
      { expectIpc: { cmd: "kube_apps", count: 1 } },
      // The watch says the pods changed 4 seconds in; the page reads them 15 seconds after its last read.
      { expect: { role: "listitem", hasText: NEW_POD, within: pods }, timeout: 25_000 },
      { expect: { role: "listitem", hasText: OLD_POD, within: pods }, count: 0 },
      { expectIpc: { cmd: "kube_apps", count: 2 } },
      { shot: "rolled-out" },
    ],
  },
  {
    id: "retro-kube-no-watch",
    title: "When Quayside can't watch a context's pods, an app's page reads on its timer and still shows the rollout",
    route: APP,
    scenario: "retro-kube-no-watch",
    steps: [
      { expect: { role: "listitem", hasText: OLD_POD, within: pods } },
      { expectIpc: { cmd: "kube_apps_watch", args: { namespace: "shop" } } },
      // Without a watch, every 20 seconds.
      { expect: { role: "listitem", hasText: NEW_POD, within: pods }, timeout: 30_000 },
      { expectIpc: { cmd: "kube_apps", count: 2 } },
    ],
  },
  {
    id: "retro-kube-image-menu",
    title: "An image's menu offers Load into Quayside's Cluster while the cluster runs, from a status read once since startup",
    route: "#/images",
    steps: [
      { expect: { role: "button", name: "More actions for postgres:17-alpine" } },
      // Read once, as the palette's commands load after startup. The page itself reads nothing.
      { expectIpc: { cmd: "kube_cluster_status", count: 1 } },
      { click: { role: "button", name: "More actions for postgres:17-alpine" } },
      { expect: { role: "menuitem", name: "Load into Quayside's Cluster" } },
      // Fresh, so opening the menu reads nothing more; one more than 5 minutes old is read as the menu opens.
      { expectIpc: { cmd: "kube_cluster_status", count: 0 } },
      { shot: "menu" },
      { press: "Escape" },
      { click: { role: "button", name: "More actions for shop-api:latest" } },
      { expect: { role: "menuitem", name: "Load into Quayside's Cluster" } },
      { expectIpc: { cmd: "kube_cluster_status", count: 0 } },
    ],
  },
];
