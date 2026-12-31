/**
 * Settings > Appearance > Language (docs/localization.md): System and English, the machine-translated
 * languages, each with how much of Quayside its file covers, and the pseudo-locale for checking layouts.
 */
import { openUrl } from "@tauri-apps/plugin-opener";
import { ChevronDown, CircleAlert, LoaderCircle, RotateCw } from "lucide-react";
import { useContext, useMemo } from "react";
import { Button as AriaButton, Header, Label, Link, ListBox, ListBoxItem, ListBoxSection, Popover, Select, SelectValue } from "react-aria-components";
import { messages, translated } from "virtual:quayside/i18n-meta";
import { DOCS_URL } from "../lib/docs";
import { LANGUAGES, languageInfo, languageName, resolveLanguage, useLanguage, useT, type LanguageChoice, type LanguageId, type UiLanguage } from "../lib/i18n";
import { SettingLocked } from "../lib/policyView";
import { useSetting } from "../lib/preferences";
import { showLanguage } from "./LanguageProvider";
import { Button } from "./ui";

const PREVIEW = LANGUAGES.filter((l) => l.preview);

/** How many of the English catalog's messages a language's file has. */
export const translatedCount = (id: LanguageId) => translated[languageInfo(id)?.file ?? ""] ?? 0;

/** A language as the window names it: in itself, or "Pseudo-locale". */
function useNameOf() {
  const t = useT();
  return (language: UiLanguage) => (language === "pseudo" ? t("settings.appearance.language.pseudo.label", "Pseudo-locale") : (languageInfo(language)?.name ?? language));
}

export function LanguagePicker() {
  const t = useT();
  const nameOf = useNameOf();
  const { value, set } = useSetting("language");
  const locked = useContext(SettingLocked);
  const { tag, locale } = useLanguage();
  const percent = useMemo(() => new Intl.NumberFormat(locale, { style: "percent", maximumFractionDigits: 0 }), [locale]);
  const label = t("settings.appearance.language.label", "Language");
  const system = t("settings.appearance.language.system", "System");
  const english = languageInfo("en")!.name;

  const coverage = (id: LanguageId) => {
    const count = translatedCount(id);
    return t("settings.appearance.language.coverage", { "=0": "Not translated yet", other: "{{percent}} translated" }, { count, percent: percent.format(messages ? count / messages : 0) });
  };
  const detail = (id: LanguageId) => (id === tag ? coverage(id) : `${languageName(id, tag === "en-XA" ? "en" : tag)} · ${coverage(id)}`);

  return (
    <div className="language-picker">
      <Select className="field" aria-label={label} isDisabled={locked} selectedKey={value} onSelectionChange={(key) => key != null && set(String(key) as LanguageChoice)}>
        <Label className="visually-hidden">{label}</Label>
        <AriaButton className="input select-trigger">
          <SelectValue />
          <ChevronDown size={14} aria-hidden="true" className="subtle" />
        </AriaButton>
        <Popover className="popover" placement="bottom end">
          <ListBox className="menu language-menu">
            <ListBoxSection>
              <ListBoxItem id="system" className="menu-item language-option" textValue={system}>
                <span className="menu-item-label">{system}</span>
                <span className="language-option-detail">{nameOf(resolveLanguage("system"))}</span>
              </ListBoxItem>
              <ListBoxItem id="en" className="menu-item language-option" textValue={english}>
                <span className="menu-item-label" lang="en">
                  {english}
                </span>
              </ListBoxItem>
            </ListBoxSection>
            <ListBoxSection>
              <Header className="language-menu-heading">{t("settings.appearance.language.previewHeading", "Preview: machine-translated")}</Header>
              {PREVIEW.map((l) => (
                <ListBoxItem key={l.id} id={l.id} className="menu-item language-option" textValue={l.name}>
                  <span className="menu-item-label" lang={l.id}>
                    {l.name}
                  </span>
                  <span className="language-option-detail">{detail(l.id)}</span>
                </ListBoxItem>
              ))}
            </ListBoxSection>
            <ListBoxSection>
              <Header className="language-menu-heading">{t("settings.appearance.language.testingHeading", "For checking layouts")}</Header>
              <ListBoxItem id="pseudo" className="menu-item language-option" textValue={nameOf("pseudo")}>
                <span className="menu-item-label">{nameOf("pseudo")}</span>
                <span className="language-option-detail">{t("settings.appearance.language.pseudo.detail", "Accented and a third longer")}</span>
              </ListBoxItem>
            </ListBoxSection>
          </ListBox>
        </Popover>
      </Select>
    </div>
  );
}

/** Under the row's hint: what the language shown is, one on its way, or one that couldn't load. */
export function LanguageStatus() {
  const t = useT();
  const nameOf = useNameOf();
  const { language, loading, failed } = useLanguage();

  if (loading) {
    return (
      <div className="language-status">
        <p role="status">
          <LoaderCircle size={14} className="pull-spinner" aria-hidden="true" />
          {t("settings.appearance.language.loading", "Loading {{language}}…", { language: nameOf(loading) })}
        </p>
      </div>
    );
  }
  if (failed && failed.language !== language) {
    return (
      <div className="language-status" data-tone="danger">
        <p role="alert">
          <CircleAlert size={14} aria-hidden="true" />
          {t("settings.appearance.language.failed", "Couldn't load {{language}}, so Quayside stays in {{current}}: {{reason}}", { language: nameOf(failed.language), current: nameOf(language), reason: failed.message })}
        </p>
        <Button size="sm" icon={RotateCw} onPress={() => void showLanguage(failed.language)}>
          {t("settings.appearance.language.retry", "Try Again")}
        </Button>
      </div>
    );
  }
  if (language === "pseudo") {
    return (
      <div className="language-status">
        <p>
          {t(
            "settings.appearance.language.pseudo.status",
            "Text from Quayside's catalog shows accented and about a third longer, in brackets, so you can see where a translation would be cut off. Text that reads plainly isn't in the catalog yet.",
          )}
        </p>
      </div>
    );
  }
  const info = languageInfo(language);
  if (!info?.preview) return null;
  const count = translatedCount(info.id);
  return (
    <div className="language-status">
      <p>
        <span className="labs-chip stencil">{t("settings.appearance.language.previewChip", "Preview")}</span>
        {t(
          "settings.appearance.language.machine",
          {
            "=0": "Machine translation hasn't reached {{language}} yet, so Quayside shows English. Dates, numbers and the labels built into controls follow {{language}}.",
            other: "Machine-translated, before native speakers have checked it: {{translated}} of {{messages}} messages. The rest shows in English.",
          },
          { count, translated: count, messages, language: info.name },
        )}{" "}
        <Link className="link" onPress={() => void openUrl(`${DOCS_URL}settings#language`)}>
          {t("settings.appearance.language.docs", "About Preview languages")}
        </Link>
      </p>
    </div>
  );
}
