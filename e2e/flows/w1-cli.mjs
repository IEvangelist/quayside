// Settings > Command line (docs/specs/w1-cli.md): end-to-end flows over the demo, and the states the
// accessibility audit visits. Scenarios come from demo/fixtures/features/w1-cli.ts.

const SECTION_ROUTE = "#/settings?section=command-line";
const SECTION = "#settings-command-line";
const at = (scenario, route = SECTION_ROUTE) => `?scenario=w1-cli-${scenario}${route}`;
const ADD = { role: "button", name: "Add to PATH for quayside" };
const REMOVE = { role: "button", name: "Remove quayside from PATH" };
const CONFIRM = { role: "alertdialog", name: "Add quayside to /usr/local/bin?" };
const lamp = (label) => ({ css: `${SECTION} .cli-path-state .lamp`, text: label });

/** Extra routes for e2e/a11y-demo.mjs, in its ROUTES shape. `--only settings-command-line` runs them all. */
export const a11y = [
  { id: "settings-command-line", route: SECTION_ROUTE },
  { id: "settings-command-line-missing", route: at("missing") },
  { id: "settings-command-line-other", route: at("other") },
  { id: "settings-command-line-mac", route: `?os=mac${SECTION_ROUTE}` },
  { id: "settings-command-line-mac-confirm", route: `?os=mac${SECTION_ROUTE}`, steps: [{ wait: 600 }, { click: ADD }, { wait: 400 }], probe: "[role=alertdialog]" },
  { id: "settings-command-line-linux", route: `?os=linux${SECTION_ROUTE}` },
  { id: "settings-command-line-flatpak", route: `?os=linux&scenario=w1-cli-flatpak${SECTION_ROUTE}` },
];

