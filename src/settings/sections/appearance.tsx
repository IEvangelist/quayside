import { Check, Monitor, Moon, Sun } from "lucide-react";
import { useContext, useMemo, useState } from "react";
import { Radio, RadioGroup } from "react-aria-components";
import { FontPicker, FontSample, PalettePicker } from "../../components/Appearance";
import { LanguagePicker, LanguageStatus, usePreviewLanguages } from "../../components/LanguagePicker";
import type { FontRole } from "../../lib/fonts";
import { LANGUAGES, useLanguage, useT } from "../../lib/i18n";
import { osName, platform } from "../../lib/platform";
import { SettingLocked } from "../../lib/policy";
import { accents, usePreferences, type Accent, type Preferences } from "../../lib/preferences";
import { Choice, switchRow } from "../controls";
import type { SettingsSection } from "../types";

export const id = "appearance";
export const order = 40;

/** Accent colors as swatches: the color is the choice; the row's tag names the current one. */
function AccentPicker({ label, value, onChange }: { label: string; value: Accent; onChange: (a: Accent) => void }) {
  const locked = useContext(SettingLocked);
  return (
    <div className="accent-picker">
      <RadioGroup className="accent-swatches" aria-label={label} value={value} onChange={(v) => onChange(v as Accent)} orientation="horizontal" isDisabled={locked}>
        {accents.map((a) => (
          <Radio key={a.id} value={a.id} className="accent-swatch" data-swatch={a.id} aria-label={a.label}>
            {({ isSelected }) => (
              <>
                <span className="accent-dot" aria-hidden="true">
                  {isSelected && <Check size={14} strokeWidth={3} />}
                </span>
                <span className="accent-tip" aria-hidden="true">
                  {a.label}
                </span>
              </>
            )}
          </Radio>
        ))}
      </RadioGroup>
    </div>
  );
}

