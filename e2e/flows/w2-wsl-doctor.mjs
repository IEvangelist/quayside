// WSL disk and memory (docs/specs/w2-wsl-doctor.md): flows over the demo, and the states the
// accessibility audit visits. Fixtures are in demo/fixtures/features/w2-wsl-doctor.ts: WSL
// Containers' session disk holds 4.6 GB in 18.6 GB on the drive, Docker Engine and its cluster run in
// WSL beside your Alpine, Podman's machine and your Debian are stopped, and .wslconfig gives WSL 12 GB.

const DISKS = "#/storage?wsl=disks";
const MEMORY = "#/storage?wsl=memory";
const SETTINGS = "#/settings?section=wsl-memory";
const at = (scenario, route) => `?scenario=w2-wsl-doctor-${scenario}${route}`;
const toastNamed = (name) => ({ role: "alertdialog", name });
/** A disk's row, by the text only it has. */
const disk = (text) => ({ role: "listitem", hasText: text, within: { role: "list", name: "WSL disks" } });
const SESSION = disk("storage.vhdx");
const DOCKER_SYSTEM = disk("{ba83c1}\\ext4.vhdx");
const PODMAN = disk("podman-machine-default");
const DEBIAN = disk("Debian");
const WSL_VM = { role: "listitem", hasText: "vmmemWSL", within: { role: "list", name: "WSL's memory" } };
const plan = { role: "list", name: "What will change" };

/** Extra routes for e2e/a11y-demo.mjs, in its ROUTES shape. `--only storage-wsl` runs them all. */
export const a11y = [
  { id: "storage-wsl", route: DISKS, steps: [{ wait: 900 }], probe: ".wsl-disks" },
  { id: "storage-wsl-compact", route: DISKS, steps: [{ wait: 900 }, { click: { role: "button", name: "Compact…" } }, { wait: 600 }], probe: "[role=dialog]" },
  { id: "storage-wsl-sparse", route: DISKS, steps: [{ wait: 900 }, { click: { role: "button", name: "Make Sparse…", nth: 2 } }, { wait: 600 }], probe: "[role=dialog]" },
  { id: "storage-wsl-manual", route: DISKS, steps: [{ wait: 900 }, { click: { role: "button", name: "Shrink It Yourself", nth: 1 } }, { wait: 300 }], probe: ".wsl-manual-body" },
  { id: "storage-wsl-memory", route: MEMORY, steps: [{ wait: 900 }], probe: ".wsl-vms" },
  { id: "storage-wsl-restart", route: MEMORY, steps: [{ wait: 900 }, { click: { role: "button", name: "Restart WSL…" } }, { wait: 500 }], probe: "[role=alertdialog]" },
  { id: "storage-wsl-off", route: at("off", DISKS), steps: [{ wait: 900 }] },
  { id: "storage-wsl-empty", route: at("empty", DISKS), steps: [{ wait: 900 }] },
  { id: "storage-wsl-error", route: at("error", DISKS), steps: [{ wait: 900 }] },
  { id: "storage-wsl-docker-desktop", route: at("docker-desktop", DISKS), steps: [{ wait: 900 }, { click: { role: "button", name: "Shrink It Yourself", nth: 2 } }, { wait: 300 }] },
  { id: "settings-wsl-memory", route: SETTINGS, steps: [{ wait: 900 }] },
  {
    id: "settings-wsl-memory-review",
    route: SETTINGS,
    steps: [{ wait: 900 }, { click: '#settings-wsl-memory .segment:has-text("16 GB")' }, { click: { role: "button", name: "Review and Save…" } }, { wait: 500 }],
    probe: "[role=dialog]",
  },
];

