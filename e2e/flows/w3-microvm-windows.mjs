// microVM sandboxes on Windows (docs/specs/w3-microvm-windows.md): journeys for the flow runner
// (e2e/flows.mjs) and extra routes for the accessibility audit (e2e/a11y-demo.mjs).
//
// Fixtures are demo/fixtures/features/w3-microvm-windows.ts, over the sandboxes in
// demo/fixtures/sandboxes.ts. In w3-microvm-windows, microVMs are ready on Windows: pr-review
// (9b1f0c7e) reads a pull request at /work with only github.com, running, and claude-vm (4e2d77aa)
// is Claude Code in a microVM, stopped, with one snapshot. Docker Engine has gVisor checked, so New
// Sandbox offers both kernels. The -setup, -whp-off and -mismatch scenarios start before setup; -off
// has pr-review with the flag off.

const FLAG = ["microvm-sandboxes"];
const PR = "9b1f0c7e";
const CLAUDE = "4e2d77aa";
const NEEDS = { role: "list", name: "What microVM sandboxes need" };
const need = (name) => ({ role: "listitem", hasText: name, within: NEEDS });
const HYPERVISOR = need("Windows Hypervisor Platform");
const RUNTIME = need("NVX runtime");
const row = (name) => ({ role: "listitem", hasText: name, within: { role: "list", name: "Sandboxes", exact: true } });
const startCard = (name) => ({ css: ".sandbox-starts .choice", hasText: name });
const KERNEL = { role: "radiogroup", name: "Runtime" };
const MICROVM = { role: "radio", name: "OpenVMM microVM", within: KERNEL };
const confirmNamed = (name) => ({ role: "alertdialog", name });

/** Fails unless none of these scroll sideways. */
const nothingScrollsSideways = (selector) => ({
  run: async ({ page }) => {
    const wide = await page.evaluate(
      (css) => [...document.querySelectorAll(css)].filter((el) => el.scrollWidth > el.clientWidth + 1).map((el) => el.className),
      selector,
    );
    if (wide.length) throw new Error(`These scroll sideways: ${wide.join(", ")}`);
  },
  title: "Nothing scrolls sideways",
});

