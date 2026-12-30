// Every string through the catalog, components F to O (docs/specs/w5-i18n-sweep.md): the pseudo-locale
// shows each message from the catalog accented and a third longer, in brackets, so these flows switch to
// it and check that the components in src/components/F*.tsx to O*.tsx show their text from the catalog,
// both on the page where the language changes (Settings, without a reload) and on the pages they're on.
// English is unchanged, so the other flows read the same text as before.

const APPEARANCE = "#/settings?section=appearance";
const ENGINES = "#/settings?section=engines";
const NETWORK = "#/settings?section=network";
const LABS = "#/settings?section=labs";
// React Aria names a select's button by its value, then its label: "System Language".
const picker = { role: "button", name: /Language$/ };
// In the pseudo-locale the label reads "[Ļáñĝûáĝé …]", so the button is found by its place.
const trigger = { css: ".language-picker .select-trigger" };
const option = (name) => ({ click: { role: "option", name: new RegExp(`^${name.replace(/[\\^$.*+?()[\]{}|]/g, "\\$&")}`) } });
const html = (lang) => ({ expect: { css: "html" }, attr: { lang } });

// src/lib/pseudo.ts's letters. A message in the pseudo-locale starts with "[" and its English, accented.
const PLAIN = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
const ACCENTED = [..."áƀçðéƒĝĥîĵķļɱñöþǫŕšţûṽŵẋýžÅƁÇÐÉƑĜĤÎĴĶĻṀÑÖÞǪŔŠŢÛṼŴẊÝŽ"];
const accent = (text) => [...text].map((c) => (PLAIN.includes(c) ? ACCENTED[PLAIN.indexOf(c)] : c)).join("");
const escape = (text) => text.replace(/[\\^$.*+?()[\]{}|]/g, "\\$&");
/** A name or text that starts as `english` does in the pseudo-locale. */
const pseudo = (english) => new RegExp(`^\\[${escape(accent(english))}`);

const toPseudo = [{ click: picker }, option("Pseudo-locale"), html("en-XA"), { expect: { role: "heading", name: pseudo("Settings") } }];

export const flows = [
  {
    id: "w5-i18n-components-2-settings",
    title: "Switch to the pseudo-locale and Settings' GPU, proxy and Labs rows follow without a reload, then switch back to English",
    route: ENGINES,
    steps: [
      { expect: { role: "list", name: "What each engine can give containers", exact: true } },
      { go: APPEARANCE },
      ...toPseudo,
      // Settings shows one group at a time, so each row is read on its section's own link.
      // Settings > Engines: GpuSettings.
      { go: ENGINES },
      { expect: { role: "list", name: pseudo("What each engine can give containers") } },
      { shot: "pseudo-gpus", of: { css: ".gpu-settings" } },
      // Settings > Network: NetworkSettings.
      { go: NETWORK },
      { expect: { role: "radiogroup", name: pseudo("Proxy") } },
      // Settings > Labs: Labs, with the feature's name from Rust inside the sentence.
      { go: LABS },
      { expect: { role: "link", name: pseudo("Docs for ") } },
      { go: APPEARANCE },
      { click: trigger },
      option("English"),
      html("en"),
      { go: NETWORK },
      { expect: { role: "radiogroup", name: "Proxy", exact: true } },
      { go: ENGINES },
      { expect: { role: "list", name: "What each engine can give containers", exact: true } },
      { go: LABS },
      { expect: { role: "link", name: /^Docs for / } },
    ],
  },
  {
    id: "w5-i18n-components-2-pages",
    title: "In the pseudo-locale, a container's files, Helm releases, an image's layers and Trace a Request show their text from the catalog",
    route: APPEARANCE,
    steps: [
      ...toPseudo,
      // Files.
      { go: "#/containers/shop-api-1?tab=files" },
      { expect: { role: "searchbox", name: pseudo("Filter this folder") } },
      { expect: { role: "button", name: pseudo("Upload") } },
      // HelmReleases.
      { go: "#/kubernetes?kind=helm-releases" },
      { expect: { role: "region", name: pseudo("Helm releases") } },
      { expect: { role: "searchbox", name: pseudo("Filter releases") } },
      // LayerBrowser.
      { go: "#/images/shop-api%3Alatest?tab=layers" },
      { expect: { role: "complementary", name: pseudo("Layers") } },
      // NetDiag.
      { go: "#/networks?trace=1" },
      { expect: { role: "form", name: pseudo("Trace a request") } },
      { shot: "trace" },
    ],
  },
  {
    id: "w5-i18n-components-2-narrow",
    title: "Create Network's longer text in the pseudo-locale still fits the smallest window",
    route: APPEARANCE,
    viewport: { width: 960, height: 640 },
    steps: [
      ...toPseudo,
      { go: "#/networks?create" },
      { expect: { role: "dialog" } },
      { expect: { role: "textbox", name: pseudo("Name") } },
      { axe: { include: "[role=dialog]" } },
      { shot: "create-network" },
    ],
  },
];