/** Journeys for the flow runner (e2e/flows.mjs). docs/testing.md describes each key and step. */
export const flows = [
  {
    id: "cli-path-add",
    title: "Put quayside on the PATH from Settings when the installer didn't, then read what a new terminal runs",
    route: SECTION_ROUTE,
    scenario: "w1-cli-missing",
    steps: [
      { waitFor: { role: "heading", name: "Command line" } },
      { expect: lamp("Not on your PATH") },
      { expect: { text: "Add it to your PATH, then open a new terminal." } },
      { expect: REMOVE, count: 0 },
      { click: ADD },
      { expectIpc: { command: "cli_path_set", args: { add: true } } },
      { waitFor: { text: "Added quayside to your PATH" } },
      { expect: { text: "Open a new terminal and type quayside status." } },
      { expect: lamp("On your PATH") },
      { expect: { css: `${SECTION} .cli-path-command`, text: "C:\\Program Files\\Quayside\\bin\\quayside.cmd" } },
      { expect: { text: "Quayside put it on your PATH." } },
      { expect: ADD, count: 0 },
      { expect: REMOVE },
      { shot: "cli-path-added" },
      { axe: true },
    ],
  },
  {
    id: "cli-path-remove",
    title: "Take quayside off the PATH the installer set, and put it back",
    route: SECTION_ROUTE,
    steps: [
      { expect: lamp("On your PATH") },
      { expect: { css: `${SECTION} .cli-path-command`, text: "C:\\Users\\dev\\AppData\\Local\\Quayside\\bin\\quayside.cmd" } },
      { expect: { text: "The installer put it on your PATH." } },
      { shot: "cli-path-ready" },
      { click: REMOVE },
      { expectIpc: { command: "cli_path_set", args: { add: false } } },
      { waitFor: { text: "Took quayside off your PATH" } },
      { expect: lamp("Not on your PATH") },
      { expect: { css: `${SECTION} .cli-path-command` }, count: 0 },
      { click: ADD },
      { expectIpc: { command: "cli_path_set", args: { add: true } } },
      { waitFor: lamp("On your PATH") },
      { expect: REMOVE },
    ],
  },
  {
    id: "cli-path-mac",
    title: "On a Mac, adding the link in /usr/local/bin asks first, and Cancel changes nothing",
    route: SECTION_ROUTE,
    os: "mac",
    steps: [
      { expect: lamp("Not on your PATH") },
      { expect: { text: "macOS asks for your password to add the link in /usr/local/bin." } },
      { click: ADD },
      { waitFor: CONFIRM },
      { expect: { text: "Quayside adds a link at /usr/local/bin/quayside to this app" } },
      { shot: "cli-path-mac-confirm" },
      { axe: { include: "[role=alertdialog]" } },
      { click: { role: "button", name: "Cancel" } },
      { expect: CONFIRM, count: 0 },
      { expectIpc: { command: "cli_path_set", count: 0 } },
      { expect: lamp("Not on your PATH") },
      { click: ADD },
      { click: { role: "button", name: "Add Link" } },
      { expectIpc: { command: "cli_path_set", args: { add: true } } },
      { waitFor: lamp("On your PATH") },
      { expect: { css: `${SECTION} .cli-path-command`, text: "/usr/local/bin/quayside" } },
      { expect: { css: `${SECTION} .cli-completion-line`, text: 'eval "$(quayside completions zsh)"' } },
    ],
  },
  {
    id: "cli-path-error",
    title: "When Windows refuses to change the PATH, Settings says why and nothing changes",
    route: SECTION_ROUTE,
    scenario: "w1-cli-error",
    steps: [
      { click: ADD },
      { expectIpc: { command: "cli_path_set", args: { add: true } } },
      { waitFor: { text: "Couldn't change your PATH" } },
      { expect: { text: "Couldn't update your PATH: Access is denied. (os error 5)" } },
      { expect: lamp("Not on your PATH") },
      { expect: { ...ADD, state: "enabled" } },
      { shot: "cli-path-error" },
    ],
  },
  {
    id: "cli-path-other",
    title: "When another quayside comes first on the PATH, Settings names it and offers no button",
    route: SECTION_ROUTE,
    scenario: "w1-cli-other",
    steps: [
      { expect: lamp("Another quayside comes first") },
      { expect: { text: "A new terminal runs a different quayside first, at C:\\Users\\dev\\scoop\\shims\\quayside.exe." } },
      { expect: ADD, count: 0 },
      { expect: REMOVE, count: 0 },
    ],
  },
  {
    id: "cli-path-linux",
    title: "On Linux, the package puts quayside in /usr/bin, and Tab completion offers the line for bash",
    route: SECTION_ROUTE,
    os: "linux",
    steps: [
      { expect: lamp("On your PATH") },
      { expect: { css: `${SECTION} .cli-path-command`, text: "/usr/bin/quayside" } },
      { expect: { text: "It's installed with Quayside's package, as /usr/bin/quayside." } },
      { expect: REMOVE, count: 0 },
      { expect: { css: `${SECTION} .cli-completion-line`, text: 'eval "$(quayside completions bash)"' } },
      { expect: { text: "Add this line to ~/.bashrc for bash" } },
    ],
  },
  {
    id: "cli-path-flatpak",
    title: "The Flatpak can't add quayside to the PATH, so Settings gives the command to copy",
    route: SECTION_ROUTE,
    os: "linux",
    scenario: "w1-cli-flatpak",
    steps: [
      { expect: lamp("Runs through Flatpak") },
      { expect: { css: `${SECTION} .cli-path-command`, text: "flatpak run io.github.ievangelist.Quayside status" } },
      { expect: { text: "From a terminal, run it through Flatpak: flatpak run io.github.ievangelist.Quayside status." } },
      { expect: ADD, count: 0 },
      { click: { role: "button", name: "Copy the Flatpak command" } },
      { waitFor: { text: "Copied the Flatpak command" } },
    ],
  },
  {
    id: "cli-completion",
    title: "Copy the line that sets up Tab completion in PowerShell",
    route: SECTION_ROUTE,
    steps: [
      { expect: { css: `${SECTION} .cli-completion-line`, text: "quayside completions powershell | Out-String | Invoke-Expression" } },
      { expect: { text: "Add this line to $PROFILE for PowerShell" } },
      { click: { role: "button", name: "Copy the line for PowerShell" } },
      { waitFor: { text: "Copied the line for PowerShell" } },
    ],
  },
  {
    id: "cli-path-small",
    title: "The Command line section fits the smallest window, in dark, before and after adding quayside",
    route: SECTION_ROUTE,
    scenario: "w1-cli-missing",
    theme: "dark",
    viewport: { width: 960, height: 640 },
    steps: [
      { expect: lamp("Not on your PATH") },
      { shot: "cli-path-small-dark" },
      { axe: true },
      { click: ADD },
      { waitFor: lamp("On your PATH") },
      { shot: "cli-path-added-small-dark" },
    ],
  },
  {
    id: "cli-search",
    title: "Searching Settings for terminal finds the Command line section",
    route: "#/settings",
    steps: [
      { click: { role: "searchbox", name: "Search settings" } },
      { type: "terminal" },
      { waitFor: { css: SECTION } },
      { expect: { role: "heading", name: "Command line" } },
      { expect: { css: `${SECTION} .search-hit`, text: "terminal" } },
    ],
  },
];
