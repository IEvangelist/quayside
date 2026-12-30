// Diagnostics that don't crash or read the call log while nobody looks (docs/specs/retro-0.12.md#retro-diagnostics):
// the call log's Live switch, calls Quayside made in the background marked as such, and the status bar's
// recent log resting while the window is in the tray or live updates are paused. The demo exports
// metrics, so its log holds what metrics export read itself (demo/fixtures/features/retro-diagnostics.ts).

const showNew = { role: "button", name: /^Show \d+ New$/ };

export const flows = [
  {
    id: "call-log-live",
    title: "Turn on Live in the call log, watch calls arrive, then turn it off and catch up",
    route: "#/diagnostics?tab=calls",
    steps: [
      { expect: { role: "table", name: "Call log" } },
      { click: { role: "switch", name: "Live" }, force: true },
      { expect: { role: "switch", name: "Live" }, state: "checked" },
      // Live reads the log every second; before 0.13.1 turning it on crashed the view.
      { wait: 4_000 },
      { expectIpc: { cmd: "diagnostics_calls" } },
      { expect: showNew, count: 0 },
      { expect: { role: "table", name: "Call log" } },
      { shot: "live" },
      { click: { role: "switch", name: "Live" }, force: true },
      { expect: { role: "switch", name: "Live" }, state: "unchecked" },
      { waitFor: showNew, timeout: 15_000 },
      { shot: "new-calls-wait" },
      { click: showNew },
      { expect: showNew, count: 0 },
    ],
  },
  {
    id: "call-log-background",
    title: "Find the calls Quayside made in the background for metrics export, and read what they are",
    route: "#/diagnostics?tab=calls",
    steps: [
      { expect: { role: "table", name: "Call log" } },
      { fill: { role: "searchbox", name: "Filter calls" }, value: "background" },
      { expect: { css: ".diag-background" }, count: { min: 2 } },
      { expect: { css: "tr.diag-row", hasText: "wslc volume list" } },
      { click: { role: "button", name: /wslc volume list/ } },
      { expect: { css: ".diag-detail", hasText: "Quayside made this call on its own, such as a read for metrics export." } },
      { shot: "background" },
      { fill: { role: "searchbox", name: "Filter calls" }, value: "nothing-matches-this" },
      { expect: { text: "No calls match" } },
    ],
  },
  {
    id: "recent-log-rests",
    title: "The status bar's recent log marks background calls, and reads nothing while the window is in the tray or live updates are paused",
    route: "#/containers",
    steps: [
      { click: { role: "button", name: /^Recent log/ } },
      { expect: { role: "dialog", name: "Recent log" } },
      { expect: { css: ".ledger-background" }, count: { min: 1 } },
      { shot: "ledger" },
      // Open, the ledger reads the log every 3 seconds.
      { wait: 4_000 },
      { expectIpc: "diagnostics_calls" },
      // In the tray it reads nothing. WebView2 still calls the page visible there, so the backend says where the window went.
      { emit: "quayside://window", payload: "hidden" },
      { wait: 5_000 },
      { expectIpc: { cmd: "diagnostics_calls", count: 0 } },
      { emit: "quayside://window", payload: "shown" },
      { expectIpc: "diagnostics_calls" },
      { press: "Escape" },
      { expect: { role: "dialog", name: "Recent log" }, count: 0 },
      // Paused, it reads nothing either, even open.
      { press: "Control+K" },
      { type: "Pause Live" },
      { click: { role: "menuitem", name: /^Pause Live Updates/ } },
      { expect: { text: "Live updates paused", within: { css: ".statusbar" } } },
      { click: { role: "button", name: /^Recent log/ } },
      { expect: { role: "dialog", name: "Recent log" } },
      { wait: 5_000 },
      { expectIpc: { cmd: "diagnostics_calls", count: 0 } },
      { press: "Escape" },
      { click: { role: "button", name: "Resume", exact: true } },
      { expectIpc: "diagnostics_calls" },
    ],
  },
];

export const a11y = [{ id: "diagnostics-calls-background", route: "#/diagnostics?tab=calls", steps: [{ wait: 1200 }], probe: ".diag-log" }];
