// Remote engines over SSH (docs/specs/w2-remote-engines.md): end-to-end flows over the demo, and the
// states the accessibility audit visits. Scenarios and what each host answers come from
// demo/fixtures/features/w2-remote-engines.ts.

const CONTAINERS = "#/containers";
const SETTINGS = "#/settings?section=remote-engines";
const at = (scenario, route = CONTAINERS) => `?scenario=w2-remote-engines-${scenario}${route}`;
const DIALOG = '[role="dialog"]';
const SWITCHER = { role: "button", name: /^Engine/ };
const HOST = { role: "combobox", name: "Host" };

/** Opens Add Remote Engine from the engine switcher. */
const openAdd = [{ waitFor: SWITCHER }, { click: SWITCHER }, { click: { role: "button", name: "Add Remote Engine…" } }, { waitFor: { role: "heading", name: "Add a Remote Engine" } }, { expect: { ...HOST, state: "focused" } }];
/** Types a host and runs the test. */
const testHost = (host, extra = []) => [{ fill: HOST, value: host }, { press: "Tab" }, ...extra, { click: { role: "button", name: "Test Connection" } }];
/** Fails unless the dialog's title and buttons are on screen, with `last` scrolled into view between them (#102). */
const framed = (last) => ({
  title: `Scroll to ${last}; the title and the buttons stay on screen`,
  run: async ({ page }) => {
    const dialog = page.locator(DIALOG);
    await dialog.getByText(last, { exact: true }).scrollIntoViewIfNeeded();
    const off = await dialog.evaluate((d, last) => {
      const seen = (el) => {
        const r = el.getBoundingClientRect();
        return r.top >= 0 && r.bottom <= innerHeight;
      };
      const parts = [["the title", d.querySelector(".dialog-title")], ...[...d.querySelectorAll(".dialog-actions button")].map((b) => [b.textContent.trim(), b]), [last, [...d.querySelectorAll("*")].find((e) => e.textContent.trim() === last && !e.children.length)]];
      return parts.filter(([, el]) => !el || !seen(el)).map(([name]) => name);
    }, last);
    if (off.length) throw new Error(`Off screen in a ${page.viewportSize().width}x${page.viewportSize().height} window: ${off.join(", ")}.`);
  },
});

/** Extra routes for e2e/a11y-demo.mjs, in its ROUTES shape. `--only remote-engine` runs them all. */
export const a11y = [
  { id: "remote-engine-add", route: CONTAINERS, steps: [{ wait: 600 }, { click: SWITCHER }, { wait: 300 }, { click: { role: "button", name: "Add Remote Engine…" } }, { wait: 500 }], probe: ".remote-form" },
  {
    id: "remote-engine-host-key",
    route: CONTAINERS,
    steps: [{ wait: 600 }, { click: SWITCHER }, { wait: 300 }, { click: { role: "button", name: "Add Remote Engine…" } }, { wait: 500 }, { fill: { ...HOST, value: "staging" } }, { press: "Tab" }, { click: { role: "button", name: "Test Connection" } }, { wait: 1200 }],
    probe: ".remote-hostkey",
  },
  {
    id: "remote-engine-tested",
    route: CONTAINERS,
    steps: [{ wait: 600 }, { click: SWITCHER }, { wait: 300 }, { click: { role: "button", name: "Add Remote Engine…" } }, { wait: 500 }, { fill: { ...HOST, value: "build-box" } }, { press: "Tab" }, { click: { role: "button", name: "Test Connection" } }, { wait: 2000 }],
    probe: ".remote-test .banner",
  },
  { id: "remote-engine-switcher", route: at("added"), steps: [{ wait: 600 }, { click: SWITCHER }, { wait: 900 }], probe: ".remote-list-title" },
  { id: "remote-engine-settings", route: at("added", SETTINGS) },
  { id: "remote-engine-no-ssh", route: at("no-ssh"), steps: [{ wait: 600 }, { click: SWITCHER }, { wait: 300 }, { click: { role: "button", name: "Add Remote Engine…" } }, { wait: 500 }], probe: ".remote-form" },
];

