import { currentLanguage } from "./i18n";

// Apart from format.ts, so it loads with the pages that list things rather than at startup.
const formats = new Map<string, Intl.ListFormat>();

/**
 * Items as one list in the window's language: "web, api and worker", or with `unit` "3 to check,
 * 12 that change" for facts not joined with a word. A list follows the language rather than the
 * system's region, and English is written without a comma before "and", as en-GB's lists are.
 */
export function formatList(items: readonly string[], type: "and" | "unit" = "and"): string {
  const { language, tag } = currentLanguage();
  const locale = language === "en" || language === "pseudo" ? "en-GB" : tag;
  const key = `${locale} ${type}`;
  let format = formats.get(key);
  if (!format) {
    format = new Intl.ListFormat(locale, type === "and" ? { type: "conjunction" } : { type: "unit", style: "short" });
    formats.set(key, format);
  }
  return format.format(items);
}
