// Security review 5 (docs/specs/sec-review-5.md): what Play Kube, agents and the Windows engine's
// setup and pipe check show. Scenarios come from demo/fixtures/features/sec-review-5.ts; the
// refusals agents get are in the Rust tests, since an agent sees them and the window doesn't.

const WINDOWS = "#/windows-containers";
const at = (state) => `?scenario=sec-review-5-${state}&flags=windows-containers${WINDOWS}`;
const reaching = { role: "group", name: "Reaches this computer" };
const plan = { role: "region", name: "What it makes" };
const CARD = { role: "region", name: "What Set Up changes" };
const TIMELINE = { role: "list", name: "Setting up Windows containers" };
const step = (title) => ({ role: "listitem", hasText: title, within: TIMELINE });
const UNTRUSTED = "Quayside didn't use folders others could change";
const MOVED_TO = "C:\\ProgramData\\Quayside Windows Engine.moved-20261228-101500";

/** A pod and a claim that reach the computer only in ways Podman reads and the old check didn't. */
const REVIEW_YAML = `apiVersion: v1
kind: Pod
metadata:
  name: probe
  annotations:
    io.podman.annotations.volumes-from/tools: host-share
spec:
  HostNetwork: true
  containers:
    - name: tools
      image: docker.io/nicolaka/netshoot:v0.17
      resources:
        limits:
          podman.io/device=/dev/sda: 1
---
apiVersion: v1
kind: PersistentVolumeClaim
metadata:
  name: disk
  annotations:
    volume.podman.io/device: /dev/sdb
    volume.podman.io/type: ext4
spec:
  accessModes: [ReadWriteOnce]
  resources:
    requests:
      storage: 1Gi
`;

/** Extra routes for e2e/a11y-demo.mjs. `--only sec-review-5` runs them all. */
export const a11y = [
  { id: "sec-review-5-agent-device", route: "?scenario=sec-review-5-agent-device#/containers", steps: [{ wait: 1200 }], probe: ".mcp-host" },
  { id: "sec-review-5-windows-pipe", route: at("windows-pipe"), steps: [{ wait: 1200 }], probe: ".win-page" },
  {
    id: "sec-review-5-windows-moved",
    route: at("windows-moved"),
    steps: [{ wait: 1200 }, { click: ".win-approval .btn-primary" }, { wait: 7000 }],
    probe: ".win-untrusted",
  },
];