/** Journeys for the flow runner (e2e/flows.mjs). docs/testing.md describes each key and step. */
export const flows = [
  {
    id: "remote-add-trust-use",
    title: "Add a host from the SSH config, check and trust its host key, then add the engine and use it",
    route: CONTAINERS,
    steps: [
      ...openAdd,
      { expect: { role: "radio", name: "Docker Engine", state: "checked" } },
      // The keyboard opens every host in the SSH config.
      { press: "ArrowDown" },
      { expect: { role: "option" }, count: 3 },
      { click: { role: "option", name: /^staging/ } },
      { expect: HOST, value: "staging" },
      { expect: { text: "From your SSH config: staging goes to staging.internal.example, as deploy." } },
      { expect: { placeholder: "deploy" } },
      { expect: { label: "Name", value: "staging" } },
      { expect: { role: "button", name: "Add and Use", state: "disabled" } },
      { click: { role: "button", name: "Test Connection" } },
      { expectIpc: { command: "remote_engine_test", args: { draft: { name: "staging", kind: "docker", host: "staging", user: null, port: null, identity: { kind: "agent" } } } } },
      { waitFor: { text: "staging offered a host key nothing on this computer trusts yet" } },
      { expect: { text: "SHA256:Zk3P9mWq7Lr2Vb8Nc4Xs1Ht6Jd0Fg5Ya9Ue2Oi7Ty3A" } },
      { expect: { text: "ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub" } },
      { expect: { role: "button", name: "Add and Use", state: "disabled" } },
      { expectIpc: { command: "remote_engine_trust", count: 0 } },
      { shot: "remote-host-key" },
      { axe: { include: DIALOG } },
      { click: { role: "button", name: "Trust and Test Again" } },
      { expectIpc: { command: "remote_engine_trust", args: { fingerprint: "SHA256:Zk3P9mWq7Lr2Vb8Nc4Xs1Ht6Jd0Fg5Ya9Ue2Oi7Ty3A" } } },
      { waitFor: { text: "Docker Engine 27.3.1 on staging is ready, 2 ms away." } },
      { expect: { role: "listitem", within: { role: "list", name: "Testing staging" } }, count: 6 },
      { expect: { text: "Answered in 41 ms through docker system dial-stdio (API 1.47)" } },
      { shot: "remote-tested" },
      { click: { role: "button", name: "Add and Use" } },
      { expectIpc: { command: "remote_engine_add", args: { useNow: false, id: null } } },
      { waitFor: { css: ".statusbar .remote-chip" } },
      { expectIpc: { command: "remote_engine_select" } },
      { expect: { css: ".statusbar .remote-status", text: "staging" } },
      { expect: { css: ".engine-plate .remote-chip" } },
      { expect: { role: "button", name: /^Engine staging Remote, Docker Engine on staging/ } },
      { expect: { css: DIALOG }, count: 0 },
    ],
  },
  {
    id: "remote-add-paste",
    title: "Paste an ssh:// address and the user and port fill in; add the engine without switching to it",
    route: CONTAINERS,
    steps: [
      ...openAdd,
      { fill: HOST, value: "ssh://dev@build-box:2222" },
      { press: "Tab" },
      { expect: HOST, value: "build-box" },
      { expect: { label: "User", value: "dev" } },
      { expect: { label: "Port", value: "2222" } },
      { click: { role: "button", name: "Test Connection" } },
      { waitFor: { text: "Docker Engine 27.3.1 on build-box is ready, 2 ms away." } },
      { click: { role: "button", name: "Add", exact: true } },
      { expectIpc: { command: "remote_engine_add", args: { draft: { host: "build-box", user: "dev", port: 2222 }, useNow: false } } },
      { expectIpc: { command: "remote_engine_select", count: 0 } },
      { expect: { css: DIALOG }, count: 0 },
      { click: SWITCHER },
      { waitFor: { role: "heading", name: "Remote engines" } },
      { expect: { role: "button", name: /^build-box.*dev@build-box:2222/ } },
    ],
  },
  {
    id: "remote-key-file",
    title: "Sign in with a key file: pick one from ~/.ssh, see that one has a passphrase, or choose another file",
    route: CONTAINERS,
    steps: [
      ...openAdd,
      { fill: HOST, value: "build-box" },
      { press: "Tab" },
      { click: { role: "radio", name: "Key file" } },
      { click: { role: "button", name: /Choose a key/ } },
      { click: { role: "option", name: /work_rsa/ } },
      { expect: { text: "This key has a passphrase, which Quayside never asks for." } },
      { click: { role: "button", name: "Choose File…" } },
      { waitFor: { text: "build-box deploy key" } },
      { click: { role: "button", name: "Test Connection" } },
      { expectIpc: { command: "remote_engine_test", args: { draft: { identity: { kind: "key", path: /build-box_ed25519$/ } } } } },
      { waitFor: { text: "Docker Engine 27.3.1 on build-box is ready, 2 ms away." } },
    ],
  },
  {
    id: "remote-problems",
    title: "A host that doesn't answer, a sign-in turned away and a stopped test each say what happened, and nothing can be added",
    route: CONTAINERS,
    steps: [
      ...openAdd,
      ...testHost("offline-box"),
      { waitFor: { text: "offline-box didn't answer within 10 seconds." } },
      { expect: { text: "Check that the host is on and that a firewall lets SSH through." } },
      { expect: { role: "button", name: "Copy Report" } },
      { expect: { role: "button", name: "Add and Use", state: "disabled" } },
      { fill: HOST, value: "build-box" },
      { fill: { label: "User" }, value: "nobody" },
      { expect: { text: "You changed the connection since this test. Test it again." } },
      { click: { role: "button", name: "Test Again" } },
      { waitFor: { text: "build-box didn't accept the key. It takes: publickey." } },
      { expect: { text: "make sure the host has its public key in ~/.ssh/authorized_keys" } },
      { expect: { role: "button", name: "Add and Use", state: "disabled" } },
      { shot: "remote-denied" },
      { fill: { label: "User" }, value: "dev" },
      { click: { role: "button", name: "Test Again" } },
      { click: { role: "button", name: "Stop Test" } },
      { waitFor: { text: "The test was stopped." } },
      { expect: { role: "button", name: "Add and Use", state: "disabled" } },
    ],
  },
  {
    id: "remote-form-checks",
    title: "Add Remote Engine checks the host, port and name before it tests, and points at the first problem",
    route: CONTAINERS,
    steps: [
      ...openAdd,
      { click: { role: "button", name: "Test Connection" } },
      { expect: { text: "Enter the host's name or address." } },
      { expect: { ...HOST, state: "focused" } },
      { fill: HOST, value: "build box" },
      { fill: { label: "Port" }, value: "70000" },
      { click: { role: "button", name: "Test Connection" } },
      { expect: { text: "isn't a host name." } },
      { expect: { text: "Ports run from 1 to 65535." } },
      { expectIpc: { command: "remote_engine_test", count: 0 } },
      { press: "Escape" },
      { expect: { css: DIALOG }, count: 0 },
    ],
  },
  {
    id: "remote-switch",
    title: "Remote engines show in the switcher with a REMOTE chip; switching to one moves port links to its host",
    route: CONTAINERS,
    scenario: "w2-remote-engines-added",
    steps: [
      { click: SWITCHER },
      { waitFor: { role: "heading", name: "Remote engines" } },
      { expectIpc: { command: "remote_engines_check", args: { force: false } } },
      { expect: { css: ".engine-popover .remote-chip" }, count: 2 },
      { waitFor: { text: "dev@build-box · Docker Engine 27.3.1" } },
      { click: { role: "button", name: /^build-box/ } },
      { expectIpc: { command: "remote_engine_select", args: { id: "3f9a0c1e" } } },
      { waitFor: { css: ".statusbar .remote-chip" } },
      { expect: { css: ".statusbar .remote-status", text: "dev@build-box" } },
      { waitFor: { css: ".statusbar .remote-status", text: "2 ms" } },
      { expect: { css: ".port-link", text: "build-box.lan:" } },
      { click: SWITCHER },
      { waitFor: { role: "heading", name: "Remote engines" } },
      { expect: { css: ".engine-popover [data-remote='3f9a0c1e']", text: "In use" } },
      { expect: { role: "button", name: /Use Docker Engine/ } },
      { shot: "remote-switcher-in-use" },
      { axe: { include: ".engine-popover" } },
      { click: { role: "button", name: /Use Docker Engine/ } },
      { expect: { css: ".statusbar .remote-chip" }, count: 0 },
      { expect: { css: ".port-link", text: "localhost:" } },
    ],
  },
  {
    id: "remote-slow",
    title: "An engine far away says so: the status bar's lamp reads Slow, with the round trip",
    route: CONTAINERS,
    scenario: "w2-remote-engines-added",
    steps: [
      { click: SWITCHER },
      { click: { role: "button", name: /^gpu-lab/ } },
      { waitFor: { css: ".statusbar .remote-status", text: "Slow, 180 ms" } },
      { expect: { css: ".statusbar .remote-status", text: "ops@gpu-lab:2222" } },
    ],
  },
  {
    id: "remote-unreachable",
    title: "Switching to a remote engine that doesn't answer keeps the current one and says why",
    route: CONTAINERS,
    scenario: "w2-remote-engines-unreachable",
    steps: [
      { click: SWITCHER },
      { waitFor: { text: "build-box didn't answer within 10 seconds." } },
      { click: { role: "button", name: /^build-box/ } },
      { waitFor: { text: "Couldn't switch to build-box" } },
      { expect: { css: ".statusbar .remote-chip" }, count: 0 },
    ],
  },
  {
    id: "remote-check-streams",
    title: "Each remote engine's card shows its state as its own check ends, so a host that doesn't answer holds back no other",
    route: CONTAINERS,
    scenario: "w2-remote-engines-unreachable",
    steps: [
      { click: SWITCHER },
      { waitFor: { role: "heading", name: "Remote engines" } },
      { expectIpc: { command: "remote_engines_check", args: { force: false } } },
      { waitFor: { css: ".engine-popover [data-remote='3f9a0c1e']", hasText: "Checking" } },
      { waitFor: { text: "ops@gpu-lab:2222 · Podman 5.4.1" } },
      { expect: { css: ".engine-popover [data-remote='3f9a0c1e']", hasText: "Checking" } },
      { waitFor: { text: "build-box didn't answer within 10 seconds." } },
      { expect: { css: ".engine-popover [data-remote='3f9a0c1e']", hasText: "Not responding" } },
      { expect: { css: ".engine-popover [data-remote]", hasText: "Checking" }, count: 0 },
    ],
  },
  {
    id: "remote-podman-limits",
    title: "Podman on another computer can't reach this computer's files, so Build and folder mounts say why",
    route: CONTAINERS,
    scenario: "w2-remote-engines-added",
    steps: [
      { click: SWITCHER },
      { click: { role: "button", name: /^gpu-lab/ } },
      { waitFor: { css: ".statusbar .remote-chip" } },
      { press: "Control+K" },
      { type: "Build an Image" },
      // Clicking waits for the palette to show the match; Enter could land before it updates.
      { click: { role: "menuitem", name: /^Build an Image/ } },
      { waitFor: { text: "gpu-lab can't build from this computer" } },
      { expect: { role: "button", name: "Build", exact: true, state: "disabled" } },
      { press: "Escape" },
    ],
  },
  {
    id: "remote-settings",
    title: "Settings lists each remote engine with its terminal command; rename one, then remove another",
    route: SETTINGS,
    scenario: "w2-remote-engines-added",
    steps: [
      { waitFor: { text: "docker --context quayside-build-box ps" } },
      { expect: { text: "podman --connection quayside-gpu-lab ps" } },
      { expect: { text: "OpenSSH_for_Windows_9.5p2" } },
      { click: { role: "button", name: "Edit build-box…" } },
      { waitFor: { role: "heading", name: "Edit build-box" } },
      { expect: { role: "button", name: "Save", state: "enabled" } },
      { fill: { label: "Name" }, value: "build-server" },
      { click: { role: "button", name: "Save" } },
      { expectIpc: { command: "remote_engine_add", args: { id: "3f9a0c1e", draft: { name: "build-server" } } } },
      { waitFor: { text: "docker --context quayside-build-server ps" } },
      { click: { role: "button", name: "Remove gpu-lab" } },
      { waitFor: { text: "Nothing on gpu-lab changes" } },
      { click: { role: "button", name: "Remove", exact: true } },
      { expectIpc: { command: "remote_engine_remove", args: { id: "b71d24a0" } } },
      { expect: { text: "podman --connection quayside-gpu-lab ps" }, count: 0 },
    ],
  },
  {
    id: "remote-no-ssh",
    title: "Without an SSH client, Add Remote Engine says how to get one and can't test",
    route: CONTAINERS,
    scenario: "w2-remote-engines-no-ssh",
    steps: [...openAdd, { expect: { text: "This computer has no SSH client" } }, { expect: { text: "Turn on OpenSSH Client in Settings > System > Optional features" } }, { expect: { role: "button", name: "Test Connection", state: "disabled" } }],
  },
  {
    id: "remote-agent-off",
    title: "With Windows' ssh-agent service disabled, a test still passes and says how an administrator starts it",
    route: CONTAINERS,
    scenario: "w2-remote-engines-agent-off",
    steps: [
      ...openAdd,
      ...testHost("build-box"),
      { waitFor: { text: "Windows' OpenSSH Authentication Agent service is disabled." } },
      { expect: { text: "Get-Service ssh-agent | Set-Service -StartupType Automatic -PassThru | Start-Service" } },
      { expect: { role: "button", name: "Add and Use", state: "enabled" } },
    ],
  },
  {
    id: "remote-no-docker",
    title: "Without a docker CLI here, choosing Docker Engine warns, and Podman doesn't",
    route: CONTAINERS,
    scenario: "w2-remote-engines-no-docker",
    steps: [...openAdd, { expect: { text: "This computer has no docker CLI" } }, { click: { role: "radio", name: "Podman" } }, { expect: { text: "This computer has no docker CLI" }, count: 0 }],
  },
  {
    id: "remote-palette",
    title: "The command palette adds a remote engine, and switches to one",
    route: CONTAINERS,
    scenario: "w2-remote-engines-added",
    steps: [
      { press: "Control+K" },
      { type: "remote" },
      { click: { role: "menuitem", name: /Add a Remote Engine/ } },
      { waitFor: { role: "heading", name: "Add a Remote Engine" } },
      { press: "Escape" },
      { press: "Control+K" },
      { type: "Switch to build" },
      { click: { role: "menuitem", name: /Switch to build-box/ } },
      { expectIpc: { command: "remote_engine_select", args: { id: "3f9a0c1e" } } },
      { waitFor: { css: ".statusbar .remote-chip" } },
    ],
  },
  {
    id: "remote-small-dark",
    title: "Add Remote Engine, its host-key check and its test fit the smallest window, in dark, and the form scrolls under a fixed title and buttons",
    route: CONTAINERS,
    theme: "dark",
    viewport: { width: 960, height: 640 },
    steps: [...openAdd, ...testHost("staging"), { waitFor: { text: "Trust and Test Again" } }, framed("Round-trip time"), framed("Sign in with"), { shot: "remote-host-key-small-dark" }, { axe: { include: DIALOG } }],
  },
  {
    id: "remote-welcome",
    title: "With no engine chosen, the Welcome page offers Add Remote Engine",
    route: "?scenario=welcome#/",
    steps: [{ click: { role: "button", name: "Add Remote Engine…" } }, { waitFor: { role: "heading", name: "Add a Remote Engine" } }],
  },
];
