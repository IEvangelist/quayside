// Sandboxes for coding agents (docs/specs/w3-sandboxes-v2.md): journeys for the flow runner
// (e2e/flows.mjs) and extra routes for the accessibility audit (e2e/a11y-demo.mjs).
//
// The demo's sandboxes are demo/fixtures/sandboxes.ts and demo/fixtures/features/w3-sandboxes-v2.ts.
// In w3-sandboxes-v2, Docker Engine has gVisor checked; claude-shop (c1a0de5b) is a Claude Code
// sandbox for C:\Users\dev\src\shop, running, with port 5173, two snapshots, a three-hour flight
// record and a refused request for pypi.org waiting; orders-api (0d3eaf17), from a
// devcontainer.json, waits for review. ANTHROPIC_API_KEY is saved.

const SHOP = "c1a0de5b";
const card = (sandbox, host) => ({ role: "article", name: `${sandbox} tried to reach ${host}` });
const PYPI = card("claude-shop", "pypi.org");
const EVENTS = { role: "list", name: "What happened in claude-shop, newest first" };
const SNAPSHOTS = { role: "list", name: "Snapshots of claude-shop" };
const PORTS = { role: "list", name: "Ports of claude-shop" };
const row = (name) => ({ role: "listitem", hasText: name });
/** A New Sandbox choice card, clicked where a person would: on the card. */
const startCard = (name) => ({ css: ".sandbox-starts .choice", hasText: name });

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
    id: "sandbox-agent-preset",
    title: "A Claude Code sandbox from its preset: the project folder, a saved key, the review, then each step of its start and its terminal",
    route: "#/sandboxes",
    scenario: "w3-sandboxes-v2-empty",
    steps: [
      { expect: { role: "heading", name: "No sandboxes yet" } },
      { click: { role: "button", name: "New Sandbox" } },
      { expect: { role: "dialog", name: "New Sandbox" } },
      { expect: { role: "radio", name: /^An empty sandbox/ }, state: "checked" },
      { expect: { role: "radio", within: { role: "radiogroup", name: "Start from" } }, count: 8 },
      { shot: "start-from" },
      { click: startCard("Claude Code") },
      { expect: { role: "radio", name: /^Claude Code/ }, state: "checked" },
      { click: { role: "button", name: "Next" } },
      { expect: { role: "dialog", name: "New Claude Code Sandbox" } },
      { expect: { role: "textbox", name: "Name" }, value: "claude-code" },
      { expect: { role: "radio", name: "Only Listed Hosts" }, state: "checked" },
      { expect: { role: "textbox", name: "Allowed hosts" }, value: "api.anthropic.com\nregistry.npmjs.org\ngithub.com" },
      { expect: { role: "textbox", name: "Install command" }, value: "npm install -g @anthropic-ai/claude-code" },
      { expect: { css: ".key-row", hasText: "ANTHROPIC_API_KEY" }, text: "Saved" },
      { click: { role: "button", name: "Choose…" } },
      { expect: { role: "textbox", name: "Project folder" }, value: "C:\\Users\\dev\\src\\shop" },
      { shot: "details" },
      { click: { role: "button", name: "Review" } },
      {
        expectIpc: {
          cmd: "sandbox_create",
          args: {
            engine: "docker",
            sandbox: (s) =>
              s.preset === "claude-code" &&
              s.keys.join() === "ANTHROPIC_API_KEY" &&
              s.workdir === "/workspace" &&
              s.shares.length === 1 &&
              s.shares[0].host === "C:\\Users\\dev\\src\\shop" &&
              s.shares[0].target === "/workspace" &&
              s.shares[0].writable &&
              s.limits.memoryMb === 4096 &&
              s.limits.swapMb === 0 &&
              s.limits.pids === 2048,
          },
        },
      },
      { expect: { role: "dialog", name: "Review claude-code" } },
      { expect: { role: "dialog", name: "Review claude-code" }, text: "Reads and changes C:\\Users\\dev\\src\\shop as /workspace." },
      { expect: { role: "dialog", name: "Review claude-code" }, text: "Gets ANTHROPIC_API_KEY from Windows Credential Manager in its environment, for programs in it to use." },
      { expect: { role: "dialog", name: "Review claude-code" }, text: "The first time it starts, runs npm install -g @anthropic-ai/claude-code inside it." },
      { expect: { role: "dialog", name: "Review claude-code" }, text: "It can use 4 GB of memory with no swap, and run at most 2048 processes." },
      { shot: "review" },
      { click: { role: "button", name: "Approve and Start" } },
      { expectIpc: { cmd: "sandbox_start", args: { engine: "docker", approve: /^[0-9a-f]{32}$/, jobId: /^[0-9a-f-]{36}$/ } } },
      { expect: { role: "dialog", name: "Started claude-code" }, timeout: 10_000 },
      { expect: { role: "list", name: "Starting claude-code" }, text: /Pull docker\.io\/library\/node:22-bookworm[\s\S]*Start the egress gateway[\s\S]*Start the sandbox on its own kernel[\s\S]*Install Claude Code/ },
      { expect: { role: "dialog", name: "Started claude-code" }, text: "claude-code is running" },
      { shot: "started" },
      { click: { role: "button", name: "Run Claude Code" } },
      { expectUrl: /#\/sandboxes\/[0-9a-f]{8}\?tab=terminal&run=agent$/ },
      { expect: { role: "tab", name: "Terminal" }, attr: { "aria-selected": "true" } },
      { expect: { role: "radio", name: "Claude Code", exact: true }, state: "checked" },
      { expectIpc: { cmd: "sandbox_terminal_open", args: { engine: "docker", agent: true } } },
    ],
  },
  {
    id: "sandbox-devcontainer",
    title: "A sandbox from a devcontainer.json builds its Dockerfile, opens its port and says the features it leaves out",
    route: "#/sandboxes",
    scenario: "w3-sandboxes-v2-empty",
    steps: [
      { click: { role: "button", name: "New Sandbox" } },
      { click: startCard("From a devcontainer.json") },
      { click: { role: "button", name: "Next" } },
      { expect: { role: "dialog", name: "New Sandbox from devcontainer.json" } },
      { click: { role: "button", name: "Choose…" } },
      { expectIpc: { cmd: "sandbox_devcontainer_read", args: { path: "C:\\Users\\dev\\src\\orders-api" } } },
      { expect: { css: ".devcontainer-plan" }, text: "orders-api: Builds .devcontainer/Dockerfile, opens port 8080, sets 1 variable, runs dotnet restore once." },
      { expect: { text: "Features aren't installed yet" } },
      { expect: { css: ".devcontainer-plan" }, text: "Also left out: mounts; postStartCommand." },
      { expect: { role: "textbox", name: "Name" }, value: "orders-api" },
      { expect: { role: "radio", name: "Only Listed Hosts" }, state: "checked" },
      { expect: { role: "textbox", name: "Allowed hosts" }, value: "api.nuget.org" },
      { expect: { role: "textbox", name: "Image" }, count: 0 },
      { shot: "plan" },
      { click: { role: "button", name: "Review" } },
      {
        expectIpc: {
          cmd: "sandbox_create",
          args: {
            sandbox: (s) =>
              s.devcontainer?.file === "C:\\Users\\dev\\src\\orders-api\\.devcontainer\\devcontainer.json" &&
              s.image === "" &&
              s.ports.length === 1 &&
              s.ports[0].port === 8080 &&
              s.workdir === "/workspaces/orders-api" &&
              s.install === "dotnet restore",
          },
        },
      },
      { expect: { role: "dialog", name: "Review orders-api" }, text: "builds C:\\Users\\dev\\src\\orders-api\\.devcontainer\\Dockerfile outside the sandbox, with the network open." },
      { expect: { role: "dialog", name: "Review orders-api" }, text: "Programs on this computer reach its port 8080 at 127.0.0.1:8080." },
      { expect: { role: "dialog", name: "Review orders-api" }, text: "Dev Container features aren't installed" },
      { click: { role: "button", name: "Approve and Start" } },
      { expect: { role: "dialog", name: "Started orders-api" }, timeout: 10_000 },
      { expect: { role: "list", name: "Starting orders-api" }, text: /Build the devcontainer's Dockerfile[\s\S]*Open its ports on 127\.0\.0\.1[\s\S]*Run its install command/ },
      { click: { role: "button", name: "Done" } },
      { expect: row("orders-api"), text: "127.0.0.1:8080" },
    ],
  },
  {
    id: "sandbox-egress-ask",
    title: "A running sandbox asks for a host: a toast leads to its card, and Allow Once lets its next request through",
    route: "#/containers",
    scenario: "w3-sandboxes-v2-ask",
    steps: [
      { expect: { text: "claude-shop tried to reach pypi.org" }, timeout: 8_000 },
      { click: { role: "button", name: "Review", exact: true } },
      { expectUrl: `#/sandboxes/${SHOP}` },
      { expect: PYPI, text: "CONNECT pypi.org:443 was refused once" },
      { click: { role: "button", name: "Allow Once", within: PYPI } },
      { expectIpc: { cmd: "sandbox_egress_answer", args: { engine: "docker", id: SHOP, host: "pypi.org", answer: "once" } } },
      { expect: PYPI, text: "Waiting for its next request" },
      { expect: { role: "button", name: "Allow Once", within: PYPI }, count: 0 },
      { shot: "allowed-once" },
      // The sandbox tries again and gets through, which uses the allowance up.
      { expect: PYPI, state: "hidden", timeout: 8_000 },
      { expect: EVENTS, text: /pypi\.org:443, 2\.\d MB/ },
      { expect: EVENTS, text: "Allowed pypi.org once" },
    ],
  },
  {
    id: "sandbox-egress-always",
    title: "Always for This Sandbox adds the host to what it reaches, without a restart",
    route: "#/sandboxes",
    scenario: "w3-sandboxes-v2",
    steps: [
      { expect: PYPI, text: "CONNECT pypi.org:443 was refused 3 times" },
      { expect: row("claude-shop"), text: "Asking for pypi.org" },
      { shot: "card" },
      { click: { role: "button", name: "Always for This Sandbox", within: PYPI } },
      { expectIpc: { cmd: "sandbox_egress_answer", args: { id: SHOP, host: "pypi.org", answer: "always" } } },
      { expectIpc: { cmd: "sandbox_stop", count: 0 } },
      { expect: PYPI, state: "hidden" },
      { expect: row("claude-shop"), text: "api.anthropic.com and 3 more" },
      { click: { role: "button", name: "More actions for claude-shop" } },
      { click: { role: "menuitem", name: "What It Can Reach" } },
      { expect: { role: "dialog", name: "What claude-shop Can Reach" }, text: "Reaches only api.anthropic.com, registry.npmjs.org, github.com, pypi.org on ports 80 and 443" },
    ],
  },
  {
    id: "sandbox-egress-deny",
    title: "Deny keeps the host out and the flight record says so",
    route: `#/sandboxes/${SHOP}`,
    scenario: "w3-sandboxes-v2",
    steps: [
      { click: { role: "button", name: "Deny", within: PYPI } },
      { expectIpc: { cmd: "sandbox_egress_answer", args: { id: SHOP, host: "pypi.org", answer: "deny" } } },
      { expect: PYPI, state: "hidden" },
      { expect: EVENTS, text: "Kept pypi.org out" },
      { go: "#/sandboxes" },
      { expect: row("claude-shop") },
      { expect: { css: ".sandbox-tags .tag", hasText: "Asking for" }, count: 0 },
    ],
  },
  {
    id: "sandbox-install-fails",
    title: "An install that needs a host the sandbox doesn't reach fails, asks for it, and runs again once it's allowed",
    route: "#/sandboxes",
    scenario: "w3-sandboxes-v2-install-fails",
    steps: [
      { click: { role: "button", name: "Review and Start", within: row("claude-review") } },
      { expect: { role: "dialog", name: "Review claude-review" }, text: "Reaches only api.anthropic.com, github.com on ports 80 and 443" },
      { click: { role: "button", name: "Approve and Start" } },
      { expect: { role: "dialog", name: "Started claude-review" }, text: "claude-review is running, but its install command didn't finish", timeout: 10_000 },
      { expect: { role: "list", name: "Starting claude-review" }, text: "npm error 403 403 Forbidden" },
      { shot: "install-failed" },
      { click: { role: "button", name: "Done" } },
      { expect: card("claude-review", "registry.npmjs.org") },
      { click: { role: "button", name: "Always for This Sandbox", within: card("claude-review", "registry.npmjs.org") } },
      { expect: card("claude-review", "registry.npmjs.org"), state: "hidden" },
      { click: { role: "link", name: "claude-review" } },
      { expectUrl: "#/sandboxes/7e5a11c0" },
      { expect: { text: "Claude Code isn't installed yet" } },
      { click: { role: "button", name: "Run Install" } },
      { expectIpc: { cmd: "sandbox_install", args: { engine: "docker", id: "7e5a11c0" } } },
      { expect: { text: "Installed Claude Code in claude-review" }, timeout: 8_000 },
      { expect: { text: "Claude Code isn't installed yet" }, count: 0 },
    ],
  },
  {
    id: "sandbox-flight-recorder",
    title: "The flight recorder shows lanes, hosts and events; filters them, opens a command's output and exports the record",
    route: `#/sandboxes/${SHOP}`,
    scenario: "w3-sandboxes-v2",
    steps: [
      { expect: { role: "tab", name: "Flight Recorder" }, attr: { "aria-selected": "true" } },
      { expect: { css: ".recording-lamp" }, text: "Recording" },
      { expect: { css: ".flight-summary" }, text: /\d+ commands \(1 failed\) · \d+ requests, 4 refused/ },
      { expect: { role: "figure", name: /^From .* to / } },
      { expect: { role: "table", name: "Hosts it reached through its gateway" } },
      { expect: { role: "cell", name: "api.anthropic.com", exact: true } },
      { expect: { role: "cell", name: "pypi.org", exact: true } },
      { shot: "flight" },
      { click: { role: "radio", name: "Commands" } },
      { fill: { role: "searchbox", name: "Filter events" }, value: "npm test" },
      { expect: { role: "listitem", within: EVENTS }, count: 2 },
      { click: { role: "button", name: /Exit 1/, within: EVENTS } },
      { expect: EVENTS, text: "Tests  2 failed | 40 passed (42)" },
      { fill: { role: "searchbox", name: "Filter events" }, value: "" },
      // A CPU and memory sample every 30 seconds for three hours: the list draws only the rows on screen.
      { click: { role: "radio", name: "Use" } },
      { expect: { role: "listitem", within: EVENTS }, count: { min: 5, max: 60 } },
      { click: { role: "button", name: "Export Markdown…" } },
      { expectIpc: { cmd: "sandbox_flight_export", args: { id: SHOP, format: "markdown", destination: "C:\\Users\\dev\\Documents\\claude-shop-flight-record.md" } } },
      { expect: { text: "Saved claude-shop's flight record" } },
      { click: { role: "button", name: "Export JSON…" } },
      { expectIpc: { cmd: "sandbox_flight_export", args: { id: SHOP, format: "json", destination: "C:\\Users\\dev\\Documents\\claude-shop-flight-record.json" } } },
    ],
  },
  {
    id: "sandbox-ports-limits",
    title: "A port opens on 127.0.0.1 or says why it can't, a port closes, and limits change with their rules checked first",
    route: `#/sandboxes/${SHOP}?tab=settings`,
    scenario: "w3-sandboxes-v2",
    steps: [
      { expect: PORTS, text: "5173" },
      { fill: { role: "textbox", name: "Port in the sandbox" }, value: "8080" },
      { click: { role: "button", name: "Open Port" } },
      { expectIpc: { cmd: "sandbox_expose", args: { engine: "docker", id: SHOP, port: 8080, hostPort: null } } },
      { expect: { text: "Something on this computer already listens on 127.0.0.1:8080. Choose another port there." } },
      { fill: { role: "textbox", name: "At 127.0.0.1 on this computer" }, value: "18080" },
      { click: { role: "button", name: "Open Port" } },
      { expectIpc: { cmd: "sandbox_expose", args: { id: SHOP, port: 8080, hostPort: 18080 } } },
      { expect: PORTS, text: "18080" },
      { click: { role: "button", name: "Close port 5173" } },
      { expectIpc: { cmd: "sandbox_unexpose", args: { id: SHOP, port: 5173 } } },
      { expect: { role: "button", name: "Close port 5173" }, count: 0 },
      { expect: { role: "textbox", name: "Memory (MB)" }, value: "4096" },
      { fill: { role: "textbox", name: "Memory (MB)" }, value: "" },
      { expect: { text: "Set memory before swap: swap is counted on top of it." } },
      { expect: { role: "button", name: "Apply Limits" }, state: "disabled" },
      { fill: { role: "textbox", name: "Memory (MB)" }, value: "2048" },
      { click: { role: "button", name: "Apply Limits" } },
      { expectIpc: { cmd: "sandbox_limits_set", args: { id: SHOP, limits: (l) => l.memoryMb === 2048 && l.swapMb === 0 && l.pids === 2048 } } },
      { expect: { text: "Changed claude-shop's limits" } },
      { click: { role: "tab", name: "Flight Recorder" } },
      { expect: EVENTS, text: "It can use 2 GB of memory with no swap, and run at most 2048 processes." },
    ],
  },
  {
    id: "sandbox-snapshots",
    title: "Snapshots: take one with a note, restore an older one, and keep the one it runs from",
    route: `#/sandboxes/${SHOP}?tab=snapshots`,
    scenario: "w3-sandboxes-v2",
    steps: [
      { expect: { role: "listitem", within: SNAPSHOTS }, count: 2 },
      { expect: { role: "listitem", within: SNAPSHOTS, nth: 0 }, text: "Tests pass again" },
      { click: { role: "button", name: "Take Snapshot…" } },
      { fill: { role: "textbox", name: "Note" }, value: "Before pypi" },
      { click: { role: "button", name: "Take Snapshot", exact: true } },
      { expectIpc: { cmd: "sandbox_snapshot_take", args: { engine: "docker", id: SHOP, note: "Before pypi" } } },
      { expect: { role: "listitem", within: SNAPSHOTS }, count: 3, timeout: 10_000 },
      { expect: { role: "listitem", within: SNAPSHOTS, nth: 0 }, text: "Before pypi" },
      { expect: { role: "dialog", name: "Activity" }, text: "snapshot of claude-shop" },
      { press: "Escape" },
      { expect: { role: "dialog", name: "Activity" }, state: "hidden" },
      { click: { role: "button", name: "Restore…", within: row("Snapshot 1") } },
      { expect: { role: "alertdialog", name: "Restore claude-shop to snapshot 1?" } },
      { click: { role: "button", name: "Restore", exact: true } },
      { expectIpc: { cmd: "sandbox_snapshot_restore", args: { id: SHOP, snapshot: "1" } } },
      { expect: row("Snapshot 1"), text: "Current", timeout: 8_000 },
      { click: { role: "button", name: "Delete snapshot 1" } },
      { click: { role: "button", name: "Delete Snapshot" } },
      { expect: { text: "claude-shop runs from this snapshot. Restore another one first, or delete the sandbox." } },
      { click: { role: "button", name: "Dismiss notification" } },
      { click: { role: "button", name: "Delete snapshot 2" } },
      { click: { role: "button", name: "Delete Snapshot" } },
      { expectIpc: { cmd: "sandbox_snapshot_delete", args: { id: SHOP, snapshot: "2" } } },
      { expect: { role: "listitem", within: SNAPSHOTS }, count: 2 },
    ],
  },
  {
    id: "sandbox-terminal",
    title: "Run Claude Code opens the terminal on the agent, and Shell opens a plain shell",
    route: `#/sandboxes/${SHOP}`,
    scenario: "w3-sandboxes-v2",
    steps: [
      { click: { role: "button", name: "Run Claude Code" } },
      { expectUrl: /tab=terminal/ },
      { expect: { role: "radio", name: "Claude Code", exact: true }, state: "checked" },
      { expectIpc: { cmd: "sandbox_terminal_open", args: { engine: "docker", id: SHOP, agent: true } } },
      { click: { role: "radio", name: "Shell", exact: true } },
      { expectIpc: { cmd: "sandbox_terminal_open", args: { id: SHOP, agent: false } } },
    ],
  },
  {
    id: "sandbox-apple",
    title: "On Apple's containers, a sandbox says it can't open ports, take snapshots or get keys, and New Sandbox doesn't ask for them",
    route: "#/sandboxes/a99c0f3e?tab=settings",
    scenario: "w3-sandboxes-v2-apple",
    os: "mac",
    steps: [
      { expect: { text: "Ports aren't opened here" } },
      { expect: { text: "Apple's containers each run in a VM with an address of its own" } },
      { click: { role: "tab", name: /^Snapshots/ } },
      { expect: { text: "No snapshots here" } },
      { go: "#/sandboxes" },
      { click: { role: "button", name: "New Sandbox" } },
      { click: startCard("Claude Code") },
      { click: { role: "button", name: "Next" } },
      { expect: { text: "Claude Code signs in inside the sandbox here" } },
      { expect: { css: ".key-row" }, count: 0 },
      { click: { role: "button", name: /^More: ports, limits/ } },
      { expect: { role: "textbox", name: "Swap (MB)" }, count: 0 },
      { expect: { role: "button", name: "Add Port" }, count: 0 },
      { fill: { role: "textbox", name: "Project folder" }, value: "/Users/you/src/shop" },
      { click: { role: "button", name: "Review" } },
      {
        expectIpc: {
          cmd: "sandbox_create",
          args: { engine: "apple", sandbox: (s) => s.runtime === null && s.keys.length === 0 && s.ports.length === 0 && s.limits.memoryMb === 4096 && s.limits.swapMb === undefined && s.limits.pids === undefined },
        },
      },
      { expect: { role: "dialog", name: "Review claude-code" }, text: "Runs in its own VM with its own kernel, like every Apple container." },
    ],
  },
  {
    id: "sandbox-errors",
    title: "A flight record that can't be read says why and tries again; a snapshot that runs out of space says so",
    route: `#/sandboxes/${SHOP}`,
    scenario: "w3-sandboxes-v2-error",
    steps: [
      { expect: { text: "Couldn't read the flight record" }, timeout: 8_000 },
      { expect: { text: /flight\.jsonl: The process cannot access the file/ } },
      { click: { role: "button", name: "Try Again" } },
      { expectIpc: { cmd: "sandbox_flight", args: { id: SHOP } } },
      { click: { role: "tab", name: /^Snapshots/ } },
      { click: { role: "button", name: "Take Snapshot…" } },
      { click: { role: "button", name: "Take Snapshot", exact: true } },
      { expect: { text: /no space left on device/ }, timeout: 10_000 },
      { expect: { role: "listitem", within: SNAPSHOTS }, count: 2 },
    ],
  },
  {
    id: "sandbox-small-window",
    title: "The request cards, the flight recorder and New Sandbox fit the smallest window, in dark",
    route: "#/sandboxes",
    scenario: "w3-sandboxes-v2",
    viewport: { width: 960, height: 640 },
    theme: "dark",
    steps: [
      { expect: PYPI },
      nothingScrollsSideways(".egress-card, .egress-card-actions, .sandbox-row, .sandbox-tags"),
      { shot: "list" },
      { go: `#/sandboxes/${SHOP}` },
      { expect: { role: "figure", name: /^From / } },
      nothingScrollsSideways(".flight-bar, .flight-lanes, .flight-list-bar, .flight-events, .egress-card"),
      { shot: "detail" },
      { go: `#/sandboxes/${SHOP}?tab=settings` },
      { expect: PORTS },
      nothingScrollsSideways(".sandbox-port-form, .sandbox-limits, .key-row"),
      { shot: "settings" },
      { go: "#/sandboxes" },
      { click: { role: "button", name: "New Sandbox" } },
      { shot: "start-from" },
      { click: startCard("Claude Code") },
      { click: { role: "button", name: "Next" } },
      { click: { role: "button", name: /^More: ports, limits/ } },
      nothingScrollsSideways(".folder-pick, .key-row, .sandbox-port-row, .sandbox-limits, .run-row"),
      { shot: "details" },
    ],
  },
];

