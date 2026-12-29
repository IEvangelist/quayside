import { describe, expect, it } from "vitest";
import { scanSource } from "../../scripts/i18n.mjs";
import { idKeys, rewriteCatalog, rewriteIds } from "../../scripts/vite-i18n.mjs";
import englishText from "../locales/strings.en.json?raw";

/** Every source file the catalog reads, as scripts/i18n.mjs's sourceFiles() picks them. */
const sources = import.meta.glob<string>(["../**/*.ts", "../**/*.tsx", "!../test/**", "!../locales/**", "!../**/*.d.ts"], { query: "?raw", import: "default", eager: true });

const english = { images: { count: { one: "{{count}} image", other: "{{count}} images" } }, settings: { title: "Settings", language: { label: "Language" } } };

describe("short ids in a build", () => {
  const keys = idKeys(english);

  it("gives each id a key no id can be", () => {
    expect([...keys]).toEqual([
      ["images.count", "A"],
      ["settings.language.label", "B"],
      ["settings.title", "C"],
    ]);
    const many = idKeys(Object.fromEntries(Array.from({ length: 12_000 }, (_, i) => [`m${i}`, "x"])));
    expect(new Set(many.values()).size).toBe(12_000);
    for (const code of many.values()) expect(code).toMatch(/^[A-Z0-9]{1,3}$/);
  });

  it("swaps the ids of t() and <T> and nothing else", () => {
    const code = [
      `const note = "Ellipsis… then an id";`,
      `const a = t("settings.title", "Settings");`,
      `const b = t("images.count", { one: "{{count}} image", other: "{{count}} images" }, { count });`,
      `const c = <T id="settings.language.label" message="Language" />;`,
      `const d = <T id={"settings.title"} message="Settings" />;`,
      `const e = other("settings.title", "Settings");`,
      `const f = t("settings.title");`,
      `const g = "settings.title";`,
      `const h = t("not.in.catalog", "Kept");`,
    ].join("\n");
    expect(rewriteIds("x.tsx", code, keys)).toBe(
      [
        `const note = "Ellipsis… then an id";`,
        `const a = t("C", "Settings");`,
        `const b = t("A", { one: "{{count}} image", other: "{{count}} images" }, { count });`,
        `const c = <T id="B" message="Language" />;`,
        `const d = <T id={"C"} message="Settings" />;`,
        `const e = other("settings.title", "Settings");`,
        `const f = t("settings.title");`,
        `const g = "settings.title";`,
        `const h = t("not.in.catalog", "Kept");`,
      ].join("\n"),
    );
    expect(rewriteIds("x.ts", `const x = 1;`, keys)).toBeNull();
  });

  it("keys a language's catalog by key and drops what English no longer has", () => {
    const german = { images: { count: { one: "{{count}} Image", other: "{{count}} Images" } }, settings: { language: { label: "Sprache" }, gone: "Weg" } };
    expect(rewriteCatalog(german, keys)).toEqual({ A: { one: "{{count}} Image", other: "{{count}} Images" }, B: "Sprache" });
  });

  it("finds every message the catalog finds, in every source file", () => {
    const real = idKeys(JSON.parse(englishText));
    let checked = 0;
    for (const [file, source] of Object.entries(sources)) {
      const before = scanSource(file, source).messages.map((m) => m.id).filter((id) => real.has(id));
      if (before.length === 0) continue;
      const after = scanSource(file, rewriteIds(file, source, real) ?? source).messages.map((m) => m.id);
      expect(after, file).toEqual(before.map((id) => real.get(id)));
      checked += before.length;
    }
    expect(checked).toBeGreaterThanOrEqual(real.size);
  });
});
