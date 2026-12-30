// Localization infrastructure (docs/specs/w3-i18n-infra.md): flows over the demo, and the states the
// accessibility audit visits. Preview languages is the Labs flag (`?flags=preview-languages`); the
// language lives with the other preferences, so a flow picks it in Settings > Appearance > Language.
// A Preview language changes every message in its file, React Aria's own strings, `<html lang>`,
// dates and numbers, and the pseudo-locale changes every message that goes through the catalog.

const APPEARANCE = "#/settings?section=appearance";
const FLAGS = ["preview-languages"];
// React Aria names a select's button by its value, then its label: "System Language".
const picker = { role: "button", name: /Language$/ };
// In the pseudo-locale the label reads "[Ļáñĝûáĝé …]", so the button is found by its place.
const trigger = { css: ".language-picker .select-trigger" };
const option = (name) => ({ click: { role: "option", name: new RegExp(`^${name.replace(/[\\^$.*+?()[\]{}|]/g, "\\$&")}`) } });
const html = (lang) => ({ expect: { css: "html" }, attr: { lang } });
const heading = (text) => ({ expect: { role: "heading", name: text, exact: typeof text === "string" } });
const PSEUDO_SETTINGS = /^\[Šéţţîñĝš/;
/** French's catalog, as the demo build names its chunk. */
const FRENCH = /strings\.fr-[\w-]+\.js$/;

/** Extra routes for e2e/a11y-demo.mjs, in its ROUTES shape. `--only language` runs them all. */
export const a11y = [
  // Found by its place, since the `pseudo` mode renames it.
  { id: "language-picker", route: `?flags=preview-languages${APPEARANCE}`, steps: [{ wait: 700 }, { click: trigger.css }, { wait: 300 }], probe: "[role=listbox]" },
  { id: "language-off", route: APPEARANCE, steps: [{ wait: 700 }] },
];

export const flows = [
  {
    id: "language-turn-on",
    title: "Turn on Preview languages from Appearance and switch to the pseudo-locale",
    route: APPEARANCE,
    steps: [
      { waitFor: { role: "radiogroup", name: "Language" } },
      { expect: { role: "radio", name: "System" }, state: "checked" },
      { expect: { role: "radio", name: "English" } },
      { expect: { text: "Quayside is in English. Machine-translated languages are in Labs, under Preview languages." } },
      { shot: "off" },
      { click: { role: "button", name: "Turn On in Labs" } },
      { expect: { role: "group", name: "Turn on Preview languages?" } },
      { expect: { text: "Shows machine-translated languages and the pseudo-locale under Appearance" } },
      { click: { role: "button", name: "Turn On", exact: true } },
      { expectIpc: { cmd: "features_set", args: { id: "preview-languages", on: true } } },
      { go: APPEARANCE },
      { click: picker },
      { expect: { role: "option", name: /^Deutsch/ }, text: /\d+% translated/ },
      { expect: { role: "option", name: /^中文（简体）/ }, text: "Chinese (Simplified)" },
      { shot: "picker" },
      option("Pseudo-locale"),
      heading(PSEUDO_SETTINGS),
      html("en-XA"),
      // Its own name goes through the catalog too.
      { expect: trigger, text: "[Þšéûðö-ļöçáļé" },
      { expect: { text: /^\[Ţéẋţ ƒŕöɱ Ǫûáýšîðé'š çáţáļöĝ/ } },
      { expect: { role: "searchbox", name: /^\[Šéáŕçĥ šéţţîñĝš/ } },
      { shot: "pseudo" },
    ],
  },
  {
    id: "language-preview",
    title: "Switch to a Preview language, which brings its dates, numbers and React Aria's own labels, then back to English",
    route: APPEARANCE,
    flags: FLAGS,
    steps: [
      { click: picker },
      option("Deutsch"),
      html("de"),
      // The German catalog loads, so the page reads in German without a reload.
      heading("Einstellungen"),
      { expect: { text: /Maschinell übersetzt/ } },
      { expect: { role: "link", name: "Info zu Vorschausprachen" } },
      // React Aria's labels come from the German chunk: a popover's hidden Dismiss button, for one.
      // The picker's own label is German now, so it's found by its place.
      { click: trigger },
      { expect: { role: "button", name: "Schließen" }, state: "attached" },
      { expect: { role: "option", name: /^Deutsch/ }, state: "selected" },
      { shot: "deutsch" },
      option("English"),
      html("en"),
      { click: picker },
      { expect: { role: "button", name: "Dismiss" }, state: "attached" },
      { press: "Escape" },
      heading("Settings"),
    ],
  },
  {
    id: "language-flag-off",
    title: "Turning Preview languages off puts the window back in English and keeps the choice for later",
    route: APPEARANCE,
    flags: FLAGS,
    steps: [
      { click: picker },
      option("Pseudo-locale"),
      heading(PSEUDO_SETTINGS),
      { go: "#/settings?section=labs" },
      // React Aria draws a switch as a label around a hidden input, so the drawn track takes the click.
      { click: '.labs-flag:has-text("Preview languages") .labs-switch' },
      { expectIpc: { cmd: "features_set", args: { id: "preview-languages", on: false } } },
      heading("Settings"),
      html("en"),
      { go: APPEARANCE },
      { expect: { text: "Pseudo-locale comes back when Preview languages is on." } },
      { expect: { role: "radio", name: "System" }, state: "checked" },
    ],
  },
  {
    id: "language-locked",
    title: "An organization's policy sets the language, and the setting says so",
    route: APPEARANCE,
    flags: FLAGS,
    policy: { version: 1, settings: { language: { value: "fr", locked: true } } },
    steps: [
      html("fr"),
      // The window is in French, so the picker is found by its place.
      { expect: trigger, state: "disabled" },
      { expect: trigger, text: "Français" },
      { expect: { text: "Défini par votre organisation" } },
      { shot: "locked" },
    ],
  },
  {
    id: "language-load-fails",
    title: "A language whose file can't load leaves the window in the one it shows, says why, and loads on Try Again",
    route: APPEARANCE,
    flags: FLAGS,
    steps: [
      { run: ({ page }) => page.route(FRENCH, (route) => route.abort()), title: "Make French's file fail to load" },
      { click: picker },
      option("Français"),
      { expect: { role: "alert" }, text: /^Couldn't load Français, so Quayside stays in English/ },
      html("en"),
      { shot: "failed" },
      { run: ({ page }) => page.unroute(FRENCH), title: "Let French's file load" },
      { click: { role: "button", name: "Try Again" } },
      html("fr"),
      { expect: { role: "alert" }, count: 0 },
    ],
  },
  {
    id: "language-pseudo-narrow",
    title: "The pseudo-locale's longer text still fits Settings at the smallest window",
    route: APPEARANCE,
    flags: FLAGS,
    viewport: { width: 960, height: 640 },
    steps: [
      { click: picker },
      option("Pseudo-locale"),
      heading(PSEUDO_SETTINGS),
      { axe: { include: ".settings" } },
      { shot: "narrow" },
    ],
  },
];
