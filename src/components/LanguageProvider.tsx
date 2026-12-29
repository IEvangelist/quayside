/**
 * Puts the window in the language the Language setting picks (src/lib/i18n.tsx). The catalog,
 * React Aria's own strings and `<html lang>` change together, and dates and numbers follow.
 */
import type { QueryClient } from "@tanstack/react-query";
import { useEffect, type ReactNode } from "react";
import { I18nProvider } from "react-aria-components";
import { fillAriaStrings } from "../lib/ariaStrings";
import { FEATURES_KEY, featuresApi, isOn, useFeatures } from "../lib/features";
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
  const { data } = useFeatures();
  // Until the flags arrive, a Preview language can't be told from one that's off; the window keeps what it shows.
  const target = data ? resolveLanguage(preferences.language, isOn(data, "preview-languages")) : null;
  useEffect(() => {
    if (target) void showLanguage(target);
  }, [target]);
  const { locale, language } = useLanguage();
  return <I18nProvider locale={ariaLocale(locale, language)}>{children}</I18nProvider>;
}

/**
 * Before the first render: a window that will show a Preview language loads it first, so it opens
 * in that language instead of flashing English. Asks for the flags only when the setting could pick
 * one, and waits at most 300 ms.
 */
export async function prepareLanguage(client: QueryClient): Promise<void> {
  const choice = sanitizePreferences(readJson<unknown>(PREFERENCES_KEY, null)).language ?? defaultPreferences.language;
  if (resolveLanguage(choice, true) === "en") return;
  const work = (async () => {
    const view = await featuresApi.list();
    client.setQueryData(FEATURES_KEY, view);
    const language = resolveLanguage(choice, isOn(view, "preview-languages"));
    if (language !== "en") await showLanguage(language);
  })();
  await Promise.race([work.catch(() => undefined), new Promise((resolve) => setTimeout(resolve, 300))]);
}
