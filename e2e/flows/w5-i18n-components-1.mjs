// Every string through the catalog, components A to E (docs/specs/w5-i18n-sweep.md): the window's
// language changes the text these components show the moment it's picked, without a reload. The
// pseudo-locale accents every message that goes through the catalog, so a message that reads plainly
// in it hasn't. Preview languages is the Labs flag the pseudo-locale needs.

const APPEARANCE = "#/settings?section=appearance";
const FLAGS = ["preview-languages"];
// React Aria names a select's button by its value, then its label: "System Language". In the
// pseudo-locale the label is accented, so the button is found by its place there.
const picker = { role: "button", name: /Language$/ };
const trigger = { css: ".language-picker .select-trigger" };
const option = (name) => ({ click: { role: "option", name: new RegExp(`^${name}`) } });
const html = (lang) => ({ expect: { css: "html" }, attr: { lang } });
const button = (name) => ({ expect: { role: "button", name, exact: true } });
const heading = (name) => ({ expect: { role: "heading", name, exact: true } });
const mark = { run: ({ page }) => page.evaluate(() => (window.__w5SameLoad = true)), title: "Mark this page load" };
const sameLoad = {
  run: async ({ page }) => {
    if (!(await page.evaluate(() => window.__w5SameLoad === true))) throw new Error("The page loaded again; the language should change without a reload.");
  },
  title: "Check the page didn't load again",
};

// What src/lib/pseudo.ts makes of each message: accented, a third longer, in brackets. The Activity
// button's name holds its visible word, so the accented word sits inside the accented name.
const PSEUDO = {
  activity: "[[Åçţîṽîţý ŏñ] áñð ñöţîƒîçáţîöñš ŏñé ţ]",
  shortcuts: "[Ķéýƀöáŕð šĥöŕţçûţš ŏñé ţ]",
  status: "[Šţáţûš ŏ]",
  jobsTab: "[Åçţîṽîţý ŏñ]",
  notificationsTab: "[Ñöţîƒîçáţîöñš ŏñé ţ]",
  builders: "[Ɓûîļðéŕš ŏñ]",
  history: "[ƁûîļðĶîţ ĥîšţöŕý ŏñé ţ]",
  system: "[Šýšţéɱ ŏ]",
  processors: "[Þŕöçéššöŕš ŏñé]",
  memory: "[Ṁéɱöŕý ŏ]",
  runtime: "[Ŕûñţîɱé ŏ]",
  environment: "[Éñṽîŕöñɱéñţ ŏñé]",
};

export const flows = [
  {
    id: "w5-components-1-live",
    title: "Picking a language changes the status bar and the Activity panel at once, and English puts them back, without a reload",
    route: APPEARANCE,
    flags: FLAGS,
    steps: [
      button("Activity and notifications"),
      button("Keyboard shortcuts"),
      { expect: { css: ".statusbar" }, attr: { "aria-label": "Status" } },
      mark,
      { click: picker },
      option("Pseudo-locale"),
      html("en-XA"),
      // The status bar stayed on screen the whole time; its text changed with the language.
      button(PSEUDO.activity),
      button(PSEUDO.shortcuts),
      { expect: { css: ".statusbar" }, attr: { "aria-label": PSEUDO.status } },
      // Each control's name still holds the words it shows, in any language (WCAG 2.5.3).
      { axe: { include: ".statusbar" } },
      { click: { role: "button", name: PSEUDO.activity, exact: true } },
      { expect: { role: "tab", name: PSEUDO.jobsTab, exact: true } },
      { expect: { role: "tab", name: PSEUDO.notificationsTab, exact: true } },
      { press: "Escape" },
      { click: trigger },
      option("English"),
      html("en"),
      button("Activity and notifications"),
      button("Keyboard shortcuts"),
      { expect: { css: ".statusbar" }, attr: { "aria-label": "Status" } },
      { click: { role: "button", name: "Activity and notifications", exact: true } },
      { expect: { role: "tab", name: "Activity", exact: true } },
      { expect: { role: "tab", name: "Notifications", exact: true } },
      sameLoad,
    ],
  },
  {
    id: "w5-components-1-pages",
    title: "Builds, About, Resources and a container's summary show the language picked in Appearance once you move to them",
    route: APPEARANCE,
    flags: FLAGS,
    steps: [
      mark,
      { click: picker },
      option("Pseudo-locale"),
      html("en-XA"),
      { go: "#/builds" },
      heading(PSEUDO.builders),
      heading(PSEUDO.history),
      { go: "#/settings?section=about" },
      heading(PSEUDO.system),
      { go: "#/settings?section=resources" },
      { expect: { text: PSEUDO.processors } },
      { expect: { text: PSEUDO.memory } },
      { go: "#/containers/shop-api-1?tab=inspect" },
      heading(PSEUDO.runtime),
      heading(PSEUDO.environment),
      sameLoad,
    ],
  },
];
