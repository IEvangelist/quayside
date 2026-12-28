// Docker API pipes someone else holds (a security fix from a review, not a backlog spec): flows over
// the demo, and the states the accessibility audit visits. Scenarios come from
// demo/fixtures/features/sec-dockerapi-pipe.ts, whose sentences are the ones the backend writes
// (src-tauri/src/dockerapi/holder.rs).

const SECTION_ROUTE = "#/settings?section=docker-api";
const SECTION = "#settings-docker-api";
const at = (scenario, route = SECTION_ROUTE) => `?scenario=sec-dockerapi-pipe-${scenario}${route}`;
const DEFAULT = String.raw`\\.\pipe\docker_engine`;
const OWN = String.raw`\\.\pipe\quayside-docker`;
const FALLBACK = String.raw`\\.\pipe\quayside-docker-7c1e9a04d2b85f36a1e0c4d9b72f8e15`;
const ACCOUNT = String.raw`DEV-PC\sam`;
const USE_CONTEXT = { role: "button", name: "Use Quayside's Context" };
const lamp = (label) => ({ css: `${SECTION} .lamp`, hasText: label });

/** Extra routes for e2e/a11y-demo.mjs. `--only sec-dockerapi-pipe` runs them all. */
export const a11y = [
  { id: "sec-dockerapi-pipe-squatted", route: at("squatted") },
  { id: "sec-dockerapi-pipe-sandboxed", route: at("sandboxed") },
  { id: "sec-dockerapi-pipe-insight", route: at("squatted", `#/ai?insight=${encodeURIComponent(`dockerPipeTaken:${DEFAULT}`)}`) },
];

/** Journeys for the flow runner (e2e/flows.mjs). docs/testing.md describes each key and step. */
export const flows = [
  {
    id: "dockerapi-pipe-squatted",
    title: "Another account holds both Docker pipes: Settings names it, says what Docker tools reach, and switches the docker CLI to Quayside's context",
    route: SECTION_ROUTE,
    scenario: "sec-dockerapi-pipe-squatted",
    steps: [
      { waitFor: { role: "heading", name: "Docker API" } },
      {
        expect: {
          text: `Another account on this computer (${ACCOUNT}) holds ${DEFAULT}. Docker tools with no context reach that program, not Quayside or Docker Desktop. Use the quayside context, or sign the other account out.`,
        },
      },
      { expect: { text: `Another account on this computer (${ACCOUNT}) holds ${OWN}, so Quayside serves on a pipe of its own instead.` } },
      { expect: lamp("Another account holds it"), count: 3 },
      // Quayside's own endpoint moved to its fallback, listed with its DOCKER_HOST to copy.
      { expect: { css: `${SECTION} .docker-endpoint-address`, text: FALLBACK } },
      { expect: { text: `holds ${OWN}, so Quayside serves here instead. Set DOCKER_HOST to this address, or use the quayside context.` } },
      { expect: { role: "button", name: "Copy DOCKER_HOST for Quayside's pipe", exact: true } },
      { expect: USE_CONTEXT, count: 1 },
      { shot: "squatted" },
      { click: USE_CONTEXT },
      { expectIpc: { cmd: "docker_context_set", args: { current: true } } },
      { waitFor: { text: "The docker CLI now uses Quayside" } },
      { expect: lamp("Using the quayside context") },
      { expect: USE_CONTEXT, count: 0 },
      { expect: { role: "button", name: "Stop Using It" } },
      { axe: true },
    ],
  },
  {
    id: "dockerapi-pipe-insight",
    title: "The insights say another account holds the Docker pipes, and lead to Settings > Docker API",
    route: `#/ai?insight=${encodeURIComponent(`dockerPipeTaken:${DEFAULT}`)}`,
    scenario: "sec-dockerapi-pipe-squatted",
    steps: [
      { waitFor: { text: `Another account holds ${DEFAULT}` } },
      { expect: { text: `Another account holds ${OWN}` } },
      { expect: { text: "docker login passwords and build contexts included" } },
      { expect: { text: `Quayside serves on ${FALLBACK} instead, and the quayside context follows it.` } },
      { expect: { text: "Docker pipe taken" } },
      { shot: "insight", of: { css: "li.insight", hasText: `Another account holds ${DEFAULT}` } },
      { click: { role: "link", name: "Open Docker API Settings" } },
      { expectUrl: "#/settings" },
      { waitFor: USE_CONTEXT },
    ],
  },
  {
    id: "dockerapi-pipe-sandboxed",
    title: "A sandboxed program holds Windows' default Docker pipe: Settings says to close it, and Quayside keeps its own pipe",
    route: SECTION_ROUTE,
    scenario: "sec-dockerapi-pipe-sandboxed",
    steps: [
      { waitFor: { text: `A sandboxed program running as you (helper.exe) holds ${DEFAULT}.` } },
      { expect: { text: "Use the quayside context, or close helper.exe." } },
      { expect: lamp("A sandboxed program holds it"), count: 2 },
      { expect: { text: FALLBACK }, count: 0 },
      { expect: { text: `holds ${OWN}` }, count: 0 },
      { expect: USE_CONTEXT },
    ],
  },
  {
    id: "dockerapi-pipe-podman",
    title: "Podman running as you serves Windows' default Docker pipe: Settings names it, with no warning",
    route: SECTION_ROUTE,
    scenario: "sec-dockerapi-pipe-podman",
    steps: [
      { waitFor: { text: "Podman already serves this pipe, so Quayside leaves it alone." } },
      { expect: lamp("In use by another program") },
      { expect: { text: `holds ${DEFAULT}` }, count: 0 },
      { expect: lamp("Another account holds it"), count: 0 },
      { expect: USE_CONTEXT, count: 0 },
    ],
  },
  {
    id: "dockerapi-pipe-off",
    title: "With the Docker API turned off, Settings has no pipes to warn about",
    route: SECTION_ROUTE,
    scenario: "sec-dockerapi-pipe-squatted",
    steps: [
      { waitFor: USE_CONTEXT },
      { click: { role: "switch", name: "Docker API", exact: true }, force: true },
      { expectIpc: { cmd: "docker_api_set", args: { enabled: false } } },
      { waitFor: { text: "Off. Docker clients can't reach Quayside's engine." } },
      { expect: USE_CONTEXT, count: 0 },
      { expect: lamp("Another account holds it"), count: 0 },
    ],
  },
  {
    id: "dockerapi-pipe-mac",
    title: "On a Mac, Docker clients use a socket in a folder only you can open, so there's no pipe to warn about",
    route: SECTION_ROUTE,
    scenario: "sec-dockerapi-pipe-squatted",
    os: "mac",
    steps: [
      { waitFor: { role: "heading", name: "Docker API" } },
      { expect: lamp("Listening") },
      { expect: lamp("Another account holds it"), count: 0 },
      { expect: USE_CONTEXT, count: 0 },
    ],
  },
  {
    id: "dockerapi-pipe-small-dark",
    title: "The warnings fit the smallest window in dark mode",
    route: SECTION_ROUTE,
    scenario: "sec-dockerapi-pipe-squatted",
    theme: "dark",
    viewport: { width: 960, height: 640 },
    steps: [
      { waitFor: USE_CONTEXT },
      { shot: "small-dark" },
      { run: ({ page }) => page.locator(`${SECTION} .docker-endpoints`).scrollIntoViewIfNeeded(), title: "Scroll to where clients connect" },
      { shot: "small-dark-endpoints" },
      { axe: true },
    ],
  },
];