const W3 = "?scenario=w3-sandboxes-v2";
/** The audit's steps take a role or a CSS string: a choice card and a row's button by their text. */
const startCardCss = (name) => `.sandbox-starts .choice:has-text("${name}")`;
/** New Sandbox's "More" disclosure, by its place: the `pseudo` audit mode renames it. */
const moreCss = "[role=dialog] .run-more > .netc-disclosure";
export const a11y = [
  { id: "sandboxes-agents", route: `${W3}#/sandboxes` },
  { id: "sandbox-start-from", route: `${W3}#/sandboxes`, steps: [{ wait: 600 }, { click: { role: "button", name: "New Sandbox" } }, { wait: 400 }] },
  {
    id: "sandbox-new-agent",
    route: `${W3}#/sandboxes`,
    steps: [{ wait: 600 }, { click: { role: "button", name: "New Sandbox" } }, { click: startCardCss("Claude Code") }, { click: { role: "button", name: "Next" } }, { click: moreCss }, { wait: 300 }],
  },
  {
    id: "sandbox-new-devcontainer",
    route: "?scenario=w3-sandboxes-v2-empty#/sandboxes",
    steps: [{ wait: 600 }, { click: { role: "button", name: "New Sandbox" } }, { click: startCardCss("From a devcontainer.json") }, { click: { role: "button", name: "Next" } }, { click: { role: "button", name: "Choose…" } }, { wait: 500 }],
  },
  {
    id: "sandbox-start-steps",
    route: "?scenario=w3-sandboxes-v2-install-fails#/sandboxes",
    steps: [{ wait: 600 }, { click: 'li:has-text("claude-review") button:has-text("Review and Start")' }, { click: { role: "button", name: "Approve and Start" } }, { wait: 3_000 }],
  },
  { id: "sandbox-detail-flight", route: `${W3}#/sandboxes/c1a0de5b` },
  { id: "sandbox-detail-settings", route: `${W3}#/sandboxes/c1a0de5b?tab=settings` },
  { id: "sandbox-detail-snapshots", route: `${W3}#/sandboxes/c1a0de5b?tab=snapshots` },
  { id: "sandbox-detail-review", route: `${W3}#/sandboxes/0d3eaf17`, steps: [{ wait: 600 }, { click: { role: "button", name: "Review and Start" } }, { wait: 300 }] },
  { id: "sandbox-detail-error", route: "?scenario=w3-sandboxes-v2-error#/sandboxes/c1a0de5b", steps: [{ wait: 2_500 }] },
  { id: "sandbox-detail-apple", route: "?os=mac&scenario=w3-sandboxes-v2-apple#/sandboxes/a99c0f3e?tab=settings" },
];
