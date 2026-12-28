// Energy estimates (docs/specs/w3-energy.md): journeys for the flow runner (e2e/flows.mjs) and extra
// routes for the accessibility audit (e2e/a11y-demo.mjs).
//
// Fixtures are in demo/fixtures/features/w3-energy.ts. On Windows the demo is a laptop with 16 CPUs
// and a 28 W processor, whose WSL Containers' VM runs the shop app. In w3-energy-battery it's on
// battery, drawing 11.4 W with 64% left, and Docker Engine's side of WSL's VM has kept 6% of a CPU
// busy for 14 minutes with no container running. The Mac counts each process's energy itself.

const STATS = "#/containers/shop-api-1?tab=stats";
const CONTAINERS = "#/containers";
const at = (scenario, route) => `?scenario=w3-energy-${scenario}&flags=energy${route}`;
/** A chart on the Stats tab, by its caption. */
const chart = (caption) => ({ css: "figure.chart", hasText: caption });
const NOTE = { role: "button", name: "Docker Engine busy while idle, on battery" };
const POPOVER = { role: "dialog", name: "Energy on battery" };
const engineRow = (label) => ({ role: "listitem", hasText: label, within: { role: "list", name: "Engines on this computer" } });

/** Extra routes for e2e/a11y-demo.mjs, in its ROUTES shape. `--only energy` runs them all. */
export const a11y = [
  { id: "energy-stats", route: `?flags=energy${STATS}`, steps: [{ wait: 1500 }], probe: ".energy-stats" },
  { id: "energy-status", route: at("battery", CONTAINERS), steps: [{ wait: 900 }, { click: { role: "button", name: /busy while idle/ } }, { wait: 500 }], probe: ".energy-pop" },
  { id: "energy-stats-error", route: at("error", STATS), steps: [{ wait: 1500 }], probe: ".energy-stats-note" },
  { id: "energy-insight", route: at("battery", "#/ai?insight=engineIdleCpu%3Adocker"), steps: [{ wait: 1500 }] },
];

