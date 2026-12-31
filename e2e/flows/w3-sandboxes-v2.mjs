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
/** The flight recorder's lanes, which are its scrubber. */
const SCRUB = { role: "slider", name: "Moment in the record" };

/** Where a fraction of the way across the lanes' tracks is on the page. */
async function acrossLanes(page, fraction) {
  const box = await page.locator(".flight-lane-track").first().boundingBox();
  if (!box) throw new Error("The lanes aren't on screen");
  return { x: box.x + box.width * fraction, y: box.y + box.height / 2 };
}

/** Moves the pointer over the lanes without pressing. */
const overLanes = (fraction) => ({
  run: async ({ page }) => {
    const { x, y } = await acrossLanes(page, fraction);
    await page.mouse.move(x, y);
  },
  title: `Point at the lanes ${Math.round(fraction * 100)}% of the way across`,
});

/**
 * Presses and lets go on the middle of the first element a selector finds, as a click on the lanes.
 * It goes to the middle of the window first, as a person would bring it into view: a press on a
 * point lands on whatever is on top there, such as the engine update toast in the bottom corner.
 */
const pressOn = (selector, title) => ({
  run: async ({ page }) => {
    const target = page.locator(selector).first();
    await target.evaluate((el) => el.scrollIntoView({ block: "center", behavior: "instant" }));
    const box = await target.boundingBox();
    if (!box) throw new Error(`${selector} isn't on screen`);
    await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
  },
  title,
});

/** Drags across the lanes from one fraction of the way to another. */
const dragAcrossLanes = (from, to) => ({
  run: async ({ page }) => {
    const start = await acrossLanes(page, from);
    const end = await acrossLanes(page, to);
    await page.mouse.move(start.x, start.y);
    await page.mouse.down();
    await page.mouse.move(end.x, end.y, { steps: 8 });
    await page.mouse.up();
  },
  title: `Drag across the lanes from ${Math.round(from * 100)}% to ${Math.round(to * 100)}%`,
});

