// Sandboxes, MCP and the AI page through the catalog (docs/specs/w5-i18n-sweep.md, mop-up
// w5-i18n-mopup-mcp). The pseudo-locale shows a message accented and a third longer, in brackets, so
// these flows tell text that went through the catalog from text that didn't. The language changes
// without a reload: each page opened after the switch reads in it, and so does an agent's request that
// arrives after a reload. Steps name only these files' text; other files' messages belong to other
// shards, so the flows move between pages by route.

const FLAGS = ["preview-languages", "mcp-gateway"];
const DOCKER = { engine: "docker" };
const APPEARANCE = "#/settings?section=appearance";
const SANDBOX = "#/sandboxes/1a2b3c4d";
const GITHUB = "#/ai/mcp/5c1d9e02";
// Found by its place, since its own label changes with the language.
const picker = { css: ".language-picker .select-trigger" };

// src/lib/pseudo.ts, to name a message as the pseudo-locale shows it.
const ACCENTED = {
  a: "á", b: "ƀ", c: "ç", d: "ð", e: "é", f: "ƒ", g: "ĝ", h: "ĥ", i: "î", j: "ĵ", k: "ķ", l: "ļ", m: "ɱ",
  n: "ñ", o: "ö", p: "þ", q: "ǫ", r: "ŕ", s: "š", t: "ţ", u: "û", v: "ṽ", w: "ŵ", x: "ẋ", y: "ý", z: "ž",
  A: "Å", B: "Ɓ", C: "Ç", D: "Ð", E: "É", F: "Ƒ", G: "Ĝ", H: "Ĥ", I: "Î", J: "Ĵ", K: "Ķ", L: "Ļ", M: "Ṁ",
  N: "Ñ", O: "Ö", P: "Þ", Q: "Ǫ", R: "Ŕ", S: "Š", T: "Ţ", U: "Û", V: "Ṽ", W: "Ŵ", X: "Ẋ", Y: "Ý", Z: "Ž",
};
const FILLER = " ŏñé ţŵŏ ţĥŕéé ƒŏûŕ ƒîṽé šîẋ šéṽéñ éîĝĥţ ñîñé ţéñ éļéṽéñ ţŵéļṽé ţĥîŕţééñ ƒŏûŕţééñ ƒîƒţééñ šîẋţééñ";
const accent = (text) => text.replace(/[A-Za-z]/g, (c) => ACCENTED[c] ?? c);
const escape = (text) => text.replace(/[\\^$.*+?()[\]{}|]/g, "\\$&");
/** A message from its start, as the pseudo-locale shows it. */
const pseudo = (english) => new RegExp(`^\\[${escape(accent(english))}`);
/** A whole message as the pseudo-locale shows it, for names that start alike ("Allow", "Allow for This Session"). */
function whole(english) {
  const extra = Math.max(2, Math.round(english.length * 0.35));
  let filler = FILLER;
  while (filler.length <= extra) filler += FILLER;
  const pad = filler.slice(0, extra);
  return new RegExp(`^\\[${escape(accent(english))}${escape(pad.endsWith(" ") ? filler.slice(0, extra + 1) : pad)}\\]$`);
}
const pick = (name) => [{ click: picker }, { click: { role: "option", name: new RegExp(`^${name}`) } }];
const toPseudo = [...pick("Pseudo-locale"), { expect: { css: "html" }, attr: { lang: "en-XA" } }];
const toEnglish = [{ go: APPEARANCE }, ...pick("English"), { expect: { css: "html" }, attr: { lang: "en" } }];

