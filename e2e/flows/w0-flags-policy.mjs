// Labs flags and managed settings (docs/specs/w0-flags-policy.md): journeys for the flow runner
// (e2e/flows.mjs) and extra routes for the accessibility audit (e2e/a11y-demo.mjs).
//
// The demo's w0-flags-policy-sample scenario fills Labs with sample flags: Resource saver on, Local
// domains and HTTPS off and never turned on, Windows containers (Windows only) and Organization
// reporting (needs a collector from the policy). ?policy=org is a typical organization's policy from
// HKLM: it locks the update channel and mode and names a collector; org-labs also turns Local
// domains off and hides the MCP gateway.

/** A flag's switch, by the name Labs shows; React Aria draws it as a label around a hidden input. */
const flagSwitch = (title) => `.labs-flag:has-text("${title}") .labs-switch`;

export const flows = [
  {
    id: "labs-turn-on",
    title: "Turning a flag on the first time shows what it changes, then turns it on",
    route: "#/settings?section=labs",
    scenario: "w0-flags-policy-sample",
    steps: [
      { waitFor: { role: "switch", name: "Local domains and HTTPS" } },
      // One list at startup. After that the switch and the palette read the cache, and changes arrive as events.
      { expectIpc: { command: "features_list", count: 1 } },
      { click: flagSwitch("Local domains and HTTPS") },
      { expect: { role: "group", name: "Turn on Local domains and HTTPS?" } },
      { expect: { role: "button", name: "Cancel" }, state: "focused" },
      { expect: { text: "Listens on 127.0.0.1 ports 80 and 443" } },
      { click: { role: "button", name: "Turn On", exact: true } },
      { expectIpc: { command: "features_set", args: { id: "local-domains", on: true } } },
      { expectIpc: { command: "features_list", count: 0 } },
      { expect: { role: "switch", name: "Local domains and HTTPS" }, state: "checked" },
      { expect: { role: "group", name: "Turn on Local domains and HTTPS?" }, count: 0 },
      { press: "Control+k" },
      { type: "Turn Off Local" },
      { expect: { role: "menuitem", name: "Turn Off Local domains and HTTPS" } },
      { expectIpc: { command: "features_list", count: 0 } },
      { shot: "labs-turned-on" },
    ],
  },
  {
    id: "labs-cancel",
    title: "Cancel and Escape leave a flag off and change nothing",
    route: "#/settings?section=labs",
    scenario: "w0-flags-policy-sample",
    steps: [
      { waitFor: { role: "switch", name: "Local domains and HTTPS" } },
      { click: flagSwitch("Local domains and HTTPS") },
      { click: { role: "button", name: "Cancel" } },
      { expect: { role: "group", name: "Turn on Local domains and HTTPS?" }, count: 0 },
      { expectIpc: { command: "features_set", count: 0 } },
      { click: flagSwitch("Local domains and HTTPS") },
      { press: "Escape" },
      { expect: { role: "switch", name: "Local domains and HTTPS" }, state: "unchecked" },
      { expectIpc: { command: "features_set", count: 0 } },
    ],
  },
  {
    id: "labs-palette",
    title: "The command palette turns a flag off, and sends a first Turn On to Labs",
    route: "#/containers",
    scenario: "w0-flags-policy-sample",
    steps: [
      { press: "Control+k" },
      { type: "Turn Off Resource" },
      { click: { role: "menuitem", name: "Turn Off Resource saver" } },
      { expectIpc: { command: "features_set", args: { id: "resource-saver", on: false } } },
      { expect: { text: "Resource saver is off" } },
      { press: "Control+k" },
      { type: "Turn On Local" },
      { click: { role: "menuitem", name: "Turn On Local domains and HTTPS" } },
      { expectUrl: "#/settings?section=labs" },
      { expect: { role: "group", name: "Turn on Local domains and HTTPS?" } },
    ],
  },
  {
    id: "labs-locked",
    title: "A flag the organization set shows its lock and can't be switched",
    route: "#/settings?section=labs",
    scenario: "w0-flags-policy-sample",
    policy: "org-labs",
    steps: [
      { waitFor: { role: "switch", name: "Local domains and HTTPS" } },
      { expect: { role: "switch", name: "Local domains and HTTPS" }, state: "disabled" },
      { expect: { text: "Set by your organization" } },
      { expect: { role: "switch", name: "Organization reporting" }, state: "enabled" },
      { press: "Control+k" },
      { type: "Turn On Local" },
      { expect: { role: "menuitem", name: "Turn On Local domains and HTTPS" }, count: 0 },
    ],
  },
  {
    id: "labs-unavailable",
    title: "A flag that can't run on this OS says why",
    route: "#/settings?section=labs",
    scenario: "w0-flags-policy-sample",
    os: "mac",
    steps: [
      { waitFor: { role: "switch", name: "Windows containers" } },
      { expect: { role: "switch", name: "Windows containers" }, state: "disabled" },
      { expect: { text: "Windows only" } },
      { expect: { role: "switch", name: "Organization reporting" }, state: "disabled" },
      { expect: { text: "Needs a collector from your organization's policy" } },
    ],
  },
  {
    id: "labs-empty",
    title: "Labs says what it's for when nothing is in it, and how many features the organization hides",
    route: "#/settings?section=labs",
    policy: { version: 1, features: { "change-timeline": "hidden", "log-alerts": "hidden" } },
    steps: [
      { waitFor: { text: "No features in Labs right now" } },
      { expect: { role: "switch", within: "#settings-labs" }, count: 0 },
      { expect: { text: "Your organization hides 2 features here." } },
      { expect: { role: "link", name: "Learn about Labs" } },
    ],
  },
  {
    id: "managed-settings",
    title: "Locked settings show their lock, and View Policy lists every key with where it's set",
    route: "#/settings?section=updates",
    policy: "org",
    steps: [
      { waitFor: { role: "radiogroup", name: "Update channel" } },
      // Read once at startup. Moving between sections and opening View Policy don't read it again.
      { expectIpc: { command: "policy_get", count: 1 } },
      { expect: { role: "radio", name: "Stable" }, state: "disabled" },
      { expect: { role: "radio", name: "Notify Me" }, state: "checked" },
      { expect: { text: "Set by your organization" } },
      { go: "#/settings?section=about" },
      { expectIpc: { command: "policy_get", count: 0 } },
      { click: { role: "button", name: "View Policy" } },
      { expect: { role: "dialog", name: "Managed settings" } },
      { expect: { role: "rowheader", name: "updates.channel" } },
      { expect: { text: "Masked" } },
      { expectIpc: { command: "policy_get", count: 0 } },
      { axe: true },
      { click: { role: "button", name: "Read Again" } },
      { expectIpc: { command: "policy_get", args: { reload: true } } },
    ],
  },
  {
    id: "managed-settings-skipped",
    title: "View Policy names the keys Quayside skipped",
    route: "#/settings?section=about",
    policy: "typo",
    steps: [
      { click: { role: "button", name: "View Policy" } },
      { expect: { role: "heading", name: "Skipped" } },
      { expect: { text: "updates.chanel" } },
      { expect: { text: "Quayside doesn't know this key." } },
    ],
  },
];