export function useSection(): SettingsSection {
  const t = useT();
  const { locale } = useLanguage();
  const { preferences, update } = usePreferences();
  const preview = usePreviewLanguages();
  const [fontPreview, setFontPreview] = useState<Record<FontRole, string | null>>({ ui: null, mono: null, prose: null });
  const previewFont = useMemo(
    () => Object.fromEntries((["ui", "mono", "prose"] as const).map((r) => [r, (family: string | null) => setFontPreview((p) => (p[r] === family ? p : { ...p, [r]: family }))])) as Record<FontRole, (family: string | null) => void>,
    [],
  );
  const percent = useMemo(() => new Intl.NumberFormat(locale, { style: "percent" }), [locale]);
  const labels = {
    theme: t("settings.appearance.theme.label", "Theme"),
    accent: t("settings.appearance.accent.label", "Accent color"),
    accentReach: t("settings.appearance.accentReach.label", "Accent reach"),
    textSize: t("settings.appearance.textSize.label", "Text size"),
    fontUi: t("settings.appearance.fontUi.label", "Interface font"),
    fontMono: t("settings.appearance.fontMono.label", "Code font"),
    fontProse: t("settings.appearance.fontProse.label", "Reading font"),
    density: t("settings.appearance.density.label", "Density"),
    motion: t("settings.appearance.motion.label", "Motion"),
  };
  return {
    id,
    title: t("settings.appearance.title", "Appearance"),
    resetKeys: ["language", "theme", "palette", "accent", "accentReach", "textScale", "fontUi", "fontMono", "fontProse", "density", "motion", "nativeTitleBar"],
    rows: [
      {
        id: "language",
        keys: ["language"],
        label: t("settings.appearance.language.label", "Language"),
        hint: preview.on
          ? t("settings.appearance.language.hint", "System follows {{os}}'s language when Quayside has it.", { os: osName })
          : preview.canTurnOn
            ? t("settings.appearance.language.hintOff", "Quayside is in English. Machine-translated languages are in Labs, under Preview languages.")
            : t("settings.appearance.language.hintEnglish", "Quayside is in English."),
        keywords: `${t("settings.appearance.language.keywords", "language locale translation translated localization preview pseudo")} ${LANGUAGES.map((l) => `${l.name} ${l.english}`).join(" ")}`,
        preview: () => <LanguageStatus />,
        render: () => <LanguagePicker />,
      },
      {
        id: "theme",
        keys: ["theme"],
        label: labels.theme,
        hint: t(
          "settings.appearance.theme.hint",
          { windows: "System follows your {{os}} light or dark setting, including high contrast.", other: "System follows your {{os}} light or dark setting." },
          { select: platform, os: osName },
        ),
        keywords: t("settings.appearance.theme.keywords", "dark light mode color scheme"),
        render: () => (
          <Choice
            label={labels.theme}
            value={preferences.theme}
            onChange={(theme) => update({ theme })}
            options={[
              { id: "system", label: t("settings.appearance.theme.system", "System"), icon: Monitor },
              { id: "light", label: t("settings.appearance.theme.light", "Light"), icon: Sun },
              { id: "dark", label: t("settings.appearance.theme.dark", "Dark"), icon: Moon },
            ]}
          />
        ),
      },
      {
        id: "palette",
        keys: ["palette"],
        label: t("settings.appearance.palette.label", "Palette"),
        hint: t("settings.appearance.palette.hint", "The neutrals behind everything: surfaces, lines and text. Each has a light and a dark side."),
        keywords: t("settings.appearance.palette.keywords", "theme colors scheme high contrast warm cool neutral"),
        wide: true,
        render: () => <PalettePicker value={preferences.palette} onChange={(palette) => update({ palette })} />,
      },
      {
        id: "accent",
        keys: ["accent"],
        label: labels.accent,
        hint: t("settings.appearance.accent.hint", "Used for primary actions, selection and progress."),
        keywords: t("settings.appearance.accent.keywords", "colour highlight"),
        tag: accents.find((a) => a.id === preferences.accent)?.label,
        render: () => <AccentPicker label={labels.accent} value={preferences.accent} onChange={(accent) => update({ accent })} />,
      },
      {
        id: "accent-reach",
        keys: ["accentReach"],
        label: labels.accentReach,
        hint: t(
          "settings.appearance.accentReach.hint",
          "Subtle keeps the accent to controls. Tinted adds a wash of it to the title bar, sidebar and status bar. Vivid also fills the status bar and the current page in the sidebar.",
        ),
        keywords: t("settings.appearance.accentReach.keywords", "accent colour color tint chrome title bar sidebar status bar vivid subtle"),
        render: () => (
          <Choice
            label={labels.accentReach}
            value={preferences.accentReach}
            onChange={(accentReach) => update({ accentReach })}
            options={[
              { id: "subtle", label: t("settings.appearance.accentReach.subtle", "Subtle") },
              { id: "tinted", label: t("settings.appearance.accentReach.tinted", "Tinted") },
              { id: "vivid", label: t("settings.appearance.accentReach.vivid", "Vivid") },
            ]}
          />
        ),
      },
      {
        id: "text-size",
        keys: ["textScale"],
        label: labels.textSize,
        hint: t(
          "settings.appearance.textSize.hint",
          "Scales text, spacing and controls together, so layouts keep their proportions. {{standard}} is the default; {{largest}} meets WCAG's resize-text level without {{os}} display scaling.",
          { standard: percent.format(1), largest: percent.format(2), os: osName },
        ),
        keywords: t("settings.appearance.textSize.keywords", "font size zoom bigger smaller scale accessibility"),
        render: () => (
          <Choice
            label={labels.textSize}
            value={String(preferences.textScale)}
            onChange={(v) => update({ textScale: Number(v) as Preferences["textScale"] })}
            options={([90, 100, 110, 120, 150, 200] as const).map((scale) => ({ id: String(scale), label: percent.format(scale / 100) }))}
          />
        ),
      },
      {
        id: "font-ui",
        keys: ["fontUi"],
        label: labels.fontUi,
        hint: t("settings.appearance.fontUi.hint", "Menus, tables, buttons and headings."),
        keywords: t("settings.appearance.fontUi.keywords", "typeface family font chrome"),
        preview: () => <FontSample role="ui" value={preferences.fontUi} preview={fontPreview.ui} />,
        render: () => <FontPicker role="ui" label={labels.fontUi} value={preferences.fontUi} onChange={(fontUi) => update({ fontUi })} onPreview={previewFont.ui} />,
      },
      {
        id: "font-mono",
        keys: ["fontMono"],
        label: labels.fontMono,
        hint: t("settings.appearance.fontMono.hint", "Logs, the terminal, files and identifiers. New terminals pick it up."),
        keywords: t("settings.appearance.fontMono.keywords", "monospace typeface family font logs terminal ligatures"),
        preview: () => <FontSample role="mono" value={preferences.fontMono} preview={fontPreview.mono} />,
        render: () => <FontPicker role="mono" label={labels.fontMono} value={preferences.fontMono} onChange={(fontMono) => update({ fontMono })} onPreview={previewFont.mono} />,
      },
      {
        id: "font-prose",
        keys: ["fontProse"],
        label: labels.fontProse,
        hint: t("settings.appearance.fontProse.hint", "READMEs and markdown previews."),
        keywords: t("settings.appearance.fontProse.keywords", "serif typeface family font prose readme markdown"),
        preview: () => <FontSample role="prose" value={preferences.fontProse} preview={fontPreview.prose} />,
        render: () => <FontPicker role="prose" label={labels.fontProse} value={preferences.fontProse} onChange={(fontProse) => update({ fontProse })} onPreview={previewFont.prose} />,
      },
      {
        id: "density",
        keys: ["density"],
        label: labels.density,
        hint: t("settings.appearance.density.hint", "Compact fits more rows on screen and hides secondary row details."),
        keywords: t("settings.appearance.density.keywords", "compact comfortable rows spacing"),
        render: () => (
          <Choice
            label={labels.density}
            value={preferences.density}
            onChange={(density) => update({ density })}
            options={[
              { id: "comfortable", label: t("settings.appearance.density.comfortable", "Comfortable") },
              { id: "compact", label: t("settings.appearance.density.compact", "Compact") },
            ]}
          />
        ),
      },
      {
        id: "motion",
        keys: ["motion"],
        label: labels.motion,
        hint: t(
          "settings.appearance.motion.hint",
          {
            windows: "Reduce turns off transitions, spinners and a terminal's blinking cursor. System follows {{os}}'s animation effects setting.",
            other: "Reduce turns off transitions, spinners and a terminal's blinking cursor. System follows {{os}}'s reduce motion setting.",
          },
          { select: platform, os: osName },
        ),
        keywords: t("settings.appearance.motion.keywords", "animation reduce accessibility"),
        render: () => (
          <Choice
            label={labels.motion}
            value={preferences.motion}
            onChange={(motion) => update({ motion })}
            options={[
              { id: "system", label: t("settings.appearance.motion.system", "System") },
              { id: "reduced", label: t("settings.appearance.motion.reduced", "Reduce") },
            ]}
          />
        ),
      },
      ...(platform === "linux"
        ? [
            switchRow(
              "nativeTitleBar",
              t("settings.appearance.nativeTitleBar.label", "Use the system title bar"),
              t("settings.appearance.nativeTitleBar.hint", "Your desktop draws the title bar and window buttons. Quayside's search and tools stay in a bar below it."),
            ),
          ]
        : []),
    ],
  };
}
