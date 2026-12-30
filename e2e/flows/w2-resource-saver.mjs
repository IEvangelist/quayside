// Resource saver (docs/specs/w2-resource-saver.md): journeys for the flow runner (e2e/flows.mjs)
// and extra routes for the accessibility audit (e2e/a11y-demo.mjs).
//
// Its scenarios (demo/fixtures/features/w2-resource-saver.ts) put Docker Engine in Ubuntu-24.04 in
// use with every container stopped 20 minutes ago. In -resting it rested at 10:20 AM and freed
// 1.4 GB; in -awake it rests at 10:40 AM; in -kept a terminal in the distro keeps it up; in
// -wake-fails its distro doesn't start. Flows run at 10:30 AM in Chicago on December 21, 2026.

const SAVER = "#/settings?section=resource-saver";
const banner = (text) => ({ css: ".saver-bar", hasText: text });
const bar = { css: ".saver-bar" };
/** The status bar's engine item, reading `text`. */
const lamp = (text) => ({ css: ".statusbar .statusbar-item", hasText: text });
const restDocker = { role: "radiogroup", name: "Rest Docker Engine after" };

/** Fails unless `first` went to the backend before `then`, as the gate promises for an action on a resting engine. */
const before = (first, then) => ({
  run: async ({ page }) => {
    const seqs = await page.evaluate(([a, b]) => {
      const log = window.__quaysideIpc ?? [];
      return [log.find((c) => c.cmd === a)?.seq ?? null, log.find((c) => c.cmd === b)?.seq ?? null];
    }, [first, then]);
    if (seqs[0] === null || seqs[1] === null || seqs[0] > seqs[1]) throw new Error(`Expected ${first} before ${then}; the log has them at ${seqs.join(" and ")}.`);
  },
  title: `${first} goes before ${then}`,
});

