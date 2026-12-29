// Linux desktop integration (docs/specs/linux-desktop.md): in a Flatpak, Start Quayside when you sign
// in asks the desktop's Background portal, shows what the desktop answered, and stays off with what
// to do instead on a desktop without the portal. The rest is checked on real runners: the portal
// against a stand-in on a private bus in ci.yml's Linux native job, the packages' link handler in
// install.yml (e2e/install.mjs), and musl in the SBOM in release.yml's dry run.
const route = "#/settings?section=startup";
const at = (scenario) => `?scenario=${scenario}&os=linux${route}`;
const toggle = { role: "switch", name: "Start Quayside when you sign in" };
const flip = { click: toggle, force: true };

// The audit's steps focus a CSS selector and press keys: Space turns the switch, as from a keyboard.
// Start at sign-in is the Startup section's first switch, found without its text so the
// pseudo-locale finds it too.
export const a11y = [
  { id: "linux-desktop-startup", route: at("linux-desktop-portal") },
  { id: "linux-desktop-startup-refused", route: at("linux-desktop-refused"), steps: [{ focus: '#settings-startup input[role="switch"]' }, { press: "Space" }, { wait: 500 }] },
  { id: "linux-desktop-startup-no-portal", route: at("linux-desktop-no-portal") },
];

export const flows = [
  {
    id: "linux-desktop-start-at-sign-in",
    title: "In the Flatpak, ask the desktop to start Quayside at sign-in, then to stop",
    route,
    scenario: "linux-desktop-portal",
    os: "linux",
    steps: [
      { expect: toggle, state: "unchecked" },
      { expect: toggle, state: "enabled" },
      { expect: { text: "Your desktop may ask you first." } },
      flip,
      { expectIpc: { cmd: "flatpak_startup_set", args: { enabled: true } } },
      { expect: toggle, state: "checked" },
      { shot: "on" },
      flip,
      { expectIpc: { cmd: "flatpak_startup_set", args: { enabled: false } } },
      { expect: toggle, state: "unchecked" },
      { axe: true },
    ],
  },
  {
    id: "linux-desktop-refused",
    title: "The desktop refuses, so the switch goes back off and says so",
    route,
    scenario: "linux-desktop-refused",
    os: "linux",
    steps: [
      flip,
      { expectIpc: { cmd: "flatpak_startup_set", args: { enabled: true } } },
      { expect: { role: "alertdialog", name: "Quayside won't start when you sign in" } },
      { expect: toggle, state: "unchecked" },
      { expect: toggle, state: "enabled" },
      { expect: { text: "Your desktop didn't allow it. Let Quayside run in the background in your desktop's app settings, then turn this on again." } },
      { shot: "refused" },
    ],
  },
  {
    id: "linux-desktop-no-portal",
    title: "Without the Background portal the switch stays off, with what to do instead",
    route,
    scenario: "linux-desktop-no-portal",
    os: "linux",
    viewport: { width: 960, height: 640 },
    steps: [
      { expect: toggle, state: "disabled" },
      { expect: toggle, state: "unchecked" },
      { expect: { text: "Not available in the Flatpak." } },
      flip,
      { expectIpc: { cmd: "flatpak_startup_set", count: 0 } },
      { expect: toggle, state: "unchecked" },
    ],
  },
  {
    id: "linux-desktop-portal-fails",
    title: "A request the portal ends without an answer changes nothing and says why",
    route,
    scenario: "linux-desktop-failed",
    os: "linux",
    steps: [
      flip,
      { expect: { role: "alertdialog", name: "Couldn't change startup" } },
      { expect: { text: "Your desktop couldn't change its startup applications." } },
      { expect: toggle, state: "unchecked" },
      { expect: toggle, state: "enabled" },
    ],
  },
  {
    id: "linux-desktop-outside-flatpak",
    title: "Outside a Flatpak the switch writes the autostart entry itself and never asks the portal",
    route,
    os: "linux",
    steps: [
      { expect: { text: "Quayside opens in the system tray" } },
      { expectIpc: { cmd: "flatpak_startup", count: 0 } },
      flip,
      { expectIpc: { cmd: "plugin:autostart|enable" } },
      { expectIpc: { cmd: "flatpak_startup_set", count: 0 } },
      { expect: toggle, state: "checked" },
    ],
  },
];
