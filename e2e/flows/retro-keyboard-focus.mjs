// Keyboard focus that shows and stays put (docs/specs/retro-0.12.md, retro-keyboard-focus): flows for
// the flow runner (e2e/flows.mjs). The audit's focus check covers the rings (e2e/a11y-demo.mjs).
const terminal = { role: "textbox", name: "Terminal input" };
const palette = { role: "dialog", name: "Command palette" };

export const flows = [
  {
    id: "retro-keyboard-focus-terminal-chords",
    title: "Ctrl chords in a container's terminal go to its shell, and F6 leaves it for Quayside's shortcuts",
    route: "#/containers/shop-api-1?tab=terminal",
    steps: [
      // Nothing moved focus while the shell connected, so it opened with focus in it.
      { expect: terminal, state: "focused" },
      { press: "Control+k" },
      { expectIpc: { cmd: "terminal_write", args: { data: "\u000b" } } },
      { expect: palette, count: 0 },
      { press: "Control+b" },
      { expect: { css: "html" }, attr: { "data-sidebar": "full" } },
      { press: "Control+2" },
      { expectUrl: "#/containers/shop-api-1?tab=terminal" },
      { press: "F6" },
      // Focus has left the terminal (for its toolbar, or a notification's region while one shows), so the shortcut is Quayside's again.
      { press: "Control+k" },
      { expect: palette },
    ],
  },
];
