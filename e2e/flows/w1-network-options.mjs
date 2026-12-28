// Creating a network with options (docs/specs/w1-network-options.md): flows over the demo, and the
// states the accessibility audit visits. Scenarios come from demo/fixtures/features/w1-network-options.ts.

const NETWORKS = "#/networks";
const CREATE = "#/networks?create=1";
const at = (scenario, route = CREATE) => `?scenario=w1-network-options-${scenario}${route}`;
const dialog = { role: "dialog", name: "Create a Network" };
const field = (name) => ({ role: "textbox", name, exact: true, within: dialog });
const button = (name) => ({ role: "button", name, exact: true, within: dialog });
const suggest = button("Suggest a Free Subnet");
const create = button("Create Network");
const inUse = { role: "button", name: /^In use here/, within: dialog };
const used = { role: "table", name: "Subnets in use" };
const usedRow = (prefix) => ({ role: "row", hasText: prefix, within: used });

/** Extra routes for e2e/a11y-demo.mjs. `--only network-create` runs them all. */
export const a11y = [
  { id: "network-create", route: at("vpn"), steps: [{ wait: 600 }, { click: { role: "button", name: "Suggest a Free Subnet" } }, { click: { role: "button", name: /^In use here/ } }, { wait: 300 }], probe: "[role=dialog]" },
  {
    id: "network-create-errors",
    route: CREATE,
    steps: [{ wait: 600 }, { fill: { role: "textbox", name: "Name", value: "bridge" } }, { fill: { role: "textbox", name: "Subnet", value: "172.21.4.9/24" } }, { fill: { role: "textbox", name: "Gateway", value: "10.0.0.1" } }, { wait: 200 }],
    probe: "[role=dialog]",
  },
  { id: "network-create-ipv6", route: CREATE, steps: [{ wait: 600 }, { focus: "input[name=network-ipv6]" }, { press: "Space" }, { click: { role: "button", name: "Suggest", exact: true } }, { wait: 300 }], probe: "[role=dialog]" },
  { id: "network-create-linux", route: `?os=linux${CREATE}`, steps: [{ wait: 600 }, { click: { role: "radio", name: "Macvlan" } }, { click: { role: "button", name: "Use wlp2s0's Network" } }, { wait: 300 }], probe: "[role=dialog]" },
  { id: "network-create-swarm", route: `?os=linux&scenario=w1-network-options-swarm${CREATE}`, steps: [{ wait: 600 }, { click: { role: "radio", name: "Overlay" } }, { wait: 200 }] },
  { id: "network-create-mac", route: `?os=mac${CREATE}`, steps: [{ wait: 600 }] },
  { id: "network-create-error", route: at("error"), steps: [{ wait: 600 }, { fill: { role: "textbox", name: "Name", value: "payments" } }, { click: "[role=dialog] button[type=submit]" }, { wait: 400 }] },
  { id: "network-create-unread", route: at("unread"), steps: [{ wait: 600 }] },
];

