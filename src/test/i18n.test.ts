import { afterEach, describe, expect, it } from "vitest";
import { flatten, formatLocaleFor, loadCatalog, matchLanguage, resolveLanguage, switchLanguage, t, currentLanguage, type Message } from "../lib/i18n";
import { formatLocale } from "../lib/locale";
import { EXPANSION, pseudo } from "../lib/pseudo";

/** A catalog file as the translation workflow writes one. */
const catalog = (tree: Record<string, unknown>) => async () => flatten(tree);
const containers = { one: "{{count}} container", other: "{{count}} containers" };

afterEach(async () => {
  await switchLanguage("en");
});

describe("t()", () => {
  it("shows the English message, with its placeholders filled and numbers formatted", () => {
    expect(t("test.plain", "Language")).toBe("Language");
    expect(t("test.values", "{{name}} is running on {{engine}}", { name: "shop-web-1", engine: "Docker Engine" })).toBe("shop-web-1 is running on Docker Engine");
    expect(t("test.number", "{{count}} images", { count: 12_345 })).toBe(`${new Intl.NumberFormat(formatLocale()).format(12_345)} images`);
    expect(t("test.digits", "Port {{port}}", { port: "8080" })).toBe("Port 8080");
    expect(t("test.missing", "Hello {{name}}")).toBe("Hello {{name}}");
    expect(t("test.section", "Turn on {{#labs}}Preview languages{{/labs}} in Labs.")).toBe("Turn on Preview languages in Labs.");
  });

  it("picks English's plural form, and an exact number before its category", () => {
    expect(t("test.containers", containers, { count: 1 })).toBe("1 container");
    expect(t("test.containers", containers, { count: 3 })).toBe("3 containers");
    const coverage = { "=0": "Not translated yet", other: "{{count}} translated" };
    expect(t("test.coverage", coverage, { count: 0 })).toBe("Not translated yet");
    expect(t("test.coverage", coverage, { count: 1 })).toBe("1 translated");
  });

  it("picks a select form by value, and other for any value it doesn't name", () => {
    const hint = { windows: "Including high contrast.", other: "Light or dark." };
    expect(t("test.select", hint, { select: "windows" })).toBe("Including high contrast.");
    expect(t("test.select", hint, { select: "linux" })).toBe("Light or dark.");
    expect(t("test.select", hint, { select: "constructor" })).toBe("Light or dark.");
    expect(t("test.select", hint)).toBe("Light or dark.");
  });

  it("uses a language's own plural rules and falls back to other for a form its file lacks", async () => {
    const de = { test: { containers: { one: "{{count}} Container", other: "{{count}} Container (mehrere)" } } };
    expect(await switchLanguage("de", { load: catalog(de) })).toBe(true);
    expect(t("test.containers", containers, { count: 1 })).toBe("1 Container");
    expect(t("test.containers", containers, { count: 2 })).toBe("2 Container (mehrere)");

    // French says "many" for a round million; the workflow only writes the forms English has.
    await switchLanguage("fr", { load: catalog({ test: { containers: { one: "{{count}} conteneur", other: "{{count}} conteneurs" } } }) });
    expect(new Intl.PluralRules("fr").select(1_000_000)).toBe("many");
    expect(t("test.containers", containers, { count: 1_000_000 })).toMatch(/conteneurs$/);

    // Japanese has only "other", and still gets a translation for 1.
    await switchLanguage("ja", { load: catalog({ test: { containers: { one: "コンテナー {{count}} 個 (one)", other: "コンテナー {{count}} 個" } } }) });
    expect(t("test.containers", containers, { count: 1 })).toBe("コンテナー 1 個");
  });

  it("keeps English for a message the file doesn't have, or has in another shape", async () => {
    await switchLanguage("de", { load: catalog({ test: { plain: "Sprache", plural: "kein Plural" } }) });
    expect(t("test.plain", "Language")).toBe("Sprache");
    expect(t("test.other", "Theme")).toBe("Theme");
    // English counts it now; the next translation run catches up. Until then, English's own forms and rules.
    expect(t("test.plural", containers, { count: 1 })).toBe("1 container");
  });
});