export const flows = [
  {
    id: "kube-play-names-podmans-own-ways-past-a-container",
    title: "Play Kube names each way the YAML reaches the computer as Podman reads it: fields in any case, a device resource, a host-backed claim and Podman's annotations",
    route: "#/pods",
    query: { engine: "podman" },
    steps: [
      { click: { role: "button", name: "Play Kubernetes YAML…" } },
      { fill: { role: "textbox", name: "YAML" }, value: REVIEW_YAML },
      { expect: plan, text: "Pod probe sets hostNetwork: true, which puts it on the host's network instead of its own." },
      { expect: plan, text: "Container tools in Pod probe gets the host's device /dev/sda (resources: podman.io/device=/dev/sda)." },
      { expect: plan, text: "Pod probe gives container tools the volumes of host-share, with any host folders they mount (io.podman.annotations.volumes-from/tools)." },
      { expect: plan, text: "PersistentVolumeClaim disk sets volume.podman.io/device: /dev/sdb, which mounts that from the computer Podman runs on as the volume." },
      { expect: plan, text: "PersistentVolumeClaim disk sets volume.podman.io/type: ext4, which has the computer Podman runs on mount a folder or disk of its own as the volume." },
      { shot: "plan" },
      // Playing it is still your choice.
      { expect: { role: "button", name: "Play", exact: true }, state: "enabled" },
      { click: { role: "button", name: "Play", exact: true } },
      { expectIpc: { cmd: "podman_kube_play", args: { engine: "podman" } } },
    ],
  },
  {
    id: "agent-device-asks-every-time",
    title: "An agent's container with a USB device attached now names the device and is asked every time",
    route: "#/containers",
    scenario: "sec-review-5-agent-device",
    steps: [
      { expect: { role: "alertdialog", name: "Run a container from ghcr.io/esphome/esphome:2025.10.3?" } },
      { expect: { text: "Claude Code" } },
      { expect: { role: "listitem", within: reaching }, count: 1 },
      { expect: reaching, text: "The container gets USB-SERIAL CH340 (COM3) at /dev/ttyUSB0 and can talk to the device directly." },
      { expect: { text: "Quayside asks every time an agent wants to reach this computer past its containers." } },
      { expect: { role: "button", name: "Allow for This Session" }, count: 0 },
      { expect: { role: "button", name: "Allow", exact: true } },
      { shot: "prompt" },
      { axe: { include: "[role=alertdialog]" } },
      { click: { role: "button", name: "Deny" } },
      { expectIpc: { cmd: "mcp_respond", args: { id: 51, decision: "deny" } } },
      { expect: { role: "alertdialog" }, count: 0 },
    ],
  },
  {
    id: "windows-pipe-held-by-another-account",
    title: "When another account serves a pipe by the Windows engine's name, the page and the engine switcher say who, and Quayside sends it nothing",
    route: at("windows-pipe"),
    steps: [
      { expect: { text: /Can't be used: Another account on this computer \(CONTOSO\\eve\) holds \\\\\.\\pipe\\quayside_windows_engine/ } },
      { expect: { text: "Close that program or sign that account out, then start the engine." } },
      { expect: step("Engine service"), text: "Another account on this computer (CONTOSO\\eve) holds its pipe instead of the engine, so Quayside sends it nothing." },
      { expect: step("Docker's Windows engine"), text: "checked against its pinned SHA-256." },
      // Setting up again wouldn't change who holds the pipe, so it isn't offered.
      { expect: CARD, count: 0 },
      { expect: { role: "button", name: "Set Up", exact: true }, count: 0 },
      { expect: { role: "button", name: "Check Again" } },
      { shot: "pipe" },
      { axe: { include: ".win-page" } },
      { click: { role: "button", name: /^Engine / } },
      { expect: { role: "dialog", name: "Container engines" } },
      { expect: { role: "listitem", hasText: "Windows Containers" }, text: "so Quayside sends it nothing" },
    ],
  },
  {
    id: "windows-setup-moves-an-untrusted-data-root-aside",
    title: "Set Up moves aside a data root another account made first, makes a new one, and says what it moved and why",
    route: at("windows-moved"),
    timeout: 90_000,
    steps: [
      { expect: { role: "listitem", within: CARD, hasText: "Keep its images, containers and volumes in" }, text: /A folder there that others can change, or a link, is moved aside first\./ },
      { click: { role: "button", name: "Set Up", exact: true } },
      { expectIpc: { cmd: "windows_engine_setup", args: { hyperv: false } } },
      { expect: { text: UNTRUSTED }, timeout: 20_000 },
      { expect: { css: ".win-untrusted" }, text: "C:\\ProgramData\\Quayside Windows Engine wasn't safe to reuse: its permissions let CONTOSO\\eve in" },
      { expect: { css: ".win-untrusted" }, text: MOVED_TO },
      { expect: step("Engine service"), text: "Running Docker Engine 29.10.2." },
      { shot: "moved" },
      { axe: { include: ".win-page" } },
      { click: { role: "button", name: "Dismiss" } },
      { expect: { text: UNTRUSTED }, count: 0 },
      { expect: step("Engine service"), text: "Running Docker Engine 29.10.2." },
    ],
  },
  {
    id: "windows-moved-small-window",
    title: "What setup moved aside fits the smallest window, in dark",
    route: at("windows-moved"),
    theme: "dark",
    viewport: { width: 960, height: 640 },
    timeout: 90_000,
    steps: [
      { click: { role: "button", name: "Set Up", exact: true } },
      { expect: { text: UNTRUSTED }, timeout: 20_000 },
      {
        run: async ({ page }) => {
          const wide = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
          if (wide > 0) throw new Error(`The page scrolls ${wide}px sideways at 960x640`);
        },
        title: "Nothing scrolls sideways",
      },
      { shot: "moved-small-dark" },
    ],
  },
];
