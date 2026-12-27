// More ways to install (docs/specs/w4-packaging.md): Quayside installed as a Flatpak bundle, from
// Flathub or with Scoop tells you about new versions and says how to install them, and leaves
// starting at sign-in to the desktop inside a Flatpak. The packages themselves are checked end to
// end on real runners: .github/workflows/flatpak.yml and .github/workflows/package-managers.yml.
import { readFileSync } from "node:fs";

const { version } = JSON.parse(readFileSync(new URL("../../package.json", import.meta.url), "utf8"));
const [major, minor] = version.split(".").map(Number);
// The demo's update check finds the next minor version (demo/fixtures/more.ts).
const next = `${major}.${minor + 1}.0`;
const bundle = `Quayside_${next}_x86_64.flatpak`;

const flatpak = "?scenario=w4-packaging-flatpak&os=linux";
const flathub = "?scenario=w4-packaging-flathub&os=linux";
const openUpdate = [{ click: { role: "button", name: "Check Now" } }, { wait: 700 }, { click: { role: "button", name: /^Get / } }];

export const a11y = [
  { id: "w4-packaging-updates", route: `${flatpak}#/settings?section=updates` },
  { id: "w4-packaging-update-dialog", route: `${flatpak}#/settings?section=updates`, steps: openUpdate },
  { id: "w4-packaging-flathub-dialog", route: `${flathub}#/settings?section=updates`, steps: openUpdate },
  { id: "w4-packaging-startup", route: `${flatpak}#/settings?section=startup` },
  // Scoop's copy: the command, and a note in place of the Channel choice.
  { id: "w4-packaging-scoop-updates", route: "?scenario=w4-packaging-scoop#/settings?section=updates" },
];

export const flows = [
  {
    id: "w4-packaging-bundle-update",
    title: "A Flatpak bundle offers the next release's bundle instead of installing it",
    route: "#/settings?section=updates",
    scenario: "w4-packaging-flatpak",
    os: "linux",
    steps: [
      { expect: { text: "This copy is a Flatpak bundle, which can't update itself." } },
      { expect: { role: "radio", name: "Automatic", count: 0 } },
      ...openUpdate,
      { expect: { role: "dialog", name: "Update available" } },
      { expect: { text: `flatpak install --user ${bundle}` } },
      { expect: { role: "button", name: "Update Now", count: 0 } },
      { click: { role: "button", name: "Download Bundle" } },
      { expectIpc: { command: "plugin:opener|open_url", args: { url: `https://github.com/IEvangelist/quayside/releases/download/v${next}/${bundle}` } } },
      { axe: true },
    ],
  },
  {
    id: "w4-packaging-flathub-update",
    title: "A Flatpak from Flathub gives the command that updates it",
    route: "#/settings?section=updates",
    scenario: "w4-packaging-flathub",
    os: "linux",
    steps: [
      { expect: { text: "Flathub has stable releases only" } },
      { expect: { role: "radio", name: "Preview", count: 0 } },
      ...openUpdate,
      { expect: { text: "flatpak update io.github.ievangelist.Quayside" } },
      { expect: { role: "button", name: "Download Bundle", count: 0 } },
      { click: { role: "button", name: "Close" } },
      { expect: { role: "dialog", count: 0 } },
    ],
  },
  {
    id: "w4-packaging-installer-update",
    title: "Quayside's own installers still download and install updates",
    route: "#/settings?section=updates",
    steps: [
      { expect: { role: "radio", name: "Automatic" } },
      ...openUpdate,
      { click: { role: "button", name: "Update Now" } },
      { expectIpc: { command: "update_download" } },
    ],
  },
  {
    id: "w4-packaging-startup",
    title: "Starting at sign-in is off inside a Flatpak, with what to do instead",
    route: "#/settings?section=startup",
    scenario: "w4-packaging-flatpak",
    os: "linux",
    steps: [{ expect: { role: "switch", name: "Start Quayside when you sign in", state: "disabled" } }, { expect: { text: "Not available in the Flatpak" } }],
  },
];