describe("the pseudo-locale", () => {
  it("accents every letter, brackets the message and makes it about a third longer", () => {
    const text = "Search settings and change how Quayside looks";
    const out = pseudo(text);
    expect(out.startsWith("[Šéáŕçĥ šéţţîñĝš")).toBe(true);
    expect(out).toMatch(/\S\]$/);
    expect(out).not.toMatch(/[A-Za-z]/);
    const longer = out.length - 2 - text.length;
    expect(longer).toBeGreaterThanOrEqual(Math.round(text.length * EXPANSION));
    expect(longer).toBeLessThanOrEqual(Math.round(text.length * EXPANSION) + 1);
  });

  it("leaves placeholders and section marks for t() to fill", () => {
    expect(pseudo("Hello {{name}}")).toMatch(/^\[Ĥéļļö \{\{name\}\}/);
    expect(pseudo("Turn on {{#labs}}Labs{{/labs}}")).toContain("{{#labs}}Ļáƀš{{/labs}}");
    expect(pseudo("OK").length).toBeGreaterThanOrEqual(6);
  });

  it("is a language of its own: every message through the catalog shows it, other text doesn't", async () => {
    await switchLanguage("pseudo");
    expect(currentLanguage().tag).toBe("en-XA");
    expect(t("test.plain", "Settings")).toMatch(/^\[Šéţţîñĝš/);
    expect(t("test.values", "{{name}} is running", { name: "shop-web-1" })).toMatch(/^\[shop-web-1 îš ŕûññîñĝ/);
    expect(t("test.containers", containers, { count: 2 })).toMatch(/^\[2 çöñţáîñéŕš/);
  });
});

describe("choosing the language", () => {
  const all = ["de", "es", "fr", "ja", "pt-BR", "zh-Hans", "en"] as const;

  it("matches the system's languages by language and script, in the system's order", () => {
    expect(matchLanguage(["de-AT", "en-US"], [...all])).toBe("de");
    expect(matchLanguage(["pt-PT"], [...all])).toBe("pt-BR");
    expect(matchLanguage(["zh-CN"], [...all])).toBe("zh-Hans");
    expect(matchLanguage(["zh-TW"], [...all])).toBeNull();
    expect(matchLanguage(["it-IT", "fr-CA"], [...all])).toBe("fr");
    expect(matchLanguage(["C", "x-bogus"], [...all])).toBeNull();
  });

  it("offers Preview languages and the pseudo-locale only while Preview languages is on", () => {
    expect(resolveLanguage("system", true, ["de-DE"])).toBe("de");
    expect(resolveLanguage("system", false, ["de-DE"])).toBe("en");
    expect(resolveLanguage("en", true, ["de-DE"])).toBe("en");
    expect(resolveLanguage("ja", true, ["en-US"])).toBe("ja");
    expect(resolveLanguage("ja", false, ["en-US"])).toBe("en");
    expect(resolveLanguage("pseudo", true, ["en-US"])).toBe("pseudo");
    expect(resolveLanguage("pseudo", false, ["fr-FR"])).toBe("en");
  });

  it("keeps the system's formats for English, and takes the system's region for another language when it can", () => {
    expect(formatLocaleFor("en", ["de-DE", "en-US"])).toBe("de-DE");
    expect(formatLocaleFor("pseudo", ["en-GB"])).toBe("en-GB");
    expect(formatLocaleFor("de", ["en-US", "de-AT"])).toBe("de-AT");
    expect(formatLocaleFor("de", ["en-US"])).toBe("de");
    expect(formatLocaleFor("pt-BR", ["pt-PT"])).toBe("pt-PT");
    expect(formatLocaleFor("zh-Hans", ["zh-TW"])).toBe("zh-Hans");
  });
});

describe("loading a language", () => {
  it("reads each Preview language's file as a chunk of its own", async () => {
    for (const file of ["de", "es", "fr", "ja", "pt", "zh-Hans"]) expect(await loadCatalog(file)).toBeInstanceOf(Map);
    await expect(loadCatalog("tlh")).rejects.toThrow("Quayside has no strings for tlh.");
  });

  it("reads messages and forms by id, and leaves out anything else", () => {
    const tree = { settings: { title: "Einstellungen", count: { one: "1", other: "n" }, broken: { label: 3 }, list: ["a"] } };
    expect([...flatten(tree)]).toEqual<[string, Message][]>([
      ["settings.title", "Einstellungen"],
      ["settings.count", { one: "1", other: "n" }],
    ]);
  });

  it("switches once everything it loads is in, and a later choice wins over one still loading", async () => {
    let finish = () => {};
    const slow = switchLanguage("de", { load: () => new Promise((resolve) => (finish = () => resolve(flatten({ test: { plain: "Langsam" } })))) });
    expect(currentLanguage().loading).toBe("de");
    expect(await switchLanguage("es", { load: catalog({ test: { plain: "Idioma" } }) })).toBe(true);
    finish();
    expect(await slow).toBe(false);
    expect(currentLanguage().language).toBe("es");
    expect(t("test.plain", "Language")).toBe("Idioma");
  });

  it("stays in the language it shows when one can't load, and says why", async () => {
    await switchLanguage("de", { load: catalog({ test: { plain: "Sprache" } }) });
    expect(await switchLanguage("fr", { load: () => Promise.reject(new Error("the chunk is missing")) })).toBe(false);
    const state = currentLanguage();
    expect(state.language).toBe("de");
    expect(state.failed).toEqual({ language: "fr", message: "the chunk is missing" });
    expect(t("test.plain", "Language")).toBe("Sprache");
    // Picking the language shown again puts the failure behind it.
    expect(await switchLanguage("de")).toBe(true);
    expect(currentLanguage().failed).toBeNull();
  });

  it("formats dates and numbers for the language, then for the system again in English", async () => {
    const system = formatLocale();
    await switchLanguage("de", { load: catalog({}) });
    expect(formatLocale()).toBe(formatLocaleFor("de"));
    expect(t("test.number", "{{count}}", { count: 1234.5 })).toBe(new Intl.NumberFormat(formatLocaleFor("de")).format(1234.5));
    await switchLanguage("en");
    expect(formatLocale()).toBe(system);
  });
});
