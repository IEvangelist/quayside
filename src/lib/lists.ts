import { currentLanguage, t } from "./i18n";

// Apart from format.ts, so it loads with the pages that list things rather than at startup.
const formats = new Map<string, Intl.ListFormat>();

type ListType = "and" | "or" | "unit";

function listFormat(type: ListType): Intl.ListFormat {
  const { language, tag } = currentLanguage();
  const english = language === "en" || language === "pseudo";
  const locale = english ? "en-GB" : tag;
  const key = `${locale} ${type}`;
  let format = formats.get(key);
  if (!format) {
    // Intl's unit lists are for measurements, which Chinese, for one, writes with nothing between them.
    format = new Intl.ListFormat(locale, type === "unit" && english ? { type: "unit", style: "short" } : { type: type === "or" ? "disjunction" : "conjunction" });
    formats.set(key, format);
  }
  return format;
}

/**
 * Items as one list in the window's language: "web, api and worker", with `or` "web, api or worker",
 * and with `unit` "3 to check, 12 that change" for facts English writes without "and". With `max`,
 * the items past it are counted: "web, api, worker and 2 more". A list follows the language rather
 * than the system's region, and English is written without a comma before "and", as en-GB's lists are.
 */
export function formatList(items: readonly string[], type: ListType = "and", max = Infinity): string {
  const more = items.length - max;
  return listFormat(type).format(more > 0 ? [...items.slice(0, max), t("lists.more", { one: "{{count}} more", other: "{{count}} more" }, { count: more })] : items);
}

/** formatList for elements, such as links: the items, with the language's words and commas between them. */
export function formatListParts<T>(items: readonly T[], type: ListType = "and"): (T | string)[] {
  return listFormat(type)
    .formatToParts(items.map((_, i) => `${i}`))
    .map((part) => (part.type === "element" ? items[Number(part.value)] : part.value));
}
