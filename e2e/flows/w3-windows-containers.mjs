// Windows containers (docs/specs/w3-windows-containers.md): journeys for the flow runner
// (e2e/flows.mjs) and extra routes for the accessibility audit (e2e/a11y-demo.mjs).
//
// Fixtures are in demo/fixtures/features/w3-windows-containers.ts. The demo PC is Windows 11 Pro
// 24H2 (build 26100) without Hyper-V. With the flag on and no scenario, Windows' Containers feature
// is already on and nothing is installed, so Set Up runs straight through to a running engine.
// `?engine=windows` starts the demo on Windows containers, set up and running, with an IIS app, an
// ASP.NET app built for Windows Server 2019 and Nano Server images.

const FLAG = ["windows-containers"];
const PAGE = "#/windows-containers";
const at = (state, route = PAGE) => `?scenario=w3-windows-containers-${state}&flags=windows-containers${route}`;
const CARD = { role: "region", name: "What Set Up changes" };
const TIMELINE = { role: "list", name: "Setting up Windows containers" };
const step = (title) => ({ role: "listitem", hasText: title, within: TIMELINE });
const ASPNET = "mcr.microsoft.com/dotnet/framework/aspnet:4.8.1-windowsservercore-ltsc2019";
const NANO = "mcr.microsoft.com/windows/nanoserver:ltsc2025";
/** A row by its image reference; a string name matches as a substring. */
const imageRow = (name) => ({ role: "row", name });

/** Extra routes for e2e/a11y-demo.mjs, in its ROUTES shape. `--only windows` runs them all. */
export const a11y = [
  { id: "windows-off", route: PAGE, steps: [{ wait: 800 }], probe: ".win-page" },
  { id: "windows-setup", route: at("setup"), steps: [{ wait: 1200 }], probe: ".win-approval" },
  { id: "windows-ready", route: at("ready"), steps: [{ wait: 1200 }], probe: ".win-fits" },
  { id: "windows-home", route: at("home"), steps: [{ wait: 1200 }], probe: ".trace-detail" },
  { id: "windows-images", route: `?engine=windows&flags=windows-containers#/images`, steps: [{ wait: 1500 }], probe: ".update-cell" },
  {
    id: "windows-run",
    route: `?engine=windows&flags=windows-containers#/images`,
    steps: [{ wait: 1500 }, { click: { role: "button", name: `More actions for ${ASPNET}` } }, { click: { role: "menuitem", name: "Run…" } }, { wait: 900 }],
    probe: "[data-section=isolation]",
  },
];