export const flows = [
  {
    id: "microvm-first-use",
    title: "Set up microVMs the first time: turn on Windows Hypervisor Platform after reading what it takes, then a restart is offered, asked first",
    route: "#/sandboxes",
    scenario: "w3-microvm-windows-whp-off",
    flags: FLAG,
    steps: [
      { expect: { role: "heading", name: "microVMs" } },
      { expect: HYPERVISOR, text: "Off" },
      { expect: HYPERVISOR, text: "Turning it on takes administrator rights and a restart." },
      { expect: RUNTIME, text: "Not downloaded" },
      { shot: "off" },
      { click: { role: "button", name: "Turn On…" } },
      { expect: confirmNamed("Turn on Windows Hypervisor Platform?") },
      { expect: confirmNamed("Turn on Windows Hypervisor Platform?"), text: "Windows asks for administrator rights" },
      { expect: confirmNamed("Turn on Windows Hypervisor Platform?"), text: "Quayside doesn't restart it for you." },
      { shot: "asks" },
      { click: { role: "button", name: "Cancel", within: { role: "alertdialog" } } },
      { expectIpc: { cmd: "microvm_enable_hypervisor", count: 0 } },
      { click: { role: "button", name: "Turn On…" } },
      { click: { role: "button", name: "Turn On", exact: true, within: { role: "alertdialog" } } },
      { expectIpc: { cmd: "microvm_enable_hypervisor" } },
      { expect: HYPERVISOR, text: "Needs a restart", timeout: 8_000 },
      { expect: { role: "alertdialog", name: "Windows Hypervisor Platform is on" } },
      { click: { role: "button", name: "Restart Windows…" } },
      { expect: confirmNamed("Restart Windows now?"), text: "Save your work in other apps first." },
      { click: { role: "button", name: "Cancel", within: { role: "alertdialog", name: "Restart Windows now?" } } },
      { expectIpc: { cmd: "host_restart", count: 0 } },
    ],
  },
  {
    id: "microvm-download",
    title: "Download the pinned runtime: its size first, progress in Activity, then New Sandbox offers OpenVMM microVM",
    route: "#/sandboxes",
    scenario: "w3-microvm-windows-setup",
    flags: FLAG,
    steps: [
      { expect: HYPERVISOR, text: "Ready" },
      { expect: RUNTIME, text: "A 69 MB download from GitHub; each file is checked against the SHA-256 Quayside pins." },
      { expect: { text: "It needs both of these." } },
      { click: { role: "button", name: "Download", exact: true } },
      { expect: confirmNamed("Download the microVM runtime?"), text: /A one-time 69 MB download of NVX v0\.1\.0-dev\.e5d6ef54c000 from GitHub/ },
      { click: { role: "button", name: "Download", exact: true, within: { role: "alertdialog" } } },
      { expectIpc: { cmd: "microvm_install", args: { jobId: /^[0-9a-f-]{36}$/ } } },
      { expect: { role: "progressbar", name: "Downloading the microVM runtime" } },
      { expect: RUNTIME, text: "Downloading" },
      { shot: "downloading" },
      { expect: RUNTIME, text: "Downloaded", timeout: 15_000 },
      { expect: RUNTIME, text: /134 MB in Quayside's data folder|MB in Quayside's data folder/ },
      { expect: { text: /^Ready\. In New Sandbox, choose OpenVMM microVM as the kernel/ } },
      { shot: "ready" },
      { click: { role: "button", name: "New Sandbox" } },
      { click: { role: "button", name: "Next" } },
      { expect: MICROVM },
    ],
  },
  {
    id: "microvm-sandbox",
    title: "On WSL Containers, which can't isolate, make an empty sandbox in a microVM with 4 CPUs and a 32 GB disk, review it, start it and open its terminal",
    route: "#/sandboxes",
    scenario: "w3-microvm-windows",
    flags: FLAG,
    steps: [
      { expect: { text: "WSL Containers can't run sandboxes here" } },
      { expect: { text: /^Ready\. In New Sandbox/ } },
      { click: { role: "button", name: "New Sandbox" } },
      { click: { role: "button", name: "Next" } },
      { expect: { role: "dialog", name: "New Sandbox" } },
      { expect: { role: "radio", within: KERNEL }, count: 1 },
      { expect: MICROVM, state: "checked" },
      { expect: { role: "dialog", name: "New Sandbox" }, text: "In a microVM on this PC." },
      { expect: { role: "textbox", name: "Image" }, value: "nvx/ubuntu:26.04.1@v0.1.0-dev.e5d6ef54c000" },
      { expect: { role: "textbox", name: "Image" }, state: "readonly" },
      { expect: { text: "A microVM starts from NVX's Ubuntu 26.04.1 with Linux 7.3.7, and keeps what it writes on a disk of its own." } },
      { fill: { role: "textbox", name: "Name" }, value: "scratch-vm" },
      { click: { role: "button", name: "More: ports, its machine and folders" } },
      { expect: { role: "textbox", name: "Swap (MB)" }, count: 0 },
      { click: { role: "radio", name: "4", exact: true, within: { role: "radiogroup", name: "CPUs" } } },
      { fill: { role: "textbox", name: "Memory (MB)" }, value: "4096" },
      { fill: { role: "textbox", name: "Disk (GB)" }, value: "300" },
      { click: { role: "button", name: "Review" } },
      { expect: { text: "A microVM's disk runs from 1 to 256 GB." } },
      { expectIpc: { cmd: "sandbox_create", count: 0 } },
      { fill: { role: "textbox", name: "Disk (GB)" }, value: "32" },
      { shot: "details" },
      { click: { role: "button", name: "Review" } },
      {
        expectIpc: {
          cmd: "sandbox_create",
          args: {
            sandbox: (s) => s.microvm?.diskGb === 32 && s.runtime === null && s.image === "" && s.limits.cpus === 4 && s.limits.memoryMb === 4096 && s.limits.swapMb === undefined && s.network.mode === "off",
          },
        },
      },
      { expect: { role: "dialog", name: "Review scratch-vm" }, text: "nvx/ubuntu:26.04.1@v0.1.0-dev.e5d6ef54c000 in its own microVM." },
      { expect: { role: "dialog", name: "Review scratch-vm" }, text: "Runs in a microVM of its own on Windows Hypervisor Platform, with NVX's Linux 7.3.7 kernel and Ubuntu 26.04.1, apart from every container engine." },
      { expect: { role: "dialog", name: "Review scratch-vm" }, text: "No network: its VM has no network device, so it can't reach the internet, this computer or anything else." },
      { expect: { role: "dialog", name: "Review scratch-vm" }, text: "It has 4 CPUs, 4 GB of memory and a 32 GB disk of its own." },
      { shot: "review" },
      { click: { role: "button", name: "Approve and Start" } },
      { expectIpc: { cmd: "sandbox_start", args: { approve: /^[0-9a-f]{32}$/ } } },
      { expect: { role: "dialog", name: "Started scratch-vm" }, timeout: 10_000 },
      { expect: { role: "list", name: "Starting scratch-vm" }, text: /Make its disk[\s\S]*Boot its microVM/ },
      { expect: { role: "list", name: "Starting scratch-vm" }, text: /^(?![\s\S]*Pull )/ },
      { shot: "started" },
      { click: { role: "button", name: "Open Terminal" } },
      { expectUrl: /#\/sandboxes\/[0-9a-f]{8}\?tab=terminal$/ },
      { expectIpc: { cmd: "sandbox_terminal_open", args: { agent: false } } },
      { go: "#/sandboxes" },
      { expect: row("scratch-vm"), text: "OpenVMM microVM" },
      { expect: row("scratch-vm"), text: "4 CPUs, 4 GB memory, 32 GB disk" },
      { expect: row("scratch-vm"), text: "Running" },
    ],
  },
  {
    id: "microvm-agent",
    title: "On Docker Engine with gVisor, switching Claude Code to a microVM installs Node.js first through nodejs.org, and Aider isn't offered one, with the reason",
    route: "#/sandboxes",
    scenario: "w3-microvm-windows",
    flags: FLAG,
    query: { engine: "docker" },
    steps: [
      { click: { role: "button", name: "New Sandbox" } },
      { click: startCard("Claude Code") },
      { click: { role: "button", name: "Next" } },
      { expect: { role: "radio", name: "gVisor (runsc)", within: KERNEL }, state: "checked" },
      { expect: { role: "textbox", name: "Install command" }, value: "npm install -g @anthropic-ai/claude-code" },
      { click: MICROVM },
      { expect: { role: "textbox", name: "Install command" }, value: /^set -e; mkdir -p "\$HOME\/\.local".*nodejs\.org\/dist\/v22\.24\.0\/.*sha256sum -c -.*npm install -g @anthropic-ai\/claude-code$/ },
      { expect: { role: "textbox", name: "Allowed hosts" }, value: "api.anthropic.com\nregistry.npmjs.org\ngithub.com\nnodejs.org" },
      // Back to gVisor, the preset's own install and hosts come back.
      { click: { role: "radio", name: "gVisor (runsc)", within: KERNEL } },
      { expect: { role: "textbox", name: "Install command" }, value: "npm install -g @anthropic-ai/claude-code" },
      { expect: { role: "textbox", name: "Allowed hosts" }, value: "api.anthropic.com\nregistry.npmjs.org\ngithub.com" },
      { click: MICROVM },
      { fill: { role: "textbox", name: "Name" }, value: "claude-vm-2" },
      { click: { role: "button", name: "Review" } },
      {
        expectIpc: {
          cmd: "sandbox_create",
          args: {
            sandbox: (s) =>
              s.microvm &&
              s.preset === "claude-code" &&
              s.keys.join() === "ANTHROPIC_API_KEY" &&
              s.install.includes("sha256sum -c -") &&
              s.network.hosts.some((h) => h === "nodejs.org") &&
              s.limits.memoryMb === 4096 &&
              s.limits.pids === undefined,
          },
        },
      },
      { expect: { role: "dialog", name: "Review claude-vm-2" }, text: "through Quayside's proxy on this computer" },
      { expect: { role: "dialog", name: "Review claude-vm-2" }, text: "Gets ANTHROPIC_API_KEY from Windows Credential Manager in its environment" },
      { click: { role: "button", name: "Approve and Start" } },
      { expect: { role: "dialog", name: "Started claude-vm-2" }, timeout: 12_000 },
      { expect: { role: "list", name: "Starting claude-vm-2" }, text: /Start its egress proxy[\s\S]*Boot its microVM[\s\S]*Install Claude Code/ },
      { click: { role: "button", name: "Done", exact: true } },
      { click: { role: "button", name: "New Sandbox" } },
      { click: startCard("Aider") },
      { click: { role: "button", name: "Next" } },
      { expect: MICROVM, count: 0 },
      { expect: { text: "OpenVMM microVM isn't offered: Aider installs with pip, and a microVM's Ubuntu has no Python." } },
    ],
  },
  {
    id: "microvm-detail",
    title: "A running microVM's page: its kernel, machine, disk and boot time; new CPUs wait for its next start; a snapshot waits until it's stopped",
    route: `#/sandboxes/${PR}`,
    scenario: "w3-microvm-windows",
    flags: FLAG,
    steps: [
      { expect: { role: "heading", name: "pr-review" } },
      { expect: { text: "Booted in 0.9 s" } },
      { expect: { text: "Linux 7.3.7, in its own microVM" } },
      { expect: { text: "2 CPUs, 2 GB memory, 16 GB disk" } },
      { expect: { text: "214 MB written of 16 GB" } },
      { shot: "detail" },
      { click: { role: "tab", name: "Ports and Limits" } },
      { expect: { role: "heading", name: "Its Machine" } },
      { expect: { role: "radio", name: "2", exact: true, within: { role: "radiogroup", name: "CPUs" } }, state: "checked" },
      { click: { role: "radio", name: "4", exact: true, within: { role: "radiogroup", name: "CPUs" } } },
      { click: { role: "button", name: "Apply", exact: true } },
      { expectIpc: { cmd: "sandbox_limits_set", args: { id: PR, limits: (l) => l.cpus === 4 && l.swapMb === undefined } } },
      { expect: { text: "It takes these when it next starts" } },
      { shot: "machine" },
      { click: { role: "tab", name: /^Snapshots/ } },
      { expect: { role: "button", name: "Take Snapshot…" }, state: "disabled" },
      { expect: { text: "Stop pr-review to take a snapshot: a microVM's is a copy of its disk, taken while it's off." } },
      { click: { role: "button", name: "Stop", exact: true } },
      { expectIpc: { cmd: "sandbox_stop", args: { id: PR } } },
      { expect: { role: "button", name: "Take Snapshot…" }, state: "enabled" },
      { click: { role: "button", name: "Take Snapshot…" } },
      { expect: { role: "dialog", name: "Take a Snapshot of pr-review" }, text: "Copies its disk, only what's written to it." },
      { fill: { role: "textbox", name: "Note" }, value: "Before the second review" },
      { click: { role: "button", name: "Take Snapshot", exact: true } },
      { expectIpc: { cmd: "sandbox_snapshot_take", args: { id: PR, note: "Before the second review" } } },
      { expect: { role: "listitem", hasText: "Snapshot 1", within: { role: "list", name: "Snapshots of pr-review" } }, timeout: 8_000 },
    ],
  },
  {
    id: "microvm-restore",
    title: "Restoring a stopped microVM's snapshot puts its disk back and starts it",
    route: `#/sandboxes/${CLAUDE}?tab=snapshots`,
    scenario: "w3-microvm-windows",
    flags: FLAG,
    steps: [
      { expect: { role: "listitem", hasText: "Before the agent ran", within: { role: "list", name: "Snapshots of claude-vm" } } },
      { click: { role: "button", name: "Restore…" } },
      { expect: confirmNamed("Restore claude-vm to snapshot 1?"), text: "Quayside puts its disk back as the snapshot has it, then starts it." },
      { click: { role: "button", name: "Restore", exact: true, within: { role: "alertdialog" } } },
      { expectIpc: { cmd: "sandbox_snapshot_restore", args: { id: CLAUDE, snapshot: "1" } } },
      { expect: { role: "alertdialog", name: "Restored claude-vm to snapshot 1" }, timeout: 8_000 },
      { expect: { role: "listitem", hasText: "Before the agent ran" }, text: "Current" },
    ],
  },
  {
    id: "microvm-hash-mismatch",
    title: "A runtime file that doesn't match its pin stops the download and shows both hashes, with Try Again",
    route: "#/sandboxes",
    scenario: "w3-microvm-windows-mismatch",
    flags: FLAG,
    steps: [
      { click: { role: "button", name: "Download", exact: true } },
      { click: { role: "button", name: "Download", exact: true, within: { role: "alertdialog" } } },
      { expect: { text: "The microVM runtime didn't download" }, timeout: 10_000 },
      { expect: { css: ".microvm-detail" }, text: "expected 2d1f0b70b594ed1132d010c4af19cecc0aaff31c5ad2c169ba2f65154b9b10e2" },
      { expect: { css: ".microvm-detail" }, text: /got\s+[0-9a-f]{64}/ },
      { expect: { text: /guest\/ubuntu-distro\.erofs from NVX v0\.1\.0-dev\.e5d6ef54c000 didn't match its pinned SHA-256, so Quayside stopped and kept none of it\./ } },
      { expect: RUNTIME, text: "Didn't download" },
      { expect: { role: "button", name: "Try Again" } },
      { shot: "mismatch" },
      { axe: { include: ".microvm-setup" } },
    ],
  },
  {
    id: "microvm-flag-off",
    title: "With microVM sandboxes off, a microVM sandbox says so, its start is refused, and Labs turns them back on",
    route: "#/sandboxes",
    scenario: "w3-microvm-windows-off",
    steps: [
      { expect: row("pr-review") },
      { expect: { role: "heading", name: "microVMs" }, count: 0 },
      { expectIpc: { cmd: "microvm_setup", count: 0 } },
      { expect: row("pr-review"), text: "Turn on microVM sandboxes in Labs" },
      { expect: { text: "microVM sandboxes are off" } },
      { expect: { text: "pr-review runs in a microVM of its own, which starts again once microVM sandboxes are on." } },
      { click: { role: "button", name: "Start", exact: true, within: row("pr-review") } },
      { expect: { role: "alertdialog", name: "Couldn't start pr-review" }, text: "microVM sandboxes is off." },
      { click: { role: "button", name: "Turn On in Labs" } },
      { expectUrl: "#/settings?section=labs" },
      { expect: { role: "group", name: "Turn on microVM sandboxes?" } },
      { expect: { text: "Downloads a pinned VM runtime of about 69 MB from GitHub" } },
      { expect: { text: "Asks for administrator rights to turn on Windows Hypervisor Platform" } },
      { click: { role: "button", name: "Turn On", exact: true } },
      { expectIpc: { cmd: "features_set", args: { id: "microvm-sandboxes", on: true } } },
      { go: "#/sandboxes" },
      { expect: { role: "heading", name: "microVMs" } },
      { expect: row("pr-review"), text: /^(?![\s\S]*Turn on microVM sandboxes in Labs)/ },
    ],
  },
  {
    id: "microvm-mac",
    title: "On a Mac, microVM sandboxes are Windows only: Labs says so and Sandboxes offers no microVM",
    route: "#/settings?section=labs",
    os: "mac",
    flags: FLAG,
    steps: [
      { expect: { role: "switch", name: "microVM sandboxes" }, state: "disabled" },
      { expect: { text: "Windows only" } },
      { go: "#/sandboxes" },
      { expect: { role: "heading", name: "microVMs" }, count: 0 },
      { expectIpc: { cmd: "microvm_setup", count: 0 } },
    ],
  },
  {
    id: "microvm-small-window",
    title: "The microVM setup, a microVM row, New Sandbox in a microVM and a microVM's page fit the smallest window, in dark",
    route: "#/sandboxes",
    scenario: "w3-microvm-windows",
    flags: FLAG,
    viewport: { width: 960, height: 640 },
    theme: "dark",
    steps: [
      { expect: RUNTIME, text: "Downloaded" },
      nothingScrollsSideways(".microvm-setup, .storage-row, .sandbox-row, .sandbox-tags"),
      { shot: "list" },
      { click: { role: "button", name: "Licenses of what it runs" } },
      { expect: { role: "list", name: "Licenses of the microVM runtime" }, text: "GPL-2.0-only" },
      nothingScrollsSideways(".microvm-licenses"),
      { click: { role: "button", name: "New Sandbox" } },
      { click: { role: "button", name: "Next" } },
      { click: MICROVM },
      { click: { role: "button", name: "More: ports, its machine and folders" } },
      nothingScrollsSideways(".sandbox-limits, .run-row, .sandbox-port-row, .folder-pick"),
      { shot: "new" },
      { press: "Escape" },
      { go: `#/sandboxes/${PR}?tab=settings` },
      { expect: { role: "heading", name: "Its Machine" } },
      nothingScrollsSideways(".sandbox-limits, .sandbox-port-form"),
      { shot: "settings" },
    ],
  },
];

const ON = `?scenario=w3-microvm-windows&flags=microvm-sandboxes`;
/** New Sandbox's "More" disclosure, by its place: the `pseudo` audit mode renames it. */
const MORE = "[role=dialog] .run-more > .netc-disclosure";
/** The runtime row's Download, then the confirmation's, by their places for the same reason. */
const DOWNLOAD = ".microvm-setup > li:nth-child(2) button";
const CONFIRM = "[role=alertdialog] .dialog-actions button:last-child";
/** Extra routes for e2e/a11y-demo.mjs, in its ROUTES shape. */
export const a11y = [
  { id: "microvm-ready", route: `${ON}#/sandboxes` },
  { id: "microvm-whp-off", route: "?scenario=w3-microvm-windows-whp-off&flags=microvm-sandboxes#/sandboxes" },
  {
    id: "microvm-mismatch",
    route: "?scenario=w3-microvm-windows-mismatch&flags=microvm-sandboxes#/sandboxes",
    steps: [{ wait: 600 }, { click: DOWNLOAD }, { click: CONFIRM }, { wait: 4_000 }],
    probe: ".microvm-detail",
  },
  {
    id: "microvm-new",
    route: `${ON}#/sandboxes`,
    steps: [{ wait: 600 }, { click: { role: "button", name: "New Sandbox" } }, { click: { role: "button", name: "Next" } }, { click: { role: "radio", name: "OpenVMM microVM" } }, { click: MORE }, { wait: 300 }],
  },
  { id: "microvm-detail", route: `${ON}#/sandboxes/${PR}` },
  { id: "microvm-detail-settings", route: `${ON}#/sandboxes/${PR}?tab=settings` },
  { id: "microvm-detail-snapshots", route: `${ON}#/sandboxes/${CLAUDE}?tab=snapshots` },
  { id: "microvm-flag-off", route: "?scenario=w3-microvm-windows-off#/sandboxes" },
];
