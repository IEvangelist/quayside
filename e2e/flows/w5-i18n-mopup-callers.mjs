// Text that follows a language change (docs/specs/w5-i18n-sweep.md, mop-up of the callers): pages and
// dialogs that show text from Quayside's helpers change with the window's language without a reload,
// in whole sentences, and a job a page started in one language still shows on it in another. The
// Preview languages' files may lack these messages until the next translation round, so the flows
// switch to the pseudo-locale, which accents every message that goes through the catalog.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const APPEARANCE = "#/settings?section=appearance";
const REGISTRIES = "#/settings?section=registries";
const ENGINES = "#/settings?section=engines";
// Found by its place, since its own label changes with the language.
const picker = { css: ".language-picker .select-trigger" };
const pick = (name) => [{ click: picker }, { click: { role: "option", name: new RegExp(`^${name}`) } }];
const html = (lang) => ({ expect: { css: "html" }, attr: { lang } });

// src/lib/pseudo.ts's letters, read from it, to name a message as the pseudo-locale shows it.
const source = readFileSync(fileURLToPath(new URL("../../src/lib/pseudo.ts", import.meta.url)), "utf8");
const table = source.slice(source.indexOf("const ACCENTED"), source.indexOf("};", source.indexOf("const ACCENTED")));
const ACCENTED = Object.fromEntries([...table.matchAll(/\b([A-Za-z]): "([^"]+)"/g)].map((m) => [m[1], m[2]]));
const escape = (text) => text.replace(/[\\^$.*+?()[\]{}|/]/g, "\\$&");
const accent = (text) => text.replace(/[A-Za-z]/g, (c) => ACCENTED[c] ?? c);
/** A message's text as the pseudo-locale shows it, with `values` as they're written and anchored at its bracket unless `inside`. */
const pseudo = (english, values = {}, inside = false) =>
  new RegExp(
    `${inside ? "" : "^"}\\[${english
      .split(/(\{\{\w+\}\})/)
      .map((part) => {
        const name = /^\{\{(\w+)\}\}$/.exec(part)?.[1];
        return name ? escape(values[name] ?? "") : escape(accent(part));
      })
      .join("")}`,
  );

/** Extra routes for e2e/a11y-demo.mjs: the screens these messages show on, in every mode. `--only mopup-callers` runs them. */
export const a11y = [
  { id: "mopup-callers-registries", route: REGISTRIES },
  { id: "mopup-callers-units", route: "?engine=podman#/pods?tab=units", steps: [{ wait: 700 }], probe: "table[aria-label='systemd units']" },
  { id: "mopup-callers-debug-shell", route: "?scenario=w1-debug-shell-toolbox#/containers/rates-api?tab=terminal" },
  { id: "mopup-callers-timeline", route: "?flags=change-timeline#/apps/shop?tab=timeline", steps: [{ wait: 900 }], probe: ".timeline-before" },
  { id: "mopup-callers-test-session", route: "#/tests/93eeda7e-d9e6-4e4e-b870-110ba1f97e0c" },
  { id: "mopup-callers-shortcuts", route: "#/containers", steps: [{ wait: 600 }, { press: "?" }, { wait: 400 }], probe: ".shortcuts-modal" },
];

export const flows = [
  {
    id: "mopup-callers-settings-live",
    title: "Settings' hints, its sign-ins and the shortcuts sheet change with the language while Settings is open, and back",
    route: REGISTRIES,
    steps: [
      { expect: { text: "Signed in as contoso-dev with the GitHub CLI." } },
      { expect: { text: /^Signed in with the Azure CLI\. The token expires after a few hours;/ } },
      // Engines is in another group than Registries, so it's read on its own link.
      { go: ENGINES },
      { expect: { css: "#settings-engines .setting-hint" }, text: /^Version / },
      { go: APPEARANCE },
      ...pick("Pseudo-locale"),
      html("en-XA"),
      { go: REGISTRIES },
      // One sentence for each way of signing in, rather than "Signed in" and a phrase after it.
      { expect: { text: pseudo("Signed in as {{username}} with the {{cli}}.", { username: "contoso-dev", cli: "GitHub CLI" }) } },
      { expect: { text: pseudo("Signed in with the {{cli}}. The token expires", { cli: "Azure CLI" }) } },
      // The engines' version sentences come from a helper; Settings shows them again in the new language.
      { go: ENGINES },
      { expect: { css: "#settings-engines .setting-hint" }, text: pseudo("Version ") },
      { press: "?" },
      { expect: { role: "heading", name: pseudo("Go to") } },
      { expect: { role: "region", name: pseudo("Anywhere") } },
      { shot: "shortcuts", of: { role: "dialog" } },
      { press: "Escape" },
      { go: APPEARANCE },
      ...pick("English"),
      html("en"),
      { go: REGISTRIES },
      { expect: { text: "Signed in as contoso-dev with the GitHub CLI." } },
      { go: ENGINES },
      { expect: { css: "#settings-engines .setting-hint" }, text: /^Version / },
    ],
  },
  {
    id: "mopup-callers-pages",
    title: "A timeline's days, the change before a crash and a debug shell's engines read in the language picked, in whole sentences",
    route: APPEARANCE,
    flags: ["change-timeline"],
    scenario: "w1-debug-shell-toolbox",
    steps: [
      ...pick("Pseudo-locale"),
      html("en-XA"),
      { go: "#/apps/shop?tab=timeline" },
      { expect: { role: "heading", name: pseudo("Today") } },
      // The entry's title is the backend's English, kept as it's written inside the sentence.
      { expect: { role: "button", name: new RegExp(`${escape(accent(" after "))}Recreated worker`) } },
      { shot: "timeline" },
      { go: "#/containers/rates-api?tab=terminal" },
      { expect: { text: pseudo("Works on {{engines}}.", { engines: "Docker Engine and Podman" }) } },
      { expect: { text: pseudo("Works on every Linux engine.") } },
      { shot: "debug-shell" },
      { go: "#/tests/93eeda7e-d9e6-4e4e-b870-110ba1f97e0c" },
      // "0.3 s · ready" is one message now, rather than a span and a lowercased word.
      { expect: { css: ".tests-containers td" }, text: new RegExp(`· ${escape(accent("ready"))}`) },
    ],
  },
  {
    id: "mopup-callers-units",
    title: "When a Podman unit starts reads as a whole message in the language picked, and in English again after",
    route: APPEARANCE,
    query: { engine: "podman" },
    steps: [
      ...pick("Pseudo-locale"),
      html("en-XA"),
      { go: "#/pods?tab=units" },
      { expect: { role: "row", name: /uptime\.container/ }, text: pseudo("When the machine starts", {}, true) },
      { go: APPEARANCE },
      ...pick("English"),
      html("en"),
      { go: "#/pods?tab=units" },
      { expect: { role: "row", name: /uptime\.container/ }, text: "When the machine starts" },
    ],
  },
  {
    id: "mopup-callers-app-job",
    title: "An app's lamp keeps saying what its job does when the language changes while the job runs",
    route: "#/apps",
    // Slow enough that the job is still running after a trip to Appearance and back.
    query: { pace: 5 },
    steps: [
      { click: { role: "button", name: "More actions for shop" } },
      { click: { role: "menuitem", name: "Pull Images" } },
      { expect: { role: "row", name: /shop/ }, text: "Pull images for…" },
      { go: APPEARANCE },
      ...pick("Pseudo-locale"),
      html("en-XA"),
      { go: "#/apps" },
      // The job's title is still English, the language it started in: the lamp finds it by the app it works on.
      { expect: { role: "row", name: /shop/ }, text: pseudo("Pull images for…", {}, true) },
      { shot: "busy" },
    ],
  },
];