export const a11y = [
  { id: "settings-labs", route: "#/settings?section=labs" },
  { id: "settings-labs-sample", route: "?scenario=w0-flags-policy-sample&policy=org-labs#/settings?section=labs" },
  {
    id: "settings-labs-confirm",
    route: "?scenario=w0-flags-policy-sample#/settings?section=labs",
    steps: [{ wait: 600 }, { click: flagSwitch("Local domains and HTTPS") }, { wait: 300 }],
    probe: ".labs-confirm",
  },
  {
    id: "settings-labs-changes",
    route: "?scenario=w0-flags-policy-sample&os=mac#/settings?section=labs",
    steps: [{ wait: 600 }, { click: { role: "button", name: "What changes", exact: true } }, { wait: 300 }],
  },
  { id: "settings-managed", route: "?policy=org#/settings?section=updates" },
  { id: "settings-managed-about", route: "?policy=org#/settings?section=about" },
  {
    id: "settings-managed-policy",
    route: "?policy=org#/settings?section=about",
    steps: [{ wait: 600 }, { click: { role: "button", name: "View Policy" } }, { wait: 400 }],
  },
  {
    id: "settings-managed-skipped",
    route: "?policy=typo#/settings?section=about",
    steps: [{ wait: 600 }, { click: { role: "button", name: "View Policy" } }, { wait: 400 }],
  },
];