export const flows = [
  {
    id: "energy-stats",
    title: "See what a container's CPU time costs in watts beside what its engine's VM draws, on its Stats tab",
    route: STATS,
    flags: ["energy"],
    steps: [
      { waitFor: { css: ".energy-stats" } },
      { expectIpc: { command: "energy_sample" } },
      { expect: chart("Energy (estimated)"), text: /\d W/ },
      { expect: chart("Energy (estimated)"), text: /Peak \d/ },
      { expect: chart("WSL Containers' VM (estimated)"), text: /1\.1 W/ },
      { expect: chart("WSL Containers' VM (estimated)"), text: /31% of a CPU · this container is \d+% of it/ },
      {
        expect: { css: ".energy-stats-caption" },
        text: "Estimated from CPU time and a model of a 28 W laptop processor. On battery, Quayside measures the processor's power from the battery's discharge. Energy is sampled every 10 seconds while this tab is open.",
      },
      { shot: "stats" },
      { axe: { include: ".energy-stats" } },
    ],
  },
  {
    id: "energy-off",
    title: "With energy estimates off, the Stats tab has no energy charts and nothing samples",
    route: STATS,
    steps: [
      { waitFor: chart("CPU") },
      { expect: { css: ".energy-stats" }, count: 0 },
      { expect: { css: ".statusbar-energy" }, count: 0 },
      { wait: 1500 },
      { expectIpc: { command: "energy_sample", count: 0 } },
      { expectIpc: { command: "energy_status", count: 0 } },
    ],
  },
  {
    id: "energy-turn-on",
    title: "Turn on energy estimates in Labs after reading what they change, and the Stats tab charts energy",
    route: "#/settings?section=labs",
    steps: [
      { waitFor: { role: "switch", name: "Energy estimates" } },
      { expect: { css: '.labs-flag:has-text("Energy estimates")', text: "Estimates the power engines and containers use from their CPU time and a power model of this computer." } },
      // Keys, since the demo's update toast can land over the switch.
      { press: "Space", on: { role: "switch", name: "Energy estimates" } },
      { expect: { role: "group", name: "Turn on Energy estimates?" } },
      { expect: { text: "Samples power and CPU use every 10 seconds on battery" } },
      { shot: "labs-confirm" },
      { press: "Enter", on: { role: "button", name: "Turn On", exact: true } },
      { expectIpc: { command: "features_set", args: { id: "energy", on: true } } },
      { expect: { role: "switch", name: "Energy estimates" }, state: "checked" },
      { go: STATS },
      { waitFor: chart("Energy (estimated)") },
      { expectIpc: { command: "energy_sample" } },
    ],
  },
  {
    id: "energy-idle-on-battery",
    title: "On battery, the status bar names an engine busy with nothing running; its popover says what each engine costs and leads to the insight",
    route: CONTAINERS,
    scenario: "w3-energy-battery",
    flags: ["energy"],
    steps: [
      { waitFor: NOTE },
      { expectIpc: { command: "energy_status", count: 1 } },
      { shot: "note" },
      { click: NOTE },
      { expect: POPOVER },
      { expect: { css: ".energy-pop-draw", text: "Drawing 11 W · 64% left" } },
      { expect: engineRow("WSL Containers"), text: "Running containers" },
      { expect: engineRow("Docker Engine"), text: "Busy while idle" },
      { expect: engineRow("Docker Engine"), text: "WSL's VM, shared with your other WSL distros: 6% of a CPU with no container running, for 14 minutes" },
      { expect: engineRow("Docker Engine"), text: "About 0.21 W · 0.4% of the battery an hour" },
      { expect: { css: ".energy-pop-source", text: "Estimated from CPU time and a model of a 28 W laptop processor. Every figure here is an estimate unless it says measured." } },
      { shot: "popover" },
      { axe: { include: ".energy-pop" } },
      { click: { role: "link", name: "Open Insight" } },
      { expectUrl: "#/ai" },
      { expect: { text: "Docker Engine keeps a CPU busy with nothing running" } },
      { expect: { text: /WSL's VM, which Docker Engine shares with your other WSL distros, used 6% of a CPU for 14 minutes/ } },
      { expect: { text: "Stop the engine while you don't need it. Something in another distro may be what keeps WSL's VM busy, so check those too." } },
      { shot: "insight" },
    ],
  },
  {
    id: "energy-idle-small-window",
    title: "The battery note and its popover fit the smallest window",
    route: CONTAINERS,
    scenario: "w3-energy-battery",
    flags: ["energy"],
    viewport: { width: 960, height: 640 },
    steps: [
      { waitFor: NOTE },
      { click: NOTE },
      { expect: POPOVER },
      { expect: engineRow("Docker Engine"), text: "Busy while idle" },
      { shot: "small" },
      { press: "Escape" },
      { expect: POPOVER, count: 0 },
      { expect: NOTE, state: "focused" },
    ],
  },
  {
    id: "energy-mains",
    title: "On mains power the status bar says nothing, while the Stats tab still estimates",
    route: CONTAINERS,
    flags: ["energy"],
    steps: [
      { waitFor: { role: "row", name: /shop-api-1/ } },
      { wait: 1200 },
      { expectIpc: { command: "energy_status", count: 1 } },
      { expect: { css: ".statusbar-energy" }, count: 0 },
    ],
  },
  {
    id: "energy-desktop",
    title: "A desktop without a battery is estimated with a desktop processor, and says it has no battery to measure with",
    route: STATS,
    scenario: "w3-energy-desktop",
    flags: ["energy"],
    steps: [
      { waitFor: chart("Energy (estimated)") },
      { expect: { css: ".energy-stats-caption" }, text: "Estimated from CPU time and a model of a 65 W desktop processor. This PC has no battery to measure the processor's power with." },
    ],
  },
  {
    id: "energy-linux-root",
    title: "On Linux, where only root can read the processor's energy counter, the Stats tab says so and estimates from CPU time",
    route: STATS,
    flags: ["energy"],
    os: "linux",
    steps: [
      { waitFor: chart("Docker Engine's processes (estimated)") },
      { expect: chart("Docker Engine's processes (estimated)"), text: "26% of a CPU" },
      { expect: { css: ".energy-stats-caption" }, text: "Only root can read the processor's energy counter (RAPL) on this computer." },
      { expect: { css: ".statusbar-energy" }, count: 0 },
    ],
  },
  {
    id: "energy-calibrated",
    title: "On battery, once the load has moved, the processor's power is measured from the battery's discharge",
    route: STATS,
    scenario: "w3-energy-calibrated",
    flags: ["energy"],
    steps: [
      { waitFor: chart("Energy (estimated)") },
      { expect: { css: ".energy-stats-caption", text: "Estimated from CPU time, with the processor's power (20 W) measured from the battery's discharge." } },
      { expect: chart("Energy (estimated)"), text: /Peak [\d.]+\sW · at this rate, (under )?[\d.]+% of the battery an hour/ },
      { expect: { css: ".statusbar-energy" }, count: 0 },
    ],
  },
  {
    id: "energy-mac-measured",
    title: "On a Mac, engines' figures are macOS's own energy counts, and a container's is estimated against them",
    route: STATS,
    scenario: "w3-energy-battery",
    flags: ["energy"],
    os: "mac",
    steps: [
      { waitFor: chart("Apple Containers' VMs") },
      { expect: chart("Apple Containers' VMs"), text: "measured" },
      { expect: { css: ".energy-stats-caption", text: "Engines' figures are macOS's own energy counts. Containers' are estimated from their CPU time." } },
      { click: NOTE },
      { expect: engineRow("Docker Engine"), text: "measured" },
      { shot: "mac" },
    ],
  },
  {
    id: "energy-error",
    title: "When this computer's counters can't be read, the Stats tab says why and the other charts carry on",
    route: STATS,
    scenario: "w3-energy-error",
    flags: ["energy"],
    steps: [
      { waitFor: { css: ".energy-stats-note" } },
      { expect: { css: ".energy-stats-note", text: "Quayside couldn't read this computer's counters: the process list didn't answer." } },
      { expect: chart("CPU") },
      { expect: chart("Energy (estimated)"), count: 0 },
      { shot: "error" },
    ],
  },
  {
    id: "energy-remote",
    title: "A remote engine's containers aren't this computer's to estimate, and the Stats tab says so without sampling",
    route: CONTAINERS,
    scenario: "w2-remote-engines-added",
    flags: ["energy"],
    steps: [
      { click: { role: "button", name: /^Engine/ } },
      { waitFor: { text: "dev@build-box · Docker Engine 27.3.1" } },
      { click: { role: "button", name: /^build-box/ } },
      { waitFor: { css: ".statusbar .remote-chip" } },
      { go: STATS },
      { waitFor: { css: ".energy-stats-note" } },
      { expect: { css: ".energy-stats-note", text: "build-box runs on another computer, so Quayside can't estimate the energy its containers use." } },
      { expectIpc: { command: "energy_sample", count: 0 } },
    ],
  },
];
