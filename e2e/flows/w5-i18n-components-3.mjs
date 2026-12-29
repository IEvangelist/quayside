// Every message in src/components P to Z goes through the catalog (docs/specs/w5-i18n-sweep.md,
// shard w5-i18n-components-3). The pseudo-locale shows a message accented and a third longer, in
// brackets, so these flows tell text that went through the catalog from text that didn't. The
// language changes without a reload: the title bar, mounted the whole time, follows it, and so does
// each page opened after it. Steps only name this shard's text; pages and their buttons belong to
// other shards, so the flow moves between them by route.

const FLAGS = ["preview-languages"];
const APPEARANCE = "#/settings?section=appearance";
const img = (ref, query = "") => `#/images/${encodeURIComponent(ref)}${query}`;
// Found by its place, since its own label changes with the language.
const picker = { css: ".language-picker .select-trigger" };

// src/lib/pseudo.ts's letters, to name a message as the pseudo-locale shows it.
const ACCENTED = {
  a: "á", b: "ƀ", c: "ç", d: "ð", e: "é", f: "ƒ", g: "ĝ", h: "ĥ", i: "î", j: "ĵ", k: "ķ", l: "ļ", m: "ɱ",
  n: "ñ", o: "ö", p: "þ", q: "ǫ", r: "ŕ", s: "š", t: "ţ", u: "û", v: "ṽ", w: "ŵ", x: "ẋ", y: "ý", z: "ž",
  A: "Å", B: "Ɓ", C: "Ç", D: "Ð", E: "É", F: "Ƒ", G: "Ĝ", H: "Ĥ", I: "Î", J: "Ĵ", K: "Ķ", L: "Ļ", M: "Ṁ",
  N: "Ñ", O: "Ö", P: "Þ", Q: "Ǫ", R: "Ŕ", S: "Š", T: "Ţ", U: "Û", V: "Ṽ", W: "Ŵ", X: "Ẋ", Y: "Ý", Z: "Ž",
};
const escape = (text) => text.replace(/[\\^$.*+?()[\]{}|]/g, "\\$&");
/** A message from its start, as the pseudo-locale shows it. */
const pseudo = (english) => new RegExp(`^\\[${escape(english.replace(/[A-Za-z]/g, (c) => ACCENTED[c] ?? c))}`);
const pick = (name) => [{ click: picker }, { click: { role: "option", name: new RegExp(`^${name}`) } }];

export const flows = [
  {
    id: "components-3-language-live",
    title: "Switch to the pseudo-locale, see the title bar and the pages after it change without a reload, then switch back",
    route: APPEARANCE,
    flags: FLAGS,
    steps: [
      { expect: { role: "button", name: "Report a bug" } },
      ...pick("Pseudo-locale"),
      { expect: { css: "html" }, attr: { lang: "en-XA" } },
      // The title bar was there before the switch.
      { expect: { role: "button", name: pseudo("Report a bug") } },
      { expect: { role: "button", name: pseudo("Documentation") } },
      { expect: { role: "group", name: pseudo("History") } },
      { expect: { text: pseudo("Search or run a command") } },
      { go: "#/containers" },
      { expect: { text: pseudo("Running") }, count: { min: 1 } },
      { go: img("shop-api:latest", "?tab=readiness") },
      { expect: { role: "button", name: pseudo("Read Layers") } },
      { press: "?" },
      { expect: { role: "heading", name: pseudo("Keyboard Shortcuts") } },
      { expect: { role: "searchbox", name: pseudo("Search shortcuts") } },
      { shot: "shortcuts", of: { role: "dialog" } },
      { press: "Escape" },
      { go: "#/apps/shop?tab=watch" },
      { expect: { text: pseudo("Rules") } },
      { shot: "watch" },
      { go: APPEARANCE },
      ...pick("English"),
      { expect: { css: "html" }, attr: { lang: "en" } },
      { expect: { role: "button", name: "Report a bug" } },
      { expect: { role: "group", name: "History" } },
    ],
  },
];
