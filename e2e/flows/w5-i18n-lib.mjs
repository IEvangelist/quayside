// Every string through the catalog, src/lib's share (docs/specs/w5-i18n-sweep.md): text Quayside's
// helpers build, such as an accent's name, a shortcut's description and a key's name, follows the
// language at once, without a reload. The Preview languages' files are empty until the translation
// workflow fills them, so the flow switches to the pseudo-locale, which changes every message that
// goes through the catalog.

const APPEARANCE = "#/settings?section=appearance";
const KEYBOARD = "#/settings?section=keyboard";
const FLAGS = ["preview-languages"];

export const flows = [
  {
    id: "lib-text-follows-language",
    title: "Names Quayside's helpers build change with the language, without a reload",
    route: APPEARANCE,
    flags: FLAGS,
    steps: [
      // An accent's name comes from src/lib/preferences.tsx.
      { expect: { role: "radio", name: "Pink Ink", exact: true } },
      { click: { role: "button", name: /Language$/ } },
      { click: { role: "option", name: /^Pseudo-locale/ } },
      { expect: { css: "html" }, attr: { lang: "en-XA" } },
      { expect: { role: "radio", name: /^\[Þîñķ Îñķ/ } },
      { expect: { role: "radio", name: "Pink Ink", exact: true }, count: 0 },
      // A shortcut's description from src/lib/shortcuts.ts, and its keys' names from src/lib/platform.ts.
      { go: KEYBOARD },
      { expect: { text: /^\[Öþéñ ţĥé çöɱɱáñð þáļéţţé/ } },
      { expect: { css: ".settings kbd.kbd" }, text: /^\[Çţŕļ/ },
    ],
  },
];