export const flows = [
  {
    id: "network-create-suggest",
    title: "Create a network on a free subnet that Suggest picks clear of other networks, this computer's routes and its VPN, then open it",
    route: NETWORKS,
    scenario: "w1-network-options-vpn",
    steps: [
      { click: { role: "button", name: "Create Network" } },
      { expect: dialog },
      { expect: field("Name"), state: "focused" },
      // The dialog reads what's in use as it opens, so Suggest answers from it at once.
      { expectIpc: { cmd: "network_space", args: { engine: "wslc" } } },
      { type: "payments", into: field("Name") },
      { click: suggest },
      { expectIpc: { cmd: "network_suggest_subnet", args: { engine: "wslc", family: "ipv4", prefix: null } } },
      // 172.20 and 172.21 are the shop app's networks; 172.22 is the first block nothing uses.
      { expect: field("Subnet"), value: "172.22.0.0/24" },
      { expect: { role: "status", within: dialog }, text: "Nothing here uses 172.22.0.0/24: checked 3 networks and 5 routes, including GlobalProtect's, in under a millisecond." },
      { click: inUse },
      { expect: inUse, state: "expanded" },
      { expect: usedRow("172.24.0.0/13"), text: "Route through Ethernet 3" },
      { expect: usedRow("172.24.0.0/13"), text: "GlobalProtect VPN" },
      { expect: usedRow("172.21.0.0/16"), text: "Network shop_backend" },
      { expect: usedRow("172.19.0.0/20"), text: "vEthernet (WSL (Hyper-V firewall))" },
      { shot: "suggested" },
      { axe: { include: "[role=dialog]" } },
      { type: "172.22.0.1", into: field("Gateway") },
      { type: "172.22.0.128/25", into: field("IP range") },
      { press: "Space", on: { role: "checkbox", name: /^Internal only/, within: dialog } },
      { click: button("Add Label") },
      { type: "com.example.team", into: field("Label name") },
      { type: "payments", into: field("Label value") },
      { click: create },
      {
        expectIpc: {
          cmd: "network_create",
          args: {
            engine: "wslc",
            spec: (s) =>
              s.name === "payments" &&
              s.driver === "bridge" &&
              s.subnet === "172.22.0.0/24" &&
              s.gateway === "172.22.0.1" &&
              s.ipRange === "172.22.0.128/25" &&
              s.internal === true &&
              s.ipv6 === false &&
              s.labels.length === 1 &&
              s.labels[0].key === "com.example.team" &&
              s.labels[0].value === "payments",
          },
        },
      },
      { expect: dialog, state: "hidden" },
      { expectUrl: /^#\/networks$/ },
      { expect: { role: "alertdialog", name: "Created network payments" } },
      { click: { role: "link", name: /^payments/ } },
      { expectUrl: "#/networks/payments" },
      { expect: { text: "172.22.0.0/24" } },
      { shot: "created" },
    ],
  },
  {
    id: "network-create-vpn-warning",
    title: "A subnet a VPN route covers is a warning, said with the VPN's name, and the address strip marks it",
    route: CREATE,
    scenario: "w1-network-options-vpn",
    steps: [
      { expect: dialog },
      { type: "172.25.0.0/24", into: field("Subnet") },
      { expect: { text: "Overlaps 172.24.0.0/13, a route through GlobalProtect. Containers on this network can't reach addresses in it.", within: dialog } },
      { expect: field("Subnet"), attr: { "aria-invalid": null } },
      { click: inUse },
      { expect: { css: ".netc-cell[data-yours]" }, count: 1 },
      { expect: { css: ".netc-cell[data-yours]" }, attr: { "data-state": "vpn" } },
      { shot: "vpn" },
    ],
  },
  {
    id: "network-create-fixes",
    title: "Fields are checked as you type, one press fixes what can be fixed, and Create goes to the first field still wrong",
    route: CREATE,
    steps: [
      { expect: dialog },
      { type: "bridge", into: field("Name") },
      { expect: { text: "There's already a network named bridge.", within: dialog } },
      { fill: field("Name"), value: "billing" },
      { type: "10.231.9.5/24", into: field("Subnet") },
      { expect: { text: "A subnet starts at its first address: use 10.231.9.0/24.", within: dialog } },
      { click: button("Use 10.231.9.0/24") },
      { expect: field("Subnet"), value: "10.231.9.0/24" },
      { type: "10.231.9.0", into: field("Gateway") },
      { expect: { text: "10.231.9.0 is the subnet's own address. Use one after it, like 10.231.9.1.", within: dialog } },
      { click: button("Use 10.231.9.1") },
      { expect: field("Gateway"), value: "10.231.9.1" },
      { type: "10.232.0.0/25", into: field("IP range") },
      { expect: { text: "The IP range has to be inside 10.231.9.0/24.", within: dialog } },
      { fill: field("IP range"), value: "" },
      { fill: field("Subnet"), value: "172.21.4.0/24" },
      { expect: { text: "shop_backend already uses 172.21.0.0/16. Choose another subnet, or use Suggest.", within: dialog } },
      { shot: "errors" },
      { click: create },
      { expectIpc: { cmd: "network_create", count: 0 } },
      { expect: field("Subnet"), state: "focused" },
      { click: suggest },
      { expect: field("Subnet"), value: "172.22.0.0/24" },
      { expect: { text: "already uses", within: dialog }, count: 0 },
      // The gateway was inside the old subnet only, so it's cleared rather than left wrong.
      { expect: field("Gateway"), value: "" },
    ],
  },
  {
    id: "network-create-wslc",
    title: "On WSL Containers, the drivers, DNS servers and Attachable it can't do are off with the reason, and IPv6 takes the one subnet",
    route: CREATE,
    steps: [
      { expect: dialog },
      { expect: { role: "radio", name: "Bridge", within: dialog }, state: "checked" },
      { expect: { role: "radio", name: "Macvlan", within: dialog }, state: "disabled" },
      { expect: { role: "radio", name: "Overlay", within: dialog }, state: "disabled" },
      { expect: { text: "Macvlan, IPvlan and Overlay: WSL Containers makes bridge networks only.", within: dialog } },
      { expect: field("DNS servers"), state: "disabled" },
      { expect: { text: "WSL Containers sets DNS servers for each container rather than each network.", within: dialog } },
      { expect: { role: "checkbox", name: /^Attachable/, within: dialog }, state: "disabled" },
      { press: "Space", on: { role: "checkbox", name: /^IPv6/, within: dialog } },
      { expect: field("Subnet"), state: "disabled" },
      { expect: field("Gateway"), state: "disabled" },
      { expect: { text: "WSL Containers takes one subnet per network, so with IPv6 on, it picks the IPv4 subnet itself.", within: dialog } },
      { type: "v6-only", into: field("Name") },
      { click: create },
      { expect: { text: "WSL Containers needs an IPv6 subnet for an IPv6 network. Enter one, or use Suggest.", within: dialog } },
      { expectIpc: { cmd: "network_create", count: 0 } },
      { click: button("Suggest") },
      { expectIpc: { cmd: "network_suggest_subnet", args: { family: "ipv6" } } },
      { expect: field("IPv6 subnet"), value: "fd3c:9a1e:7f04::/64" },
      { shot: "ipv6" },
      { click: create },
      { expectIpc: { cmd: "network_create", args: { spec: (s) => s.ipv6 && s.ipv6Subnet === "fd3c:9a1e:7f04::/64" && s.subnet === null } } },
      { expect: dialog, state: "hidden" },
    ],
  },
  {
    id: "network-create-macvlan",
    title: "On Linux, put containers on the LAN: on Wi-Fi the dialog points from macvlan to IPvlan, and Use Its Network fills the subnet, router and a range at the top",
    route: CREATE,
    os: "linux",
    steps: [
      { expect: dialog },
      { click: { role: "radio", name: "Macvlan", within: dialog } },
      { expect: { role: "radio", name: "Macvlan", within: dialog }, state: "checked" },
      { expect: field("Parent interface"), value: "wlp2s0" },
      // Access points drop frames from MAC addresses that didn't connect, and macvlan gives each container its own.
      { expect: { text: "wlp2s0 is Wi-Fi. Access points drop traffic from MAC addresses that didn't connect to them", within: dialog } },
      { fill: field("Parent interface"), value: "enp3s0" },
      { expect: { text: "wlp2s0 is Wi-Fi.", within: dialog }, count: 0 },
      { expect: { text: "enp3s0 is on 10.10.0.0/24.", within: dialog } },
      { fill: field("Parent interface"), value: "wlp2s0" },
      { shot: "wifi" },
      { click: button("Use IPvlan") },
      { expect: { role: "radio", name: "IPvlan", within: dialog }, state: "checked" },
      { expect: { text: "wlp2s0 is on 192.168.1.0/24, with its router at 192.168.1.1.", within: dialog } },
      // Suggest is for private bridges; a LAN network takes the LAN's own subnet.
      { expect: suggest, count: 0 },
      { click: button("Use wlp2s0's Network") },
      { expect: field("Subnet"), value: "192.168.1.0/24" },
      { expect: field("Gateway"), value: "192.168.1.1" },
      { expect: field("IP range"), value: "192.168.1.224/27" },
      { expect: { text: "Overlaps 192.168.1.0/24", within: dialog }, count: 0 },
      { expect: { text: "Pick a range your router doesn't hand out, so no two devices get the same address.", within: dialog } },
      { type: "lan", into: field("Name") },
      { shot: "ipvlan" },
      { axe: { include: "[role=dialog]" } },
      { click: create },
      {
        expectIpc: {
          cmd: "network_create",
          args: { engine: "docker", spec: (s) => s.driver === "ipvlan" && s.parent === "wlp2s0" && s.subnet === "192.168.1.0/24" && s.gateway === "192.168.1.1" && s.ipRange === "192.168.1.224/27" },
        },
      },
    ],
  },
  {
    id: "network-create-overlay",
    title: "Docker Engine in a Swarm offers overlay networks, and only they take Attachable",
    route: CREATE,
    os: "linux",
    scenario: "w1-network-options-swarm",
    steps: [
      { expect: dialog },
      { expect: { role: "checkbox", name: /^Attachable/, within: dialog }, state: "disabled" },
      { expect: { text: "Only overlay networks need it. Containers can join the other kinds without it.", within: dialog } },
      { click: { role: "radio", name: "Overlay", within: dialog } },
      { expect: { role: "checkbox", name: /^Attachable/, within: dialog }, state: "enabled" },
      { press: "Space", on: { role: "checkbox", name: /^Attachable/, within: dialog } },
      { type: "mesh", into: field("Name") },
      { click: create },
      { expectIpc: { cmd: "network_create", args: { spec: (s) => s.driver === "overlay" && s.attachable === true } } },
    ],
  },
  {
    id: "network-create-no-swarm",
    title: "Without a Swarm, Docker Engine's overlay driver is off with the way to start one",
    route: CREATE,
    os: "linux",
    steps: [
      { expect: dialog },
      { expect: { role: "radio", name: "Overlay", within: dialog }, state: "disabled" },
      { expect: { text: "Overlay: Overlay networks span the computers in a Docker Swarm, and this Docker Engine isn't in one. docker swarm init starts one.", within: dialog } },
      { expect: { role: "radio", name: "Macvlan", within: dialog }, state: "enabled" },
    ],
  },
  {
    id: "network-create-podman-dns",
    title: "Podman takes DNS servers for a network, up to three",
    route: NETWORKS,
    os: "linux",
    steps: [
      { press: "Control+K" },
      { type: "Switch to Podman", into: { role: "searchbox", name: "Search commands" } },
      { click: { role: "menuitem", name: "Switch to Podman" } },
      { go: CREATE },
      { expect: dialog },
      { expect: { text: "On Podman", within: dialog } },
      { expect: field("DNS servers"), state: "enabled" },
      // Rootless Podman can't reach the LAN, which the dialog says rather than offering macvlan.
      { expect: { role: "radio", name: "Macvlan", within: dialog }, state: "disabled" },
      { expect: { text: "Rootless Podman can't reach this computer's network interfaces", within: dialog } },
      { type: "lookups", into: field("Name") },
      { type: "1.1.1.1, 9.9.9.9, 8.8.8.8, 1.0.0.1", into: field("DNS servers") },
      { expect: { text: "Containers use at most 3 DNS servers.", within: dialog } },
      { fill: field("DNS servers"), value: "1.1.1.1, 9.9.9.9" },
      { click: create },
      { expectIpc: { cmd: "network_create", args: { engine: "podman", spec: (s) => s.dns.join(" ") === "1.1.1.1 9.9.9.9" } } },
    ],
  },
  {
    id: "network-create-apple",
    title: "Apple's containers pick the gateway and always give IPv6, so the dialog says so",
    route: CREATE,
    os: "mac",
    steps: [
      { expect: dialog },
      { expect: { text: "On Apple Containers", within: dialog } },
      { expect: field("Gateway"), state: "disabled" },
      { expect: { text: "Apple's containers choose the gateway and each container's address themselves.", within: dialog } },
      { expect: { role: "checkbox", name: /^IPv6/, within: dialog }, state: "checked" },
      { expect: { role: "checkbox", name: /^IPv6/, within: dialog }, state: "disabled" },
      { expect: field("IPv6 subnet") },
      { wait: 400 },
      { shot: "apple" },
      { expect: dialog },
    ],
  },
  {
    id: "network-create-error",
    title: "When the engine refuses the network, the dialog says why and keeps what you entered",
    route: CREATE,
    scenario: "w1-network-options-error",
    steps: [
      { expect: dialog },
      { type: "payments", into: field("Name") },
      { click: suggest },
      { expect: field("Subnet"), value: "172.22.0.0/24" },
      { click: create },
      { expect: { role: "alert", within: dialog }, text: "The network wasn't created" },
      { expect: { role: "alert", within: dialog }, text: "Another network already uses addresses in 172.22.0.0/24. Suggest a Free Subnet finds one nothing uses." },
      { expect: field("Name"), value: "payments" },
      { shot: "error" },
    ],
  },
  {
    id: "network-create-unread",
    title: "When the engine's networks can't be read, the dialog says Suggest only avoids this computer's routes",
    route: CREATE,
    scenario: "w1-network-options-unread",
    steps: [
      { expect: dialog },
      { expect: { text: "Couldn't read the networks on WSL Containers, so Suggest only avoids this computer's routes: WSL Containers didn't answer within 30 seconds.", within: dialog } },
      { click: suggest },
      { expect: field("Subnet"), value: "172.20.0.0/24" },
    ],
  },
  {
    id: "network-create-palette",
    title: "Open Create a Network from the command palette, and Escape closes it",
    route: "#/containers",
    steps: [
      { press: "Control+K" },
      { type: "create a network", into: { role: "searchbox", name: "Search commands" } },
      { click: { role: "menuitem", name: "Create a Network…" } },
      { expectUrl: CREATE },
      { expect: dialog },
      { press: "Escape" },
      { expect: dialog, state: "hidden" },
      { expectUrl: /^#\/networks$/ },
    ],
  },
  {
    id: "network-create-small-window-dark",
    title: "The dialog fits the smallest window in dark mode and scrolls inside itself",
    route: CREATE,
    scenario: "w1-network-options-vpn",
    theme: "dark",
    viewport: { width: 960, height: 640 },
    steps: [
      { expect: dialog },
      { click: suggest },
      { click: inUse },
      { shot: "small-dark" },
      { axe: { include: "[role=dialog]" } },
      { run: ({ page }) => page.getByRole("button", { name: "Create Network", exact: true }).last().scrollIntoViewIfNeeded(), title: "Scroll to Create Network" },
      { expect: create, state: "visible" },
      { shot: "small-dark-end" },
    ],
  },
];
