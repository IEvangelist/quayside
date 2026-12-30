import { beforeAll, describe, expect, it } from "vitest";
import { catalogText, compareCounts, countUntranslated, extract, fillTranslations, pendingTranslations, pruneTranslations, readBaseline, readsAsText, scanFiles, scanSource, translationProblems, translations, type Scan } from "../../scripts/i18n.mjs";
import { LAZY_ARIA_LOCALES } from "../../scripts/vite-i18n.mjs";
import { LANGUAGES } from "../lib/i18n";
import ariaSource from "../lib/ariaStrings.ts?raw";
import englishText from "../locales/strings.en.json?raw";

/** Every source file, read once for the catalog and the ratchet. */
let scans: Map<string, Scan>;
beforeAll(() => {
  scans = scanFiles();
}, 60_000);

const scan = (code: string, file = "src/x.tsx") => scanSource(file, code);
const texts = (code: string) => scan(code).untranslated.map((u) => u.text);
const problemsIn = (...files: string[]) => extract(new Map(files.map((code, i) => [`src/sample${i}.tsx`, scan(code, `src/sample${i}.tsx`)]))).problems.map((p) => p.problem);

describe("the English catalog", () => {
  it("holds every message the source declares, as `node scripts/i18n.mjs extract` writes it", () => {
    const { catalog, problems } = extract(scans);
    expect(problems).toEqual([]);
    expect(catalogText(catalog), "src/locales/strings.en.json is out of date: run node scripts/i18n.mjs extract").toBe(englishText.replace(/\r\n/g, "\n"));
  });

  it("refuses messages it can't collect or that would clash", () => {
    expect(problemsIn(`t(id, "Hello")`)).toEqual(["a message needs its id as a string literal"]);
    expect(problemsIn("t(\"a.b\", `Hello ${name}`)")).toEqual(["a.b: the English message must be a string literal, or an object of string literals for plural and select forms"]);
    expect(problemsIn(`t("a.b", "Hello")`, `t("a.b", "Hi")`)[0]).toMatch(/^a\.b is already "Hello" at .*sample0\.tsx:1; one id, one message$/);
    expect(problemsIn(`t("a.b", "Hello"); t("a.b.c", "Hi")`)[0]).toMatch(/^a\.b is a message and also holds a\.b\.c/);
    expect(problemsIn(`t("a.one", "Hello")`)).toEqual(["a.one: no part of an id can be a plural form (zero, one, two, few, many, other)"]);
    expect(problemsIn(`t("Bad-Id", "Hello")`)).toEqual(["Bad-Id: an id is dotted lowerCamelCase words, such as settings.appearance.language"]);
    expect(problemsIn(`t("a.b", { one: "{{count}} thing" }, { count })`)).toEqual(['a.b: plural and select forms need "other"']);
    expect(problemsIn(`t("a.b", "Turn on {{#labs}}Labs")`)).toEqual(["a.b: {{#labs}} is never closed"]);
    expect(problemsIn(`t("a.b", "Hello {{first name}}")`)).toEqual(["a.b: {{first name}} isn't a placeholder; use letters, digits and _"]);
    expect(problemsIn(`<T id="a.b" message="Hello {{#b}}there{{/b}}" values={{ b: (x) => x }} />`, `t("a.b", "Hello {{#b}}there{{/b}}")`)).toEqual([]);
  });

  it("refuses a message that only joins a list, since its words and commas stay English in every language", () => {
    const joined = (id: string) => `${id}: joins a list by hand, so English's "and" and commas show in every language; pass the items to formatList in src/lib/lists.ts`;
    expect(problemsIn(`t("a.and", "{{rest}} and {{last}}")`, `t("a.or", "{{a}} or {{b}}")`, `t("a.commas", "{{a}}, {{b}}, {{c}}")`, `t("a.oxford", "{{names}}, and {{count}} more")`)).toEqual([
      joined("a.and"),
      joined("a.or"),
      joined("a.commas"),
      joined("a.oxford"),
    ]);
    expect(problemsIn(`t("a.more", { one: "{{names}} and {{count}} more", other: "{{names}} and {{count}} more" }, { count })`)).toEqual([joined("a.more")]);
    // A pair of facts, and a sentence a translator sees whole, are fine.
    expect(problemsIn(`t("a.pair", "{{name}}, {{state}}")`, `t("a.sentence", "Deletes its {{workloads}} and {{services}} from {{namespace}}.")`)).toEqual([]);
  });

  it("collects messages inside code attributes, such as an action's button", () => {
    const { messages } = scan(`<Empty action={<Button>{t("a.retry", "Retry")}</Button>} value={t("a.value", "Hello")} />`);
    expect(messages.map((m) => m.id)).toEqual(["a.retry", "a.value"]);
  });
});

