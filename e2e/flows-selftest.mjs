// Flows that check the flow runner itself. `node e2e/flows.mjs --self-test` runs them and passes only
// when each ends the way its `outcome` says, failing with a message that matches `error`, and when
// a run with a failing flow exits 1. CI runs it before the real flows, so a runner that stops
// noticing failures fails the job instead of passing everything.

export const flows = [
  {
    id: "selftest-passes",
    title: "A flow whose steps all hold passes",
    outcome: "pass",
    route: "#/containers",
    steps: [
      { expect: { role: "heading", name: "Containers", exact: true } },
      { expectUrl: "#/containers" },
      { expectIpc: { cmd: "containers_list", args: { engine: "wslc" } } },
      { expectIpc: { cmd: "containers_list", args: { engine: /^wsl/ } } },
      { expectIpc: { cmd: "image_pull", count: 0 } },
      { expect: { role: "row", name: /shop-web-1/ }, count: 1 },
      // Several rows match; the one that reads it counts.
      { waitFor: { role: "row", text: "shop-web-1" } },
      { go: "#/images" },
      { expectUrl: /^#\/images/ },
      { expect: { role: "heading", name: "Images", exact: true } },
      // engines_bootstrap ran once at start, before the last action, so it doesn't count. (A list the
      // sidebar loaded at start isn't safe here: its cache goes stale after 5 s on a slow runner.)
      { expectIpc: { cmd: "engines_bootstrap", count: 0 } },
    ],
  },
  {
    id: "selftest-expect-count",
    title: "An expectation that never holds fails with what it found",
    outcome: "fail",
    error: /Expected 99 × row, found \d+\./,
    route: "#/containers",
    steps: [{ expect: { role: "row" }, count: 99, timeout: 500 }],
  },
  {
    id: "selftest-expect-text",
    title: "A text expectation says what the element reads instead",
    outcome: "fail",
    error: /Expected heading "Containers" to read "Vessels", but it reads "Containers"/,
    route: "#/containers",
    steps: [{ expect: { role: "heading", name: "Containers", exact: true }, text: "Vessels", timeout: 500 }],
  },
  {
    id: "selftest-expect-text-many",
    title: "Text none of several matches reads names what they read",
    outcome: "fail",
    error: /None of the \d+ matches for row reads "Vessels"\. They read "/,
    route: "#/containers",
    steps: [{ expect: { role: "row" }, text: "Vessels", timeout: 500 }],
  },
  {
    id: "selftest-missing-target",
    title: "A click on something that isn't there lists what is",
    outcome: "fail",
    error: /No button "Launch the rockets" after 0\.5 s\. Visible buttons: "Back", "Forward", .*, and \d+ more\./,
    route: "#/containers",
    steps: [{ click: { role: "button", name: "Launch the rockets" }, timeout: 500 }],
  },
  {
    id: "selftest-ipc-args-differ",
    title: "expectIpc with the wrong arguments shows where they differ",
    outcome: "fail",
    error: /none of the [\d]+ containers_list calls? matched[\s\S]*engine is "wslc", not "podman"/,
    route: "#/containers",
    steps: [{ expectIpc: { cmd: "containers_list", args: { engine: "podman" } }, timeout: 500 }],
  },
  {
    id: "selftest-ipc-not-called",
    title: "expectIpc for a command nobody called lists what was called",
    outcome: "fail",
    error: /image_pull wasn't called\. Called: .*containers_list/,
    route: "#/containers",
    steps: [{ expectIpc: "image_pull", timeout: 500 }],
  },
  {
    id: "selftest-ipc-count",
    title: "expectIpc with count 0 fails when the command was called",
    outcome: "fail",
    error: /Expected no containers_list since the flow started, but it was called/,
    route: "#/containers",
    steps: [{ expectIpc: { cmd: "containers_list", count: 0 } }],
  },
  {
    id: "selftest-ipc-since-action",
    title: "expectIpc only sees calls made since the last action",
    outcome: "fail",
    error: /since step 1 \(press Shift\)/,
    route: "#/containers",
    steps: [{ press: "Shift" }, { expectIpc: { cmd: "engines_bootstrap" }, timeout: 500 }],
  },
  {
    id: "selftest-url",
    title: "expectUrl says where the page is instead",
    outcome: "fail",
    error: /Expected the URL "#\/images", but it's "#\/containers"/,
    route: "#/containers",
    steps: [{ expectUrl: "#/images", timeout: 500 }],
  },
  {
    id: "selftest-unknown-scenario",
    title: "A scenario the demo doesn't know fails before any step",
    outcome: "fail",
    error: /Unknown scenario "no-such-scenario"\. The demo knows .*welcome/,
    route: "#/containers",
    scenario: "no-such-scenario",
    steps: [{ wait: 0 }],
  },
  {
    id: "selftest-unknown-policy",
    title: "A policy no fixture defines fails before any step",
    outcome: "fail",
    error: /The demo couldn't use what the flow set: \?policy=no-such-policy names no policy; the demo has org, /,
    route: "#/containers",
    policy: "no-such-policy",
    steps: [{ wait: 0 }],
  },
  {
    id: "selftest-page-error",
    title: "An uncaught error in the page fails the step that caused it",
    outcome: "fail",
    error: /The page threw: .*boom from the self-test/,
    route: "#/containers",
    steps: [{ run: ({ page }) => page.evaluate(() => void setTimeout(() => {
      throw new Error("boom from the self-test");
    })) }, { wait: 300 }],
  },
  {
    id: "selftest-missing-fixture",
    title: "A command with no demo fixture fails the flow",
    outcome: "fail",
    error: /The UI called no_such_command, which no demo fixture answers/,
    route: "#/containers",
    steps: [{ run: ({ page }) => page.evaluate(() => window.__TAURI_INTERNALS__.invoke("no_such_command", {})) }, { wait: 300 }],
  },
];
