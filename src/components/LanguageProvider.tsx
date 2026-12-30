/**
 * Puts the window in the language the Language setting picks (src/lib/i18n.tsx). The catalog,
 * React Aria's own strings and `<html lang>` change together, and dates and numbers follow.
 */
import { useEffect, type ReactNode } from "react";
import { I18nProvider } from "react-aria-components";
import { fillAriaStrings } from "../lib/ariaStrings";
import { languageInfo, resolveLanguage, switchLanguage, useLanguage, type UiLanguage } from "../lib/i18n";
import { defaultPreferences, PREFERENCES_KEY, sanitizePreferences, usePreferences } from "../lib/preferences";
import { readJson } from "../lib/storage";

/** React Aria's strings for a Preview language, loaded with its catalog; English elsewhere. */
const alongside = (language: UiLanguage) => {
  const info = languageInfo(language);
  return fillAriaStrings(info?.preview ? info.aria : null);
};

/**
 * React Aria's locale: the one for dates and numbers, with the language as a private-use subtag.
 * On a German system, English and German both format dates as de-DE, and the subtag still changes,
 * so React Aria's components render their strings again in the new language.
 */
export const ariaLocale = (locale: string | undefined, language: UiLanguage) => (locale ? `${locale}-x-ui-${language.replace(/-/g, "").toLowerCase()}` : undefined);

/** Shows a language with React Aria's strings for it, as the setting does; for trying one again after it failed to load. */
export const showLanguage = (language: UiLanguage) => switchLanguage(language, { alongside });

export function LanguageProvider({ children }: { children: ReactNode }) {
  const { preferences } = usePreferences();
  const target = resolveLanguage(preferences.language);
  useEffect(() => {
    void showLanguage(target);
  }, [target]);
  const { locale, language } = useLanguage();
  return <I18nProvider locale={ariaLocale(locale, language)}>{children}</I18nProvider>;
}

/**
 * Before the first render: a window that will show another language loads it first, so it opens in
 * that language instead of flashing English. Waits at most 300 ms.
 */
export async function prepareLanguage(): Promise<void> {
  const choice = sanitizePreferences(readJson<unknown>(PREFERENCES_KEY, null)).language ?? defaultPreferences.language;
  const language = resolveLanguage(choice);
  if (language === "en") return;
  await Promise.race([showLanguage(language).catch(() => undefined), new Promise((resolve) => setTimeout(resolve, 300))]);
}