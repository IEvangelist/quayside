/**
 * The locale dates and numbers follow. The Language setting sets it (src/lib/i18n.tsx); until then,
 * and while the window is in English, it's the system's first language, so English keeps the
 * system's date and number formats.
 */

/**
 * A language tag Intl accepts, or `undefined` for the default. On Linux, WebKitGTK reports the
 * POSIX locale, such as "C" when LANG isn't set, and Intl throws on that.
 */
export function validLocale(tag: string | null | undefined): string | undefined {
  if (!tag) return undefined;
  try {
    return Intl.getCanonicalLocales(tag)[0];
  } catch {
    return undefined;
  }
}

/** The system's languages, most preferred first, as Intl accepts them. */
export function systemLocales(): string[] {
  if (typeof navigator === "undefined") return [];
  const list = navigator.languages?.length ? navigator.languages : navigator.language ? [navigator.language] : [];
  return list.map(validLocale).filter((tag): tag is string => !!tag);
}

let current: string | undefined = systemLocales()[0];

/** The locale for dates and numbers now; undefined leaves it to Intl. */
export function formatLocale(): string | undefined {
  return current;
}

/** Changes it, when the window's language changes. Formatters in format.ts rebuild on their next use. */
export function setFormatLocale(tag: string | undefined) {
  current = validLocale(tag) ?? systemLocales()[0];
}