export const flows = [
  {
    id: "wsl-compact-session-disk",
    title: "Compact WSL Containers' session disk after reading what it frees and everything that stops",
    route: DISKS,
    steps: [
      { waitFor: { role: "region", name: "WSL disks" } },
      { expect: { role: "region", name: "WSL disks", text: "72.5 GB on the drive · about 17.6 GB to free" } },
      { expect: SESSION, text: "4.6 GB used inside · about 13.5 GB to free" },
      { expect: { role: "button", name: "Compact…", within: SESSION }, state: "focused" },
      { shot: "disks" },
      { click: { role: "button", name: "Compact…", within: SESSION } },
      { expect: { role: "dialog", name: "Compact WSL Containers' session disk?" } },
      { expectIpc: { cmd: "wsl_plan", args: { disk: "wslc:wslc-cli-you", action: "compact" } } },
      { expect: { role: "dialog", text: "Frees about 13.5 GB. WSL Containers stops while it runs." } },
      { expect: { role: "note", text: "Optimize-VHD compacts the disk as administrator, so Windows asks for approval first." } },
      { expect: { role: "listitem", within: plan }, count: 5 },
      { expect: { role: "listitem", within: plan, hasText: "Trim /var/lib/docker", text: "wslc --session wslc-cli-you system session run fstrim -v /var/lib/docker" } },
      { expect: { role: "button", name: "Cancel" }, state: "focused" },
      { expectIpc: { cmd: "wsl_compact", count: 0 } },
      { shot: "preview" },
      { click: { role: "button", name: "Compact Now" } },
      { expectIpc: { cmd: "wsl_compact", args: { disk: "wslc:wslc-cli-you" } } },
      { expect: toastNamed("Freed 13.4 GB"), timeout: 10_000 },
      { expect: SESSION, text: "5.2 GB" },
      { shot: "compacted" },
    ],
  },
  {
    id: "wsl-compact-when-idle",
    title: "Leave a disk to be compacted the next time its engine is idle, then change your mind",
    route: DISKS,
    steps: [
      { waitFor: SESSION },
      { click: { role: "button", name: "Compact…", within: SESSION } },
      { click: { role: "button", name: "Compact When Idle" } },
      { expect: toastNamed("Compacts when idle") },
      { expect: SESSION, text: "Compacts when WSL Containers is next idle" },
      { expectIpc: { cmd: "wsl_compact", count: 0 } },
      { shot: "scheduled" },
      { click: { role: "button", name: "Don't Compact", within: SESSION } },
      { expect: { text: "Compacts when WSL Containers is next idle" }, count: 0 },
    ],
  },
  {
    id: "wsl-compact-declined",
    title: "Decline Windows' administrator prompt, and nothing changes",
    route: at("declined", DISKS),
    steps: [
      { waitFor: SESSION },
      { click: { role: "button", name: "Compact…", within: SESSION } },
      { expect: { role: "dialog", text: "Frees about 13.5 GB" } },
      { click: { role: "button", name: "Compact Now" } },
      { expect: toastNamed("Compact WSL Containers' session disk failed"), timeout: 8_000 },
      { expect: { role: "alertdialog", text: "Windows didn't get administrator approval, so nothing changed." } },
      { expect: SESSION, text: "18.6 GB" },
    ],
  },
  {
    id: "wsl-make-sparse-preview",
    title: "Read which distros WSL's shutdown stops before making Docker Engine's disk sparse, then cancel",
    route: DISKS,
    steps: [
      { waitFor: DOCKER_SYSTEM },
      { click: { role: "button", name: "Make Sparse…", within: DOCKER_SYSTEM } },
      { expect: { role: "dialog", name: "Make Docker Engine's system disk sparse?" } },
      { expect: { role: "dialog", text: "Docker Engine stops, and WSL shuts down while it runs, so quayside-k3s and Alpine stop too." } },
      { expect: { role: "note", text: "Quayside starts quayside-k3s again after. Alpine stays stopped until you start it." } },
      { expect: { role: "listitem", within: plan, hasText: "Shut WSL down", text: "wsl --shutdown" } },
      { expect: { role: "listitem", within: plan, hasText: "Make the disk sparse", text: "wsl --manage Ubuntu-24.04 --set-sparse true" } },
      { expect: { role: "dialog", text: "WSL calls sparse disks experimental" } },
      { shot: "sparse" },
      { click: { role: "button", name: "Cancel" } },
      { expect: { role: "dialog" }, count: 0 },
      { expectIpc: { cmd: "wsl_sparse", count: 0 } },
    ],
  },
  {
    id: "wsl-make-sparse",
    title: "Make Podman's stopped machine disk sparse",
    route: DISKS,
    steps: [
      { waitFor: PODMAN },
      { expect: PODMAN, text: "2.1 GB used inside when last read, 2 hours ago" },
      { click: { role: "button", name: "Make Sparse…", within: PODMAN } },
      { expect: { role: "dialog", text: "Gives space back on its own from now on. WSL shuts down while it runs" } },
      { click: { role: "button", name: "Make Sparse", exact: true } },
      { expectIpc: { cmd: "wsl_sparse", args: { disk: "podman:podman-machine-default" } } },
      { expect: toastNamed("Podman's system disk is sparse"), timeout: 8_000 },
      { expect: PODMAN, text: "Sparse" },
      { expect: { role: "button", name: "Make Sparse…", within: PODMAN }, count: 0 },
    ],
  },
  {
    id: "wsl-make-sparse-old-wsl",
    title: "An older WSL won't make a disk sparse, and says to update it",
    route: at("old-wsl", DISKS),
    steps: [
      { waitFor: PODMAN },
      { click: { role: "button", name: "Make Sparse…", within: PODMAN } },
      { click: { role: "button", name: "Make Sparse", exact: true } },
      { expect: toastNamed("Make Podman's system disk sparse failed"), timeout: 8_000 },
      { expect: { role: "alertdialog", text: "Update WSL with wsl --update to use them" } },
    ],
  },
  {
    id: "wsl-shrink-it-yourself",
    title: "Read the steps that shrink your own distro's disk, which Quayside never runs",
    route: DISKS,
    steps: [
      { waitFor: DEBIAN },
      { expect: DEBIAN, text: "Start it to see what's used inside" },
      { expect: { role: "button", name: "Compact…", within: DEBIAN }, count: 0 },
      { click: { role: "button", name: "Shrink It Yourself", within: DEBIAN } },
      { expect: { role: "button", name: "Shrink It Yourself", within: DEBIAN }, state: "expanded" },
      { expect: DEBIAN, text: "wsl --manage Debian --set-sparse true" },
      { expect: DEBIAN, text: "Optimize-VHD -Path 'C:\\Users\\you\\AppData\\Local\\wsl\\{9e2f44}\\ext4.vhdx' -Mode Full" },
      { expect: DEBIAN, text: "Quayside never runs these: it's yours." },
      { shot: "steps" },
    ],
  },
  {
    id: "wsl-docker-desktop-disk",
    title: "Docker Desktop's disk shows with the steps to shrink it, and Quayside doesn't touch it",
    route: at("docker-desktop", DISKS),
    steps: [
      { waitFor: disk("docker_data.vhdx") },
      { expect: disk("docker_data.vhdx"), text: "Quayside doesn't look inside Docker Desktop's disks" },
      { click: { role: "button", name: "Shrink It Yourself", within: disk("docker_data.vhdx") } },
      { expect: disk("docker_data.vhdx"), text: "Quit Docker Desktop" },
      { expect: disk("docker_data.vhdx"), text: "Quayside never runs these: Docker Desktop keeps this disk." },
      { expect: { role: "button", name: "Compact…", within: disk("docker_data.vhdx") }, count: 0 },
    ],
  },
  {
    id: "wsl-reclaim-memory",
    title: "See what WSL holds of this PC's memory and give its cache back",
    route: MEMORY,
    steps: [
      { waitFor: WSL_VM },
      { expect: WSL_VM, text: "4.3 GB of it file cache · up to 12 GB" },
      { expect: { role: "list", name: "Running in WSL" }, text: "Ubuntu-24.04 2.2 GB" },
      { expect: { role: "button", name: "Reclaim Now", within: WSL_VM }, state: "focused" },
      { shot: "memory" },
      { click: { role: "button", name: "Reclaim Now", within: WSL_VM } },
      { expectIpc: { cmd: "wsl_reclaim", args: { vm: "wsl" } } },
      { expect: toastNamed("WSL gave memory back"), timeout: 8_000 },
      { expect: { role: "alertdialog", text: "It held 7.9 GB and holds 3.8 GB now." } },
      { expect: WSL_VM, text: "3.8 GB" },
    ],
  },
  {
    id: "wsl-config-save-restart",
    title: "Give WSL 16 GB in .wslconfig, read the change, save it and restart WSL",
    route: SETTINGS,
    steps: [
      { waitFor: { role: "radiogroup", name: "Up to" } },
      { expect: { role: "switch", name: "Give memory back to Windows" }, state: "checked" },
      { click: { text: "16 GB", exact: true } },
      { expect: { text: "Not saved yet" } },
      { click: { role: "button", name: "Review and Save…" } },
      { expect: { role: "dialog", name: "Save .wslconfig?" } },
      { expect: { role: "dialog", text: "keeping every comment and setting it doesn't know" } },
      { expect: { role: "dialog", text: "memory=16GB" } },
      { expect: { role: "dialog", text: "# Leave room for Visual Studio" } },
      { expectIpc: { cmd: "wsl_config_save", count: 0 } },
      { shot: "review" },
      { click: { role: "button", name: "Save", exact: true } },
      { expectIpc: { cmd: "wsl_config_save", args: { change: { memoryBytes: 17179869184 } } } },
      { expect: toastNamed("Saved .wslconfig") },
      { click: { role: "button", name: "Restart WSL…", within: { css: ".wsl-config-actions" } } },
      { expect: { role: "alertdialog", name: "Restart WSL?" } },
      { expect: { role: "alertdialog", text: "WSL shuts down, so Ubuntu-24.04, quayside-k3s and Alpine stop, with everything running in them." } },
      { expect: { role: "alertdialog", text: "Alpine stays stopped until you start it." } },
      { expect: { role: "button", name: "Cancel" }, state: "focused" },
      { expectIpc: { cmd: "wsl_restart", count: 0 } },
      { shot: "restart" },
      { click: { role: "button", name: "Restart WSL", exact: true } },
      { expectIpc: { cmd: "wsl_restart" } },
      { expect: toastNamed("WSL restarted with .wslconfig's settings"), timeout: 8_000 },
    ],
  },
  {
    id: "wsl-config-reclaim-off",
    title: "Stop WSL giving memory back, and the change adds autoMemoryReclaim under [experimental]",
    route: SETTINGS,
    steps: [
      { waitFor: { role: "switch", name: "Give memory back to Windows" } },
      { click: { css: `.setting:has-text("Give memory back to Windows") .switch-track` } },
      { expect: { role: "radiogroup", name: "How WSL gives memory back" }, count: 0 },
      { click: { role: "button", name: "Review and Save…" } },
      { expect: { role: "dialog", text: "autoMemoryReclaim=disabled" } },
      { expect: { role: "dialog", text: "[experimental]" } },
      { click: { role: "button", name: "Save", exact: true } },
      { expectIpc: { cmd: "wsl_config_save", args: { change: { reclaim: "disabled" } } } },
    ],
  },
  {
    id: "wsl-config-create",
    title: "With no .wslconfig yet, saving a memory limit creates it",
    route: at("no-config", SETTINGS),
    steps: [
      { waitFor: { role: "radiogroup", name: "Up to" } },
      { click: { text: "8 GB", exact: true } },
      { click: { role: "button", name: "Review and Save…" } },
      { expect: { role: "dialog", text: "Quayside creates C:\\Users\\you\\.wslconfig with them." } },
      { expect: { role: "dialog", text: "memory=8GB" } },
      { click: { role: "button", name: "Save", exact: true } },
      { expectIpc: { cmd: "wsl_config_save", args: { change: { memoryBytes: 8589934592 } } } },
    ],
  },
  {
    id: "wsl-off",
    title: "With WSL stopped, disks show what was used inside when last read, and compacting can't trim first",
    route: at("off", DISKS),
    steps: [
      { waitFor: SESSION },
      { expect: SESSION, text: "4.6 GB used inside when last read, 3 hours ago" },
      { expect: { text: "WSL isn't running, so it holds none of this PC's memory." } },
      { click: { role: "button", name: "Compact…", within: SESSION } },
      { expect: { role: "dialog", text: "Frees about 13.5 GB. Nothing stops." } },
      { expect: { role: "dialog", text: "WSL Containers isn't running, so Quayside can't trim it first" } },
      { expect: { role: "listitem", within: plan }, count: 2 },
    ],
  },
  {
    id: "wsl-slow-look",
    title: "Sizes on the drive show first while the look inside the running distros takes its time",
    route: at("slow", DISKS),
    steps: [
      { waitFor: SESSION },
      { expect: { role: "status", text: "Reading what's used inside the running distros…" } },
      { expect: SESSION, text: "Reading what's used inside…" },
      { expect: SESSION, text: "4.6 GB used inside · about 13.5 GB to free", timeout: 10_000 },
    ],
  },
  {
    id: "wsl-empty-and-error",
    title: "WSL with no disks says so, and a failed look offers Try Again",
    route: at("empty", DISKS),
    steps: [
      { expect: { text: "WSL keeps no disks on this PC yet." } },
      { go: at("error", DISKS) },
      { expect: { role: "region", name: "WSL disks", text: "Couldn't measure WSL's disks" } },
      { expect: { text: "WSL didn't answer: wsl.exe --list --running timed out after 10 s." } },
      { click: { role: "button", name: "Try Again" } },
      { expectIpc: { cmd: "wsl_breakdown" } },
    ],
  },
  {
    id: "wsl-insight-compact",
    title: "The AI page's insight about a bloated disk opens its Compact preview",
    route: at("insights", "#/ai"),
    steps: [
      { expect: { text: "WSL Containers' session disk takes 18.6 GB for 4.6 GB of data" }, timeout: 10_000 },
      { click: { role: "link", name: "Compact…" } },
      { expectUrl: "#/storage" },
      { expect: { role: "dialog", name: "Compact WSL Containers' session disk?" } },
      { expect: { role: "dialog", text: "Frees about 13.5 GB" } },
    ],
  },
  {
    id: "wsl-minimum-window",
    title: "At the smallest window, a long plan scrolls under its buttons",
    route: DISKS,
    viewport: { width: 960, height: 640 },
    steps: [
      { waitFor: DOCKER_SYSTEM },
      { click: { role: "button", name: "Make Sparse…", within: DOCKER_SYSTEM } },
      { expect: { role: "listitem", within: plan }, count: 6 },
      {
        title: "Make Sparse and Cancel stay inside the window",
        run: async ({ page }) => {
          for (const name of ["Make Sparse", "Cancel"]) {
            const box = await page.getByRole("dialog").getByRole("button", { name, exact: true }).boundingBox();
            if (!box || box.y < 0 || box.y + box.height > 640) throw new Error(`${name} is outside the window: ${JSON.stringify(box)}`);
          }
        },
      },
      { shot: "small" },
    ],
  },
  {
    id: "wsl-not-on-mac",
    title: "On a Mac, Storage has no WSL sections and never asks WSL anything",
    route: "#/storage",
    os: "mac",
    steps: [
      { waitFor: { role: "heading", name: "Storage" } },
      { expect: { role: "region", name: "WSL disks" }, count: 0 },
      { expectIpc: { cmd: "wsl_breakdown", count: 0 } },
      { go: "#/settings?section=wsl-memory" },
      { expect: { css: "#settings-wsl-memory", text: "WSL runs only on Windows." } },
    ],
  },
];
