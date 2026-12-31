// Validate, optimize and secure in the Dockerfile editor (docs/specs/dockerfile-editor.md, "Validate,
// optimize, secure"): the last build's step times, the security checks and the base image's end of
// life, a scan of the base image, and BuildKit's checks, with the states around them. Scenarios and
// the legacy Dockerfiles come from demo/fixtures/features/dockerfile-insights.ts.
const SHOP_API = "C:\\Users\\dev\\src\\shop\\api\\Dockerfile";
const STOREFRONT = "C:\\src\\storefront\\api\\Dockerfile";
const LEGACY = "C:\\src\\legacy\\api\\Dockerfile";
const BROKEN = "C:\\src\\legacy\\worker\\Dockerfile";
const SCENARIO = "dockerfile-insights";

const at = (path, tab) => `#/builds/dockerfile?path=${encodeURIComponent(path)}&tab=${tab}`;
const editor = { css: ".cm-content" };
const button = (name) => ({ role: "button", name, exact: true });
const only = (id) => (fixes) => Array.isArray(fixes) && fixes.length === 1 && fixes[0] === id;

export const flows = [
  {
    id: "dockerfile-insights-optimize",
    title: "See how long each step of the last build took and jump to the slowest",
    route: at(SHOP_API, "optimize"),
    steps: [
      { expect: { role: "tab", name: "Optimize" }, state: "selected" },
      { expect: { role: "heading", name: "Last build" } },
      { expect: { role: "list", name: "Slowest steps" } },
      { expect: { role: "listitem", hasText: "RUN npm run build", within: { role: "list", name: "Slowest steps" } }, text: "6.8 s" },
      { expect: { css: ".cm-df-note", hasText: "6.8 s" } },
      { shot: "optimize" },
      { click: { role: "button", name: "Line 8: RUN npm run build" } },
      { expect: editor, state: "focused" },
      { expect: { css: ".cm-activeLine", hasText: "RUN npm run build" } },
    ],
  },
  {
    id: "dockerfile-insights-security",
    title: "Find the token, keys and risky steps in a legacy Dockerfile and fix the download",
    route: at(LEGACY, "security"),
    steps: [
      { expect: { role: "tab", name: /^Security \(\d+\)$/ } },
      { expect: { text: "A GitHub token is written in the Dockerfile" } },
      { expect: { text: "COPY puts .npmrc in the image" } },
      { expect: { text: "COPY puts .env in the image" } },
      { expect: { text: "This RUN uses the host's network" } },
      { expect: { text: "Node.js 16: security fixes ended on Sep 11, 2023" } },
      { expect: { text: "Debian 11 (bullseye): security fixes ended on Aug 31, 2026" } },
      { expect: { text: "End-of-life dates from endoflife.date, as of Dec 31, 2026." } },
      { shot: "security" },
      { click: { role: "button", name: "Fix: curl skips the certificate check" } },
      { expectIpc: { cmd: "craft_dockerfile_fix_text", args: { fixes: only("insecure-download:11") } } },
      { expect: editor, text: "RUN curl -fsSL https://downloads.example.com" },
      { expect: { text: "curl skips the certificate check" }, count: 0 },
    ],
  },
  {
    id: "dockerfile-insights-end-of-life",
    title: "Move both stages off Node.js 16 after reviewing the fixes",
    route: at(LEGACY, "security"),
    steps: [
      { click: { role: "button", name: /^Review \d+ Fixes…$/ } },
      { expect: { role: "dialog", name: /^Make \d+ fixes\?$/ } },
      { expect: { role: "dialog" }, text: "node:26-slim" },
      { shot: "review" },
      { click: button("Make Fixes") },
      { expect: { role: "dialog" }, count: 0 },
      { expect: editor, text: "FROM node:26 AS build" },
      { expect: editor, text: "FROM node:26-slim" },
      { expect: { text: "Node.js 26: security fixes until Apr 30, 2029" } },
      { expect: { text: "Node.js 16 is past its end of life" }, count: 0 },
    ],
  },
  {
    id: "dockerfile-insights-pin",
    title: "Pin the final stage's base image to the digest its tag points to",
    route: at(LEGACY, "security"),
    steps: [
      { expect: { text: "The tag can move to a different image between builds" } },
      { click: button("Pin to Digest") },
      { expectIpc: { cmd: "registry_tag_details", args: { reference: "node:16-bullseye-slim" } } },
      { expect: editor, text: /FROM node:16-bullseye-slim@sha256:[0-9a-f]{64}/ },
      { expect: { text: "Pinned to a digest, so every build gets the same image" } },
    ],
  },
  {
    id: "dockerfile-insights-scan",
    title: "Scan the base image for vulnerabilities, pulling it first",
    route: at(LEGACY, "security"),
    steps: [
      { expect: { text: "Not scanned yet." } },
      { expectIpc: { cmd: "security_scan", count: 0 } },
      { click: button("Scan Base Image") },
      { expectIpc: { cmd: "image_pull", args: { reference: "node:16-bullseye-slim" } } },
      { expect: { text: /^Scanned .* with Trivy/ }, timeout: 20_000 },
      { expect: { role: "link", name: "Open Report" } },
      { shot: "scanned" },
    ],
  },
  {
    id: "dockerfile-insights-scanned",
    title: "Read the last scan of the base image without scanning again",
    route: at(LEGACY, "security"),
    scenario: `${SCENARIO}-scanned`,
    steps: [
      { expect: { text: /^Scanned .* with Trivy/ } },
      { expectIpc: { cmd: "security_scan", count: 0 } },
      { expect: button("Scan Again") },
    ],
  },
  {
    id: "dockerfile-insights-no-scanner",
    title: "Learn that scanning the base image needs a scanner, and where to get one",
    route: at(LEGACY, "security"),
    scenario: `${SCENARIO}-no-scanner`,
    steps: [
      { expect: { text: "Scanning for vulnerabilities needs Trivy or Grype" } },
      // Quayside installs Trivy itself on Windows; elsewhere it links to Trivy's install steps.
      { expect: { role: "button", name: /^(Get|How to Install) Trivy/ } },
      { expect: button("Scan Base Image"), count: 0 },
    ],
  },
  {
    id: "dockerfile-insights-validate",
    title: "Run BuildKit's checks on the text in the editor, then again after a change",
    route: at(STOREFRONT, "validate"),
    query: { engine: "docker" },
    steps: [
      { expectIpc: { cmd: "craft_dockerfile_validate", count: 0 } },
      { click: button("Validate") },
      { expectIpc: { cmd: "craft_dockerfile_validate", args: { engine: "docker", path: STOREFRONT } } },
      { expect: { role: "list", name: "BuildKit's warnings" }, timeout: 10_000 },
      { expect: { role: "listitem", hasText: "WorkdirRelativePath" }, text: "Quayside agrees" },
      { expect: { role: "listitem", hasText: "JSONArgsRecommended" }, text: "Quayside agrees" },
      { shot: "validate" },
      { click: { role: "button", name: /^Line 3: / } },
      { expect: editor, state: "focused" },
      { press: "End" },
      { type: "/" },
      { expect: { text: "The text changed since this check." }, timeout: 5_000 },
      { click: button("Validate Again") },
      { expect: { text: "The text changed since this check." }, count: 0, timeout: 10_000 },
    ],
  },
  {
    id: "dockerfile-insights-validate-cancel",
    title: "Cancel BuildKit's checks while they run",
    route: at(STOREFRONT, "validate"),
    query: { engine: "docker" },
    steps: [
      { click: button("Validate") },
      { click: button("Cancel") },
      { expectIpc: { cmd: "job_cancel" } },
      { expect: { text: "The check was cancelled." } },
      { expect: button("Validate") },
    ],
  },
  {
    id: "dockerfile-insights-validate-error",
    title: "See the line BuildKit can't read and jump to it",
    route: at(BROKEN, "validate"),
    query: { engine: "docker" },
    steps: [
      { click: button("Validate") },
      { expect: { text: "BuildKit can't read this Dockerfile" }, timeout: 10_000 },
      { expect: { text: "unknown instruction: RUNN" } },
      { shot: "parse-error" },
      { click: { role: "button", name: /^Line 4: / } },
      { expect: editor, state: "focused" },
      { expect: { css: ".cm-activeLine", hasText: "RUNN pip install" } },
    ],
  },
  {
    id: "dockerfile-insights-old-buildx",
    title: "Learn that this Docker's Buildx is too old for BuildKit's checks",
    route: at(STOREFRONT, "validate"),
    query: { engine: "docker" },
    scenario: `${SCENARIO}-old-buildx`,
    steps: [
      { click: button("Validate") },
      { expect: { text: "BuildKit couldn't check the Dockerfile" }, timeout: 10_000 },
      { expect: { role: "alert", text: "Check api/Dockerfile with BuildKit failed" } },
      { expect: { text: "they need Buildx 0.15 or later" } },
    ],
  },
  {
    id: "dockerfile-insights-unsupported",
    title: "See why Podman can't run BuildKit's checks",
    route: at(STOREFRONT, "validate"),
    query: { engine: "podman" },
    steps: [
      { expect: { text: "Podman can't run BuildKit's checks" } },
      { expect: { text: "Podman builds with Buildah" } },
      { expect: button("Validate"), count: 0 },
      { expectIpc: { cmd: "craft_dockerfile_validate", count: 0 } },
    ],
  },
  {
    id: "dockerfile-insights-small-window",
    title: "Read the security findings in the smallest window, in the dark theme",
    route: at(LEGACY, "security"),
    viewport: { width: 960, height: 640 },
    theme: "dark",
    steps: [
      { expect: { text: "A GitHub token is written in the Dockerfile" } },
      { expect: { text: "Node.js 16: security fixes ended on Sep 11, 2023" } },
      { shot: "security-small-dark" },
    ],
  },
  {
    id: "dockerfile-insights-validate-small-window",
    title: "Read BuildKit's warnings in the smallest window, in the dark theme",
    route: at(STOREFRONT, "validate"),
    query: { engine: "docker" },
    viewport: { width: 960, height: 640 },
    theme: "dark",
    steps: [
      { click: button("Validate") },
      { expect: { role: "list", name: "BuildKit's warnings" }, timeout: 10_000 },
      { shot: "validate-small-dark" },
    ],
  },
];

export const a11y = [
  { id: "dockerfile-insights-optimize", route: at(SHOP_API, "optimize"), steps: [{ wait: 1200 }] },
  { id: "dockerfile-insights-security", route: at(LEGACY, "security"), steps: [{ wait: 1200 }] },
  { id: "dockerfile-insights-scanned", route: `?scenario=${SCENARIO}-scanned${at(LEGACY, "security")}`, steps: [{ wait: 1200 }] },
  { id: "dockerfile-insights-no-scanner", route: `?scenario=${SCENARIO}-no-scanner${at(LEGACY, "security")}`, steps: [{ wait: 1200 }] },
  { id: "dockerfile-insights-validate", route: `?engine=docker${at(STOREFRONT, "validate")}`, steps: [{ wait: 1200 }, { click: button("Validate") }, { wait: 1500 }], probe: ".dfi" },
  { id: "dockerfile-insights-validate-error", route: `?engine=docker${at(BROKEN, "validate")}`, steps: [{ wait: 1200 }, { click: button("Validate") }, { wait: 1500 }], probe: "[role=alert]" },
  { id: "dockerfile-insights-unsupported", route: `?engine=podman${at(STOREFRONT, "validate")}`, steps: [{ wait: 1200 }] },
];
