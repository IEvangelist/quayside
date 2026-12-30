// Startup waits only for the engine in use: its containers show as soon as it answers, while
// Quayside is still looking for the other engines, which join the engine list once they answer
// (docs/specs/retro-0.12.md, retro-engine-calls).
const plate = { role: "button", name: /Change engine$/ };
const looking = { text: "Looking for other engines…" };
const docker = { role: "button", name: /Docker Engine/, within: { role: "dialog", name: "Container engines" } };
const firstRow = { role: "row", name: /shop-api-1/ };

export const a11y = [
  {
    id: "engine-switcher-looking",
    route: "?scenario=retro-engine-calls-slow-detection#/containers",
    steps: [{ click: { role: "button", name: /^Engine/ } }, { wait: 300 }],
    probe: ".engine-popover",
  },
];

export const flows = [
  {
    id: "retro-engine-calls-first-rows",
    title: "The engine in use shows its containers while Quayside still looks for the other engines, which join the list once they answer",
    route: "#/containers",
    scenario: "retro-engine-calls-slow-detection",
    steps: [
      { expect: firstRow },
      { expectIpc: { cmd: "engines_found" } },
      { click: plate },
      { expect: looking },
      // Nothing claims the engines not found yet aren't on this computer.
      { expect: { css: ".engine-card2[data-elsewhere]" }, count: 0 },
      { shot: "still-looking" },
      { expect: docker, timeout: 25_000 },
      { expect: looking, count: 0 },
      { shot: "every-engine" },
    ],
  },
  {
    id: "retro-engine-calls-detection-fails",
    title: "When looking for the other engines fails, the window asks for the engines again",
    route: "#/containers",
    scenario: "retro-engine-calls-detection-fails",
    steps: [
      { expect: firstRow },
      { expectIpc: { cmd: "engines_detect" } },
      { click: plate },
      { expect: docker },
      { expect: looking, count: 0 },
    ],
  },
  {
    id: "retro-engine-calls-all-at-once",
    title: "With every engine answering at startup, nothing says Quayside is still looking",
    route: "#/containers",
    steps: [
      { expect: firstRow },
      { expectIpc: { cmd: "engines_found", count: 0 } },
      { click: plate },
      { expect: docker },
      { expect: looking, count: 0 },
    ],
  },
];