export const flows = [
  {
    id: "mopup-mcp-sandboxes-language",
    title: "Switch to the pseudo-locale, then read the Sandboxes page, a new sandbox's details and a sandbox's flight record in it, and switch back",
    route: APPEARANCE,
    flags: FLAGS,
    query: DOCKER,
    steps: [
      ...toPseudo,
      { go: "#/sandboxes" },
      { expect: { role: "button", name: pseudo("New Sandbox") } },
      { expect: { role: "heading", name: pseudo("Isolation") } },
      { expect: { role: "list", name: pseudo("Runtimes that give containers their own kernel") } },
      { expect: { role: "button", name: pseudo("More actions for") } },
      { shot: "sandboxes" },
      { click: { role: "button", name: pseudo("New Sandbox") } },
      { expect: { role: "radiogroup", name: pseudo("Start from") } },
      { expect: { role: "radio", name: pseudo("An empty sandbox") } },
      { click: { role: "button", name: pseudo("Next") } },
      { expect: { role: "textbox", name: pseudo("Name") } },
      { expect: { role: "radio", name: pseudo("Only Listed Hosts") } },
      { shot: "new-sandbox", of: { role: "dialog" } },
      { click: { role: "button", name: pseudo("Cancel") } },
      { expect: { role: "dialog" }, count: 0 },
      { go: SANDBOX },
      { expect: { role: "tab", name: pseudo("Flight Recorder") } },
      { expect: { role: "tab", name: pseudo("Ports and Limits") } },
      { expect: { role: "button", name: pseudo("Export Markdown") } },
      { expect: { role: "searchbox", name: pseudo("Filter events") } },
      { shot: "flight" },
      ...toEnglish,
      { go: SANDBOX },
      { expect: { role: "tab", name: "Flight Recorder", exact: true } },
      { expect: { role: "button", name: "Export Markdown…" } },
    ],
  },
  {
    id: "mopup-mcp-ai-language",
    title: "Switch to the pseudo-locale, then read the AI page, its agents and an MCP server's page in it, and switch back",
    route: APPEARANCE,
    flags: FLAGS,
    query: DOCKER,
    steps: [
      ...toPseudo,
      { go: "#/ai" },
      { expect: { role: "heading", name: pseudo("Ask Quayside") } },
      { expect: { role: "list", name: pseudo("Suggested questions") } },
      { expect: { role: "heading", name: pseudo("Agents") } },
      { expect: { role: "link", name: pseudo("Open Call Log") } },
      { expect: { role: "heading", name: pseudo("Connect an agent") } },
      { expect: { role: "list", name: pseudo("MCP servers") } },
      { shot: "ai" },
      { go: GITHUB },
      { expect: { role: "tab", name: pseudo("Tools") } },
      { expect: { role: "tab", name: pseudo("Flight Recorder") } },
      { expect: { role: "button", name: pseudo("Set Every Tool") } },
      { expect: { role: "searchbox", name: pseudo("Filter tools") } },
      { shot: "server" },
      { click: { role: "tab", name: pseudo("Settings") } },
      { expect: { role: "textbox", name: pseudo("Toolset name") } },
      { shot: "server-settings" },
      ...toEnglish,
      { go: GITHUB },
      { expect: { role: "tab", name: /^Tools/ } },
      { expect: { role: "button", name: "Set Every Tool…" } },
    ],
  },
  {
    id: "mopup-mcp-approval-language",
    title: "An agent's request that arrives after a reload asks in the pseudo-locale chosen before it",
    route: APPEARANCE,
    flags: FLAGS,
    query: DOCKER,
    steps: [
      ...toPseudo,
      // The demo starts again with an agent waiting on an approval; the language is kept with the preferences.
      { go: "?flags=preview-languages,mcp-gateway&engine=docker&scenario=w3-mcp-gateway-ask#/ai" },
      { expect: { role: "alertdialog" } },
      { expect: { css: "html" }, attr: { lang: "en-XA" } },
      { expect: { role: "alertdialog" }, text: accent("is asking through Quayside's MCP server.") },
      { expect: { role: "button", name: whole("Deny") } },
      { expect: { role: "button", name: whole("Allow for This Session") } },
      { expect: { role: "button", name: whole("Allow") } },
      { shot: "approval", of: { role: "alertdialog" } },
      { wait: 900 },
      { click: { role: "button", name: whole("Deny") } },
      { expectIpc: { cmd: "mcp_respond", args: { decision: "deny" } } },
      { expect: { role: "alertdialog" }, count: 0 },
    ],
  },
];