describe("the Preview languages' files", () => {
  it("each check out against English", () => {
    for (const [file, tree] of Object.entries(translations())) expect(translationProblems(JSON.parse(englishText), tree), `strings.${file}.json`).toEqual([]);
  });

  it("catch the mistakes a hand edit can make", () => {
    const english = { a: { greet: "Hello {{name}}", count: { one: "{{count}} item", other: "{{count}} items" }, link: "Open {{#labs}}Labs{{/labs}}" } };
    expect(
      translationProblems(english, {
        a: { greet: "Hallo", count: "Artikel", link: "Öffne {{#labs}}Labs{{/labs}} {{extra}}", gone: "Weg" },
      }),
    ).toEqual(['a.greet lost {{name}}: "Hallo"', "a.count is plural or select forms in English", 'a.link has {{extra}}, which English doesn\'t: "Öffne {{#labs}}Labs{{/labs}} {{extra}}"', "a.gone isn't in strings.en.json"]);
    expect(translationProblems(english, { a: { count: { one: "{{count}} Artikel", few: "{{count}} Artikel", other: "{{count}} Artikel" } } })).toEqual([]);
    // Each form against English's form of the same name: "=0" needs no count when English's has none.
    const forms = { b: { none: { "=0": "No items", other: "{{count}} items" }, os: { windows: "On Windows", other: "Elsewhere" } } };
    expect(translationProblems(forms, { b: { none: { "=0": "Keine Artikel", other: "{{count}} Artikel" }, os: { windows: "Unter Windows", other: "Anderswo" } } })).toEqual([]);
    expect(translationProblems(forms, { b: { none: { other: "{{count}} Artikel" }, os: { other: "Anderswo" } } })).toEqual(['b.none lost its "=0" form', 'b.os lost its "windows" form']);
  });

  it("list what a language lacks, and take translations in English's order", () => {
    const english = { a: { count: { one: "{{count}} item", other: "{{count}} items" }, greet: "Hello {{name}}" }, b: { bye: "Bye" } };
    expect(pendingTranslations(english, { a: { greet: "Hallo {{name}}", count: "Artikel" }, old: "Alt" })).toEqual({ "a.count": english.a.count, "b.bye": "Bye" });
    const { tree, problems, added } = fillTranslations(
      english,
      { old: "Alt", a: { greet: "Hallo {{name}}" } },
      { "b.bye": "Tschüss", "a.count": { one: "{{count}} Artikel", other: "{{count}} Artikel" }, "a.greet": "Hallo", "z.gone": "Weg" },
    );
    expect(problems).toEqual(['a.greet lost {{name}}: "Hallo"', "z.gone isn't in strings.en.json"]);
    expect(added).toBe(2);
    expect(catalogText(tree)).toBe(catalogText({ a: { count: { one: "{{count}} Artikel", other: "{{count}} Artikel" }, greet: "Hallo {{name}}" }, b: { bye: "Tschüss" } }));
  });

  it("drop translations English removed or reworded into another shape, so they're pending again", () => {
    const english = { a: { greet: "Hello {{name}}", count: { one: "{{count}} item", other: "{{count}} items" } }, b: { bye: "Bye" } };
    const { tree, dropped } = pruneTranslations(english, { a: { greet: "Hallo", count: "Artikel" }, b: { bye: "Tschüss" }, old: { noun: "Volume" } });
    expect(dropped).toEqual(["a.greet", "a.count", "old.noun"]);
    expect(catalogText(tree)).toBe(catalogText({ b: { bye: "Tschüss" } }));
    expect(pruneTranslations(english, { b: { bye: "Tschüss" } }).dropped).toEqual([]);
  });

  it("match the languages Quayside lists, and React Aria's strings load for each of them", () => {
    const preview = LANGUAGES.filter((l) => l.preview);
    expect(Object.keys(translations()).sort()).toEqual(preview.map((l) => l.file).sort());
    expect(preview.map((l) => l.aria)).toEqual(LAZY_ARIA_LOCALES);
    const loaders = [...ariaSource.matchAll(/"([a-z]{2}-[A-Z]{2})": \(\) => import\("virtual:quayside\/react-aria-strings\/([a-z]{2}-[A-Z]{2})"\)/g)];
    expect(loaders.map((m) => m[1])).toEqual(LAZY_ARIA_LOCALES);
    expect(loaders.every((m) => m[1] === m[2])).toBe(true);
  });
});