/** Fails if the address still names a moment or a stretch. */
const noPickInUrl = {
  run: async ({ page }) => {
    const hash = await page.evaluate(() => location.hash);
    if (/[?&](at|from|to)=/.test(hash)) throw new Error(`The address still names a pick: ${hash}`);
  },
  title: "The address names no pick",
};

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
  {
    id: "sandbox-flight-scrub",
    title: "Scrubbing the flight recorder: a press on a failed command picks it and opens its output, a drag picks a stretch, and Jump to Live follows the recorder again",
    route: `#/sandboxes/${SHOP}`,
    scenario: "w3-sandboxes-v2",
    steps: [
      { expect: SCRUB, attr: { "aria-valuetext": /^Following the recorder, newest at / } },
      { expect: { css: ".flight-pick-bar" }, count: 0 },
      overLanes(0.5),
      { expect: { css: ".flight-readout" }, text: /\d:\d\d:\d\d [AP]M · CPU \d+%/ },
      pressOn(".flight-lane[data-lane=commands] .flight-mark[data-flag]", "Press the failed command's mark"),
      { expectUrl: /[?&]at=\d+/ },
      { expect: { css: ".flight-pick-chip" }, text: /^At \d/ },
      { expect: { css: "[aria-current=true]", within: EVENTS }, text: "npm test" },
      { expect: { role: "button", name: /Exit 1/, within: EVENTS }, attr: { "aria-expanded": "true" } },
      { expect: EVENTS, text: "Tests  2 failed | 40 passed (42)" },
      { shot: "moment" },
      dragAcrossLanes(0.15, 0.45),
      { expectUrl: /[?&]from=\d+&to=\d+/ },
      { expect: { css: ".flight-pick-chip" }, text: / to / },
      { expect: { role: "status" }, text: /\d+ events?$/ },
      { expect: { css: ".flight-pick-range" }, count: 4 },
      { shot: "stretch" },
      { emit: "sandbox://flight", payload: { sandbox: SHOP, events: [{ kind: "egress", atMs: Date.parse("2027-01-01T00:00:00Z"), host: "example.org", port: 443, method: "CONNECT", allowed: false, status: 403, bytes: 0, durationMs: 0 }] } },
      { expect: { role: "listitem", within: EVENTS, hasText: "example.org" }, count: 0 },
      { click: { role: "button", name: "Jump to Live (1 new event)" } },
      { expect: { role: "listitem", within: EVENTS, nth: 0 }, text: "Refused example.org:443" },
      { expect: { css: ".flight-pick-bar" }, count: 0 },
      noPickInUrl,
      { expect: SCRUB, attr: { "aria-valuetext": /^Following the recorder/ } },
    ],
  },
  {
    id: "sandbox-flight-scrub-keyboard",
    title: "The flight recorder's lanes from the keyboard: End and Left move by event, Shift+Left by the step Settings sets, Enter starts and ends a stretch, Escape lets go",
    route: `#/sandboxes/${SHOP}`,
    scenario: "w3-sandboxes-v2",
    steps: [
      { focus: SCRUB },
      { press: "End" },
      { expect: SCRUB, attr: { "aria-valuetext": /, Gateway: Refused pypi\.org:443$/ } },
      { click: { role: "radio", name: "Commands" } },
      { focus: SCRUB },
      { press: "End" },
      { expect: { css: "[aria-current=true]", within: EVENTS }, count: 1 },
      { press: "ArrowLeft" },
      { expectUrl: /[?&]at=\d+/ },
      { expect: { css: ".flight-pick-chip" }, text: /^At / },
      { press: "Enter" },
      { expect: { role: "status" }, text: /^A stretch starts at .*Move, then press Enter to end it\.$/ },
      { press: "Shift+ArrowLeft" },
      { press: "Shift+ArrowLeft" },
      { press: "Enter" },
      { expectUrl: /[?&]from=\d+&to=\d+/ },
      { expect: SCRUB, attr: { "aria-valuetext": / to .*, \d+ events?$/ } },
      { press: "Escape" },
      { expect: SCRUB, attr: { "aria-valuetext": /^Following the recorder/ } },
      { expect: { role: "status" }, text: "Following the recorder again." },
      noPickInUrl,
    ],
  },
  {
    id: "sandbox-flight-settings",
    title: "Settings > Sandboxes sets the flight record's size, how many events the tab loads and how far Shift+arrow moves the playhead",
    route: "#/settings?section=sandboxes",
    scenario: "w3-sandboxes-v2",
    steps: [
      { expect: { role: "heading", name: "Sandboxes" } },
      { expect: { role: "radio", name: "4 MB", exact: true }, state: "checked" },
      { click: '#settings-sandboxes .segment:has-text("64 MB")' },
      { expectIpc: { cmd: "sandbox_flight_set_limit", args: { maxMb: 64 } } },
      { click: '#settings-sandboxes .segment:has-text("10,000 events")' },
      { click: '#settings-sandboxes .segment:has-text("5 minutes")' },
      { shot: "settings" },
      { go: `#/sandboxes/${SHOP}` },
      { expectIpc: { cmd: "sandbox_flight", args: { id: SHOP, limit: 10_000 } } },
      { expect: SCRUB, attr: { "aria-describedby": /.+/ } },
      { expect: { css: ".flight-lanes .visually-hidden" }, text: /Shift with them moves 300 seconds/ },
      { go: "#/settings?section=sandboxes" },
      { click: { role: "button", name: "Reset Sandboxes" } },
      { expect: { role: "radio", name: "4 MB", exact: true }, state: "checked" },
      { expectIpc: { cmd: "sandbox_flight_set_limit", args: { maxMb: 4 } } },
    ],
  },
  {
    id: "sandbox-flight-scrub-edges",
    title: "A record with one event scrubs to that event, a link names a moment, and the lanes fit the smallest window in dark",
    route: "#/sandboxes/0d3eaf17",
    scenario: "w3-sandboxes-v2",
    viewport: { width: 960, height: 640 },
    theme: "dark",
    steps: [
      { focus: SCRUB },
      { press: "Home" },
      { expect: SCRUB, attr: { "aria-valuetext": /Made it/ } },
      { press: "ArrowRight" },
      { expect: SCRUB, attr: { "aria-valuetext": /Made it/ } },
      pressOn(".flight-lane-track", "Press the lanes"),
      { expect: { css: "[aria-current=true]", within: { role: "list", name: "What happened in orders-api, newest first" } }, text: "Made it" },
      { go: `#/sandboxes/${SHOP}` },
      { focus: SCRUB },
      { press: "End" },
      { press: "Enter" },
      { press: "Shift+ArrowLeft" },
      { press: "Enter" },
      nothingScrollsSideways(".flight-lanes, .flight-pick-bar, .flight-list-bar, .flight-events-scroll"),
      { shot: "small" },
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
  {
    id: "sandbox-detail-flight-picked",
    route: `${W3}#/sandboxes/c1a0de5b`,
    steps: [{ wait: 600 }, { focus: ".flight-scrub" }, { press: "End" }, { press: "Enter" }, { press: "Shift+ArrowLeft" }, { press: "Shift+ArrowLeft" }, { press: "Enter" }],
  },
  { id: "sandbox-detail-settings", route: `${W3}#/sandboxes/c1a0de5b?tab=settings` },
  { id: "sandbox-detail-snapshots", route: `${W3}#/sandboxes/c1a0de5b?tab=snapshots` },
  { id: "sandbox-detail-review", route: `${W3}#/sandboxes/0d3eaf17`, steps: [{ wait: 600 }, { click: { role: "button", name: "Review and Start" } }, { wait: 300 }] },
  { id: "sandbox-detail-error", route: "?scenario=w3-sandboxes-v2-error#/sandboxes/c1a0de5b", steps: [{ wait: 2_500 }] },
  { id: "sandbox-detail-apple", route: "?os=mac&scenario=w3-sandboxes-v2-apple#/sandboxes/a99c0f3e?tab=settings" },
];