export const flows = [
  {
    id: "windows-off",
    title: "With Windows containers off, their page says how to turn them on, and nothing reads Windows",
    route: PAGE,
    steps: [
      { expect: { role: "heading", name: "Windows containers", exact: true } },
      { expect: { text: "Windows containers are off" } },
      { expect: { role: "link", name: "Turn On in Labs" } },
      { wait: 800 },
      { expectIpc: { cmd: "windows_engine_status", count: 0 } },
      { click: { role: "button", name: /^Engine / } },
      { expect: { role: "dialog", name: "Container engines" } },
      { expect: { role: "listitem", hasText: "Windows Containers" }, count: 0 },
      { press: "Escape" },
      { go: "#/settings?section=windows-containers" },
      // Settings has no Windows containers section while they're off: the link opens Labs at the flag.
      { expectUrl: "#/settings?section=labs&flag=windows-containers" },
      { expect: { css: "#settings-windows-containers" }, count: 0 },
      { expect: { role: "switch", name: "Windows containers" }, state: "unchecked" },
    ],
  },
  {
    id: "windows-turn-on",
    title: "Turn on Windows containers in Labs after reading what they change, and their setup page opens on what Set Up does",
    route: "#/windows-containers",
    steps: [
      { click: { role: "link", name: "Turn On in Labs" } },
      { expect: { role: "group", name: "Turn on Windows containers?" } },
      { expect: { text: "Asks for administrator rights once, to turn on Windows' Containers feature and install the service" } },
      { expect: { text: "Downloads Docker's Windows engine, about 52 MB" } },
      { shot: "labs-confirm" },
      { press: "Enter", on: { role: "button", name: "Turn On", exact: true } },
      { expectIpc: { cmd: "features_set", args: { id: "windows-containers", on: true } } },
      { expect: { role: "switch", name: "Windows containers" }, state: "checked" },
      { go: PAGE },
      { expect: CARD },
    ],
  },
  {
    id: "windows-set-up",
    title: "Set up Windows containers from the engine switcher, after reading what changes, then use them",
    route: "#/containers",
    flags: FLAG,
    timeout: 90_000,
    steps: [
      { click: { role: "button", name: /^Engine / } },
      { click: { role: "button", name: /Windows Containers.*Set Up…/ } },
      { expectUrl: PAGE },
      { expect: { text: /Not set up: Set Up makes the changes below/ } },
      { expect: { role: "listitem", within: CARD }, count: 5 },
      // The chips are uppercase on screen, so their words match in any case.
      { expect: { role: "listitem", within: CARD, hasText: "Download Docker 29.10.2 for Windows (52 MB) from download.docker.com" }, text: /^(?!.*administrator)/i },
      { expect: { role: "listitem", within: CARD, hasText: "Register the service quayside-windows-engine" }, text: /administrator/i },
      { expect: { role: "listitem", within: CARD, hasText: "Containers feature" }, count: 0 },
      { expect: step("Containers feature"), text: "On." },
      { expect: step("Docker's Windows engine"), text: "Set Up downloads Docker 29.10.2 for Windows" },
      { shot: "approval" },
      { axe: { include: ".win-page" } },
      { click: { role: "button", name: "Set Up", exact: true } },
      { expectIpc: { cmd: "windows_engine_setup", args: { hyperv: false } } },
      { expect: CARD, count: 0 },
      { expect: { css: ".win-progress-line" } },
      { expect: { text: /Running: Docker's Windows engine 29\.10\.2 is running/ }, timeout: 20_000 },
      { expect: step("Engine service"), text: "Running Docker Engine 29.10.2." },
      { expect: { role: "list", name: "Which Windows base images run on this PC" } },
      { expect: { role: "listitem", hasText: "Windows Server 2019", within: { role: "list", name: "Which Windows base images run on this PC" } }, text: "Needs Hyper-V" },
      { expect: { role: "listitem", hasText: "Windows Server 2022", within: { role: "list", name: "Which Windows base images run on this PC" } }, text: "Runs here" },
      { shot: "ready" },
      { click: { role: "button", name: "Use Windows Containers" } },
      { expectIpc: { cmd: "engine_select", args: { kind: "windows" } } },
      { expectUrl: "#/containers" },
      { expect: { role: "row", name: /orders-iis-1/ } },
      { expect: { role: "button", name: /^Engine Windows Containers/ } },
      { shot: "containers" },
    ],
  },
  {
    id: "windows-set-up-hyperv",
    title: "Tick Hyper-V before Set Up, and both Windows features wait for Windows to restart",
    route: at("setup"),
    timeout: 90_000,
    steps: [
      { expect: { role: "listitem", within: CARD, hasText: "Turn on Windows' Containers feature." }, text: /administrator restart$/i },
      { expect: { role: "listitem", within: CARD, hasText: "Turn on Hyper-V" }, count: 0 },
      { press: "Space", on: { role: "checkbox", name: /Also turn on Hyper-V/ } },
      { expect: { role: "listitem", within: CARD, hasText: "Turn on Hyper-V, so containers can use Hyper-V isolation." }, text: /administrator restart$/i },
      { expect: { css: ".win-approval .assist-disclaimer" }, text: "Windows then has to restart before the engine can start." },
      { click: { role: "button", name: "Set Up", exact: true } },
      { expectIpc: { cmd: "windows_engine_setup", args: { hyperv: true } } },
      { expect: { role: "button", name: "Restart Windows…" }, timeout: 20_000 },
      { expect: step("Containers feature"), text: "Turned on. Windows restarts to finish." },
      { expect: step("Hyper-V (optional)"), text: "Turned on. Windows restarts to finish." },
      { click: { role: "button", name: "Restart Windows…" } },
      { expect: { role: "alertdialog", name: "Restart Windows now?" } },
      { click: { role: "button", name: "Cancel" } },
      { expectIpc: { cmd: "host_restart", count: 0 } },
    ],
  },
  {
    id: "windows-restart",
    title: "After Set Up, restart Windows from the page to finish turning on its Containers feature",
    route: at("restart"),
    steps: [
      { expect: { text: /Restart needed: Restart Windows to finish/ } },
      { expect: CARD, count: 0 },
      { expect: step("Engine service"), text: "Registered. It starts after Windows restarts." },
      { click: { role: "button", name: "Restart Windows…" } },
      { expect: { role: "alertdialog", name: "Restart Windows now?" } },
      { expect: { text: "Save your work in other apps first." } },
      { click: { role: "button", name: "Restart", exact: true } },
      { expectIpc: { cmd: "host_restart" } },
    ],
  },
  {
    id: "windows-stopped",
    title: "Use Windows containers whose service is stopped, and Quayside starts it first, without an administrator",
    route: at("stopped"),
    steps: [
      { expect: { text: /Stopped: Set up\. Its service is stopped/ } },
      { expect: step("Engine service"), text: "Stopped. Quayside starts it when you use Windows containers." },
      { click: { role: "button", name: "Use Windows Containers" } },
      { expectIpc: { cmd: "windows_engine_service", args: { run: true } } },
      { expectUrl: "#/containers", timeout: 10_000 },
      { expectIpc: { cmd: "engine_select", args: { kind: "windows" } } },
      { expect: { role: "row", name: /orders-api-1/ } },
    ],
  },
  {
    id: "windows-home",
    title: "On Windows 11 Home the page says why Windows containers can't run, with nothing to set up",
    route: at("home"),
    steps: [
      { expect: { text: /Not available: Windows 11 Home doesn't have Windows' Containers feature/ } },
      { expect: CARD, count: 0 },
      { expect: { role: "button", name: "Set Up", exact: true }, count: 0 },
      // The failed step opens by itself, to what Quayside read.
      { expect: { role: "button", name: /Windows edition/, within: TIMELINE }, state: "expanded" },
      { expect: { css: "dl.win-facts" }, text: "Windows 11 Home" },
      { expect: step("Docker's Windows engine"), text: "Not available here." },
      { shot: "home" },
    ],
  },
  {
    id: "windows-declined",
    title: "Decline Windows' administrator prompt, and Set Up says nothing changed and offers itself again",
    route: at("declined"),
    timeout: 60_000,
    steps: [
      { click: { role: "button", name: "Set Up", exact: true } },
      { expectIpc: { cmd: "windows_engine_setup" } },
      { expect: { text: "Windows didn't get administrator approval, so nothing changed." }, timeout: 15_000 },
      { shot: "declined" },
      { click: { role: "button", name: "Dismiss", within: { css: ".win-page" } } },
      { expect: { text: "Windows didn't get administrator approval, so nothing changed." }, count: 0 },
      { expect: CARD },
    ],
  },
  {
    id: "windows-broken",
    title: "When another account set the engine up, the page says so and offers Set Up for this account",
    route: at("broken"),
    steps: [
      { expect: { text: /Can't be used: Another account on this PC set up the Windows engine/ } },
      { expect: step("Engine service"), text: "Another account on this PC set it up" },
      { expect: CARD },
      { expect: { role: "button", name: "Remove…" } },
    ],
  },
  {
    id: "windows-remove",
    title: "Remove Windows containers with their data, after confirming, and the page goes back to Set Up",
    route: at("ready"),
    steps: [
      { expect: { text: /Running: Docker's Windows engine 29\.10\.2 is running/ } },
      { expect: { role: "button", name: "Stop Service" } },
      { click: { role: "button", name: "Remove…" } },
      { expect: { role: "alertdialog", name: "Remove Windows containers?" } },
      { expect: { role: "button", name: "Remove", exact: true } },
      { press: "Space", on: { role: "checkbox", name: /Also delete its images, containers and volumes/ } },
      { click: { role: "button", name: "Remove with Data" } },
      { expectIpc: { cmd: "windows_engine_remove", args: { data: true } } },
      { expect: { text: /Not set up: Set Up makes the changes below/ }, timeout: 10_000 },
      { expect: CARD },
    ],
  },
  {
    id: "windows-images-fit",
    title: "See which Windows images run on this PC, and how, on the Images page",
    route: "#/images",
    flags: FLAG,
    query: { engine: "windows" },
    steps: [
      { expect: { role: "columnheader", name: "Runs Here" } },
      { expectIpc: { cmd: "windows_images_os", args: { engine: "windows" } } },
      { expect: imageRow(ASPNET), text: "Needs Hyper-V" },
      { expect: imageRow(ASPNET), text: "Windows Server 2019" },
      { expect: imageRow(NANO), text: "Runs here" },
      { expect: imageRow("mcr.microsoft.com/windows/servercore/iis"), text: "Runs here" },
      { shot: "images" },
    ],
  },
  {
    id: "windows-run-isolation",
    title: "Run a Windows image: the dialog says which isolation it needs, takes Windows paths, and passes the choice on",
    route: "#/images",
    flags: FLAG,
    query: { engine: "windows" },
    steps: [
      { click: { role: "button", name: `More actions for ${ASPNET}` } },
      { click: { role: "menuitem", name: "Run…" } },
      { expect: { role: "dialog", name: "Run a Container" } },
      { expect: { role: "radio", name: "Process" }, state: "checked" },
      { expect: { role: "radio", name: "Hyper-V" }, state: "disabled" },
      { expect: { text: "Hyper-V isolation needs Hyper-V, which is off on this PC" } },
      { expect: { css: "[data-section=isolation] .field-warning" }, text: "It's built for Windows Server 2019 (build 17763). This PC's build is 26100, so it runs only with Hyper-V isolation." },
      { shot: "run-needs-hyperv", of: { css: "[data-section=isolation]" } },
      { click: { role: "button", name: "Cancel" } },
      { click: { role: "button", name: `More actions for ${NANO}` } },
      { click: { role: "menuitem", name: "Run…" } },
      { expect: { css: "[data-section=isolation] .field-warning" }, count: 0 },
      { click: { role: "button", name: /^More Options/ } },
      { click: { role: "button", name: "Add Volume" } },
      { fill: { label: "Volume or folder" }, value: "orders_data" },
      { fill: { label: "Path in container" }, value: "/data" },
      { click: { role: "button", name: "Run Container" } },
      { expect: { text: "Use an absolute path inside the container, like C:\\data." } },
      { expectIpc: { cmd: "container_run", count: 0 } },
      { fill: { label: "Path in container" }, value: "C:\\data" },
      { click: { role: "button", name: "Run Container" } },
      { expectIpc: { cmd: "container_run", args: { engine: "windows", spec: (s) => s.isolation === "process" && s.volumes[0]?.target === "C:\\data" } } },
    ],
  },
  {
    id: "windows-small-window",
    title: "The setup page fits the smallest window, in dark",
    route: at("setup"),
    theme: "dark",
    viewport: { width: 960, height: 640 },
    steps: [
      { expect: CARD },
      { run: async ({ page }) => {
          const wide = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
          if (wide > 0) throw new Error(`The page scrolls ${wide}px sideways at 960x640`);
        }, title: "Nothing scrolls sideways" },
      { expect: { role: "checkbox", name: /Also turn on Hyper-V/ } },
      { shot: "small-dark" },
      { axe: { include: ".win-page" } },
    ],
  },
  {
    id: "windows-on-a-mac",
    title: "On a Mac the page says Windows containers run on Windows, and Labs says the flag is for Windows only",
    route: PAGE,
    os: "mac",
    steps: [
      { expect: { text: "Windows containers run on Windows" } },
      { expectIpc: { cmd: "windows_engine_status", count: 0 } },
      { go: "#/settings?section=labs" },
      { expect: { role: "switch", name: "Windows containers" }, state: "disabled" },
      { expect: { text: "Windows only" } },
    ],
  },
];
