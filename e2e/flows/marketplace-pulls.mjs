// Real pull counts in the Marketplace (docs/specs/marketplace-pulls.md): end-to-end flows over the
// demo, and the states the accessibility audit visits. Scenarios come from
// demo/fixtures/features/marketplace-pulls.ts; without one, the demo is a visit within a day of the last.

const MARKETPLACE = "#/extensions?tab=marketplace";
const at = (scenario) => `?scenario=marketplace-pulls-${scenario}${MARKETPLACE}`;
const card = (title) => ({ role: "article", name: title, exact: true });
const first = (title, nth = 0) => ({ expect: { role: "article", nth }, attr: { "aria-label": title } });

/** Extra routes for e2e/a11y-demo.mjs, in its ROUTES shape. `--only marketplace-pulls` runs them all. */
export const a11y = [
  { id: "marketplace-pulls-reading", route: at("first-visit"), probe: ".marketplace-bar" },
  { id: "marketplace-pulls-limited", route: at("limited"), steps: [{ wait: 2600 }], probe: ".marketplace-bar" },
  { id: "marketplace-pulls-unreachable", route: at("unreachable"), steps: [{ wait: 2200 }], probe: ".marketplace-bar" },
];

export const flows = [
  {
    id: "marketplace-exact-pulls",
    title: "Open the Marketplace for the first time: the catalog's figures show at once, exact counts fill in without moving the cards, and Most Pulled orders by them",
    route: MARKETPLACE,
    scenario: "marketplace-pulls-first-visit",
    // The rounded figures show until the first batch of exact counts, 1.2 s in at the usual pace: slow
    // enough here that a busy runner finishes the checks before it.
    query: { pace: 3 },
    steps: [
      { waitFor: card("Disk Usage") },
      { expect: card("Disk Usage"), text: "100K+ pulls" },
      { expect: { role: "status" }, text: "Reading exact pull counts from Docker Hub…" },
      // Docker Hub's catalog puts the five most pulled at "100K+", so they tie and go by name.
      first("Aqua Trivy"),
      first("Disk Usage", 1),
      { expectIpc: { cmd: "extensions_pull_counts", args: { images: (images) => images.length === 9 && images[0] === "aquasec/trivy-docker-extension" } } },
      { shot: "rounded" },
      { expect: { css: "[aria-label='Disk Usage'] .extension-pulls[data-exact]" }, text: "2.5M pulls", timeout: 15000 },
      { expect: { css: "[aria-label='Disk Usage'] .visually-hidden" }, text: "2,482,628 pulls", state: "attached" },
      first("Aqua Trivy"),
      { hover: { css: "[aria-label='Disk Usage'] .extension-pulls" } },
      { expect: { role: "tooltip" }, text: "2,482,628 pulls" },
      { expect: { text: "Reading exact pull counts" }, count: 0, timeout: 15000 },
      { expect: card("Redis Insight"), text: "10K+ pulls" },
      { shot: "exact" },
      // The exact counts would order the cards differently, so Sort Again offers it.
      { click: { role: "button", name: "Sort Again" } },
      first("Disk Usage"),
      first("Portainer", 1),
      first("Logs Explorer", 2),
      { expect: { role: "button", name: "Sort Again" }, count: 0 },
      { shot: "sorted" },
      { click: { role: "radio", name: "Name" } },
      first("Anchore"),
      { click: { role: "radio", name: "Most Pulled" } },
      first("Disk Usage"),
      { axe: true },
    ],
  },
  {
    id: "marketplace-pulls-returning",
    title: "Open the Marketplace again within a day: exact counts show at once, most pulled first, and only an extension Docker Hub has no count for is asked about",
    route: MARKETPLACE,
    steps: [
      { waitFor: card("Disk Usage") },
      first("Disk Usage"),
      first("Portainer", 1),
      { expect: card("Portainer"), text: "1.9M pulls" },
      { expect: card("Anchore"), text: "57.9K pulls" },
      { expect: card("Redis Insight"), text: "10K+ pulls" },
      { expectIpc: { cmd: "extensions_pull_counts", args: { images: (images) => images.length === 1 && images[0] === "redis/redis-for-docker-extension" } } },
      { expect: { text: "Reading exact pull counts" }, count: 0 },
    ],
  },
  {
    id: "marketplace-pulls-limited",
    title: "Docker Hub limits requests: the counts it answered are exact, the rest keep the catalog's figure, and the page says why",
    route: MARKETPLACE,
    scenario: "marketplace-pulls-limited",
    steps: [
      { waitFor: { role: "status", text: "Docker Hub is limiting requests" }, timeout: 8000 },
      { expect: card("Aqua Trivy"), text: "696.1K pulls" },
      { expect: card("Portainer"), text: "1.9M pulls" },
      { expect: card("Resource Usage"), text: "100K+ pulls" },
      { expect: card("Grafana"), text: "10K+ pulls" },
      first("Aqua Trivy"),
      { shot: "limited" },
      { axe: true },
    ],
  },
  {
    id: "marketplace-pulls-unreachable",
    title: "Docker Hub can't be reached for exact counts: every card keeps the catalog's figure, and the page says so",
    route: MARKETPLACE,
    scenario: "marketplace-pulls-unreachable",
    viewport: { width: 960, height: 640 },
    theme: "dark",
    steps: [
      { waitFor: { role: "status", text: "Couldn't reach Docker Hub for exact counts" }, timeout: 8000 },
      { expect: card("Disk Usage"), text: "100K+ pulls" },
      { expect: card("Anchore"), text: "7.4K pulls" },
      { expect: { css: ".extension-pulls[data-exact]" }, count: 0 },
      { shot: "unreachable" },
    ],
  },
];