describe("the untranslated text ratchet", () => {
  it("lets no file gain untranslated text over src/locales/untranslated.json, and no new file have any", () => {
    const { rose, added } = compareCounts(countUntranslated(scans), readBaseline());
    const fix = (file: string) =>
      `Put new text people read through t() or <T> and run node scripts/i18n.mjs extract (docs/localization.md), or mark text they don't read with // i18n-ignore. ` +
      `\`node scripts/i18n.mjs ratchet --list ${file}\` lists them.`;
    const advice = [
      ...rose.map((r) => `${r.file} has ${r.count} untranslated strings, up from ${r.baseline}. ${fix(r.file)}`),
      ...added.map((a) => `${a.file} isn't in the baseline and has ${a.count} untranslated strings, where it can have none. ${fix(a.file)}`),
    ];
    expect(advice).toEqual([]);
  });

  it("fails on a rise and on a file the baseline doesn't have that has any; a drop is fine", () => {
    expect(compareCounts({ "src/a.tsx": 3, "src/b.tsx": 1, "src/new.tsx": 9 }, { "src/a.tsx": 2, "src/b.tsx": 4, "src/gone.tsx": 1 })).toEqual({
      rose: [{ file: "src/a.tsx", count: 3, baseline: 2 }],
      fell: [{ file: "src/b.tsx", count: 1, baseline: 4 }],
      added: [{ file: "src/new.tsx", count: 9 }],
      gone: ["src/gone.tsx"],
    });
  });

  it("counts text people read: JSX text, text attributes and literals that read as words", () => {
    expect(texts(`<p title="Hover text" className="setting setting-wide" aria-label="close">Hello {name}</p>`)).toEqual(["Hover text", "close", "Hello"]);
    expect(texts(`const a = { label: "Theme", mode: "light", hint: "Used for primary actions." }`)).toEqual(["Theme", "Used for primary actions."]);
    expect(texts("const b = `Read ${n} files`; const c = `quayside.${key}.v1`;")).toEqual(["Read files"]);
    expect(texts(`t("a.b", "Open {{what}}", { what: "Settings" })`)).toEqual(["Settings"]);
    // A code attribute's literals are code, but JSX inside one is what people read.
    expect(texts(`<Fact className="Wide Fact" action={<CopyButton value={id} label="Copy ID" />} />`)).toEqual(["Copy ID"]);
  });

  it("leaves out code: imports, types, comparisons, selectors, console and ignored lines", () => {
    expect(
      texts(
        [
          `import x from "Some Module";`,
          `type Mode = "Light Mode" | "Dark Mode";`,
          `if (e.key === "Enter") {}`,
          `switch (k) { case "Escape": break; }`,
          `el.querySelector(":scope > thead > tr");`,
          `console.warn("Something went wrong here");`,
          `const kept = "Shown Here"; // i18n-ignore`,
          `// i18n-ignore`,
          `const next = "Also Ignored";`,
          `// i18n-ignore-start`,
          `const names = ["Deutsch", "Español"];`,
          `// i18n-ignore-end`,
          `const counted = "Still Counted";`,
        ].join("\n"),
      ),
    ).toEqual(["Still Counted"]);
    expect(texts(`// i18n-ignore-file\nconst a = "Not Counted";`)).toEqual([]);
    expect(readsAsText("Theme")).toBe(true);
    expect(readsAsText("Docker Engine")).toBe(true);
    expect(readsAsText("light")).toBe(false);
    expect(readsAsText("minmax(0, 1fr) auto")).toBe(false);
    expect(readsAsText("{{count}} items")).toBe(false);
  });
});