export const flows = [
  {
    id: "saver-off",
    title: "With the flag off nothing rests, and a link to its settings opens Labs at its flag to turn it on",
    route: SAVER,
    scenario: "w2-resource-saver-awake",
    steps: [
      // Settings has no Resource saver section until the flag is on.
      { expectUrl: "#/settings?section=labs&flag=resource-saver" },
      { expect: { css: "#settings-resource-saver" }, count: 0 },
      { expect: bar, count: 0 },
      // While it's off, an action goes straight to the engine and nothing counts it as use.
      { go: "#/containers" },
      { click: { role: "button", name: "Start scratchpad" } },
      { expectIpc: { command: "container_action", args: { engine: "docker", action: "start" } } },
      { expectIpc: { command: "resource_saver_touch", count: 0 } },
      { expectIpc: { command: "engine_wake", count: 0 } },
      { go: SAVER },
      { expectUrl: "#/settings?section=labs&flag=resource-saver" },
      { click: { css: "#labs-flag-resource-saver .labs-switch" } },
      { expect: { role: "group", name: "Turn on Resource saver?" } },
      { expect: { text: "Stops idle engines and starts them on demand" } },
      { shot: "confirm" },
      { click: { role: "button", name: "Turn On", exact: true } },
      { expectIpc: { command: "features_set", args: { id: "resource-saver", on: true } } },
      { expect: { role: "switch", name: "Resource saver" }, state: "checked" },
      { go: SAVER },
      { expect: restDocker },
      // scratchpad runs now, so Docker Engine stays up.
      { expect: { text: "1 container is running, so Docker Engine stays awake." } },
      { expect: { role: "button", name: "Rest Now" }, state: "disabled" },
      { expect: { text: /Stops its WSL distro, Ubuntu-24\.04, when nothing else runs in it/ } },
    ],
  },
  {
    id: "saver-resting",
    title: "A resting engine shows a moon and a banner, holds the window's reads, and Wake Now brings it back",
    route: "#/containers",
    flags: ["resource-saver"],
    scenario: "w2-resource-saver-resting",
    steps: [
      { waitFor: banner("Docker Engine is resting") },
      { expect: { text: /Quayside stopped it at 10:20 AM after 10 minutes idle and freed 1\.4 GB\. Lists show what it had then\./ } },
      { expect: lamp("Resting") },
      // Lists show what the engine had when it rested.
      { expect: { role: "button", name: "Start shop-api-1" } },
      { shot: "resting" },
      // Opening a page reads nothing from the resting engine: lists wait until it wakes.
      { go: "#/images" },
      { expectIpc: { command: "images_list", count: 0 } },
      { expectIpc: { command: "engine_wake", count: 0 } },
      { click: { role: "button", name: "Wake Now" } },
      { expectIpc: { command: "engine_wake", args: { engine: "docker" }, count: 1 } },
      { expect: banner("Waking Docker Engine") },
      { expect: { text: "Docker Engine is awake" }, timeout: 8_000 },
      { expect: { text: "It woke in 3.6 s." } },
      { expect: bar, count: 0 },
      // The read it held goes once the engine is awake.
      { expectIpc: { command: "images_list", args: { engine: "docker" } } },
      { expect: lamp("Resting"), count: 0 },
    ],
  },
  {
    id: "saver-action-wakes",
    title: "Starting a container on a resting engine wakes it first, then starts it",
    route: "#/containers",
    flags: ["resource-saver"],
    scenario: "w2-resource-saver-resting",
    steps: [
      { waitFor: banner("Docker Engine is resting") },
      { click: { role: "button", name: "Start scratchpad" } },
      { expectIpc: { command: "engine_wake", args: { engine: "docker" }, count: 1 } },
      { expectIpc: { command: "container_action", args: { engine: "docker", action: "start" } }, timeout: 8_000 },
      before("engine_wake", "container_action"),
      { expect: bar, count: 0 },
    ],
  },
  {
    id: "saver-wake-fails",
    title: "When waking fails, the banner says why and Try Again wakes it again",
    route: "#/containers",
    flags: ["resource-saver"],
    scenario: "w2-resource-saver-wake-fails",
    steps: [
      { click: { role: "button", name: "Wake Now" } },
      { expectIpc: { command: "engine_wake", args: { engine: "docker" } } },
      { expect: banner("Docker Engine didn't wake"), timeout: 8_000 },
      { expect: { css: ".saver-bar", hasText: "HCS_E_HYPERV_NOT_INSTALLED" } },
      { expect: { css: ".saver-bar", hasText: "(Wsl/Service/CreateInstance/HCS_E_HYPERV_NOT_INSTALLED). Lists show what it had at 10:20 AM." } },
      { expect: lamp("Didn't wake") },
      { shot: "wake-failed" },
      { click: { role: "button", name: "Try Again" } },
      { expectIpc: { command: "engine_wake", args: { engine: "docker" }, count: 1 } },
    ],
  },
  {
    id: "saver-settings",
    title: "Settings says when the engine rests, saves a new idle time, and Rest Now rests it",
    route: SAVER,
    flags: ["resource-saver"],
    scenario: "w2-resource-saver-awake",
    steps: [
      { expect: { text: "Docker Engine rests at 10:40 AM if nothing uses it before then." } },
      { expect: { text: "Lets go of its session, which WSL Containers stops after 30 seconds idle." } },
      { expect: { role: "radiogroup", name: "Rest WSL Containers after" } },
      { expect: { role: "radiogroup", name: "Rest Podman after" } },
      { expect: { role: "switch", name: "Stay awake while Quayside's Kubernetes cluster runs" }, state: "checked" },
      { expect: { text: "Docker Engine last woke at 9:45 AM. It woke in 3.6 s for docker. It should take under 5 s. Diagnostics lists the last ten." } },
      { shot: "settings" },
      { click: { text: "30 min", exact: true, within: restDocker } },
      { expectIpc: { command: "resource_saver_set", args: { settings: { minutes: { docker: 30 } } } } },
      { expect: { text: "Docker Engine rests at 11:00 AM if nothing uses it before then." } },
      { click: { css: '.setting:has-text("Stay awake while Watch follows an app") .switch-track' } },
      { expectIpc: { command: "resource_saver_set", args: { settings: { minutes: { docker: 30 }, awakeForWatch: false } } } },
      { click: { role: "button", name: "Rest Now" } },
      { expectIpc: { command: "engine_rest", args: { engine: "docker" } } },
      { expect: banner("Docker Engine is going to rest") },
      { expect: banner("Docker Engine is resting"), timeout: 8_000 },
      { expect: { css: ".saver-bar", hasText: "when you asked and freed 1.4 GB" } },
      { expect: { role: "button", name: "Wake Now" } },
    ],
  },
  {
    id: "saver-kept",
    title: "When a terminal keeps the distro up, Settings says so and Rest Now leaves it awake",
    route: SAVER,
    flags: ["resource-saver"],
    scenario: "w2-resource-saver-kept",
    steps: [
      { expect: { text: "Quayside left Ubuntu-24.04 running because another program runs in it, such as a terminal. Docker Engine rests once they close." } },
      { click: { role: "button", name: "Rest Now" } },
      { expectIpc: { command: "engine_rest", args: { engine: "docker" } } },
      { expect: { text: "Docker Engine stays awake" }, timeout: 8_000 },
      { expect: banner("Docker Engine is resting"), count: 0 },
    ],
  },
  {
    id: "saver-in-use",
    title: "With containers running, the engine in use stays awake and Rest Now waits",
    route: SAVER,
    flags: ["resource-saver"],
    steps: [
      { expect: { text: /\d+ containers are running, so WSL Containers stays awake\./ } },
      { expect: { role: "button", name: "Rest Now" }, state: "disabled" },
      { expect: { text: "Lets go of its session, which WSL Containers stops after 30 seconds idle." } },
    ],
  },
  {
    id: "saver-linux",
    title: "On Linux, Docker Engine and Podman run on the computer itself and don't rest",
    route: SAVER,
    flags: ["resource-saver"],
    os: "linux",
    steps: [
      { expect: { text: "Docker Engine runs as a service on this computer, so it doesn't rest." } },
      { expect: { text: "Podman runs containers directly on this computer, with no machine to stop." } },
      { expect: { text: "Doesn't rest", exact: true }, count: 2 },
      { expect: { role: "button", name: "Rest Now" }, count: 0 },
      { expect: restDocker, count: 0 },
    ],
  },
  {
    id: "saver-turn-off",
    title: "Turning the flag off while the engine rests wakes it",
    route: "#/settings?section=labs",
    flags: ["resource-saver"],
    scenario: "w2-resource-saver-resting",
    steps: [
      { waitFor: banner("Docker Engine is resting") },
      { click: { css: '.labs-flag:has-text("Resource saver") .labs-switch' } },
      { expectIpc: { command: "features_set", args: { id: "resource-saver", on: false } } },
      { expect: bar, count: 0 },
      { expect: lamp("Resting"), count: 0 },
    ],
  },
  {
    id: "saver-small-window",
    title: "The banner and Settings fit the smallest window",
    route: "#/containers",
    flags: ["resource-saver"],
    scenario: "w2-resource-saver-resting",
    viewport: { width: 960, height: 640 },
    steps: [
      { waitFor: banner("Docker Engine is resting") },
      {
        run: async ({ page }) => {
          const wide = await page.evaluate(() => [...document.querySelectorAll(".saver-bar")].some((el) => el.scrollWidth > el.clientWidth + 1));
          if (wide) throw new Error("The banner scrolls sideways at 960x640.");
        },
        title: "The banner doesn't scroll sideways",
      },
      { expect: { role: "button", name: "Wake Now" }, state: "visible" },
      { go: SAVER },
      { expect: restDocker },
      {
        run: async ({ page }) => {
          const wide = await page.evaluate(() => [...document.querySelectorAll(".saver-engines, #settings-resource-saver")].some((el) => el.scrollWidth > el.clientWidth + 1));
          if (wide) throw new Error("Settings > Resource saver scrolls sideways at 960x640.");
        },
        title: "Settings doesn't scroll sideways",
      },
      { shot: "small-window" },
    ],
  },
];

export const a11y = [
  { id: "saver-resting", route: "?flags=resource-saver&scenario=w2-resource-saver-resting#/containers" },
  { id: "saver-wake-failed", route: "?flags=resource-saver&scenario=w2-resource-saver-wake-fails#/containers", steps: [{ wait: 800 }, { click: { role: "button", name: "Wake Now" } }, { wait: 2_000 }] },
  { id: "saver-settings", route: `?flags=resource-saver&scenario=w2-resource-saver-awake${SAVER}`, probe: ".saver-engines" },
  // Off, a link to its section opens Labs at the flag.
  { id: "saver-settings-off", route: "#/settings?section=labs&flag=resource-saver", steps: [{ wait: 900 }] },
];
