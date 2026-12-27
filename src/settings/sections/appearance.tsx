import { Check, Monitor, Moon, Sun } from "lucide-react";
import { useContext, useMemo, useState } from "react";
import { Radio, RadioGroup } from "react-aria-components";
import { FontPicker, FontSample, PalettePicker } from "../../components/Appearance";
import type { FontRole } from "../../lib/fonts";
import { osName, platform } from "../../lib/platform";
import { SettingLocked } from "../../lib/policy";
import { accents, usePreferences, type Accent, type Preferences } from "../../lib/preferences";
import { Choice, switchRow } from "../controls";
import type { SettingsSection } from "../types";

export const id = "appearance";
export const order = 40;

/** Accent colors as swatches: the color is the choice; the row's tag names the current one. */
function AccentPicker({ value, onChange }: { value: Accent; onChange: (a: Accent) => void }) {
  const locked = useContext(SettingLocked);
  return (
    <div className="accent-picker">
      <RadioGroup className="accent-swatches" aria-label="Accent color" value={value} onChange={(v) => onChange(v as Accent)} orientation="horizontal" isDisabled={locked}>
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
  const { preferences, update } = usePreferences();
  const [fontPreview, setFontPreview] = useState<Record<FontRole, string | null>>({ ui: null, mono: null, prose: null });
  const previewFont = useMemo(
    () => Object.fromEntries((["ui", "mono", "prose"] as const).map((r) => [r, (family: string | null) => setFontPreview((p) => (p[r] === family ? p : { ...p, [r]: family }))])) as Record<FontRole, (family: string | null) => void>,
    [],
  );
  return {
    id,
    title: "Appearance",
    resetKeys: ["theme", "palette", "accent", "accentReach", "textScale", "fontUi", "fontMono", "fontProse", "density", "motion", "nativeTitleBar"],
    rows: [
      {
        id: "theme",
        keys: ["theme"],
        label: "Theme",
        hint: `System follows your ${osName} light or dark setting${platform === "windows" ? ", including high contrast" : ""}.`,
        keywords: "dark light mode color scheme",
        render: () => (
          <Choice
            label="Theme"
            value={preferences.theme}
            onChange={(theme) => update({ theme })}
            options={[
              { id: "system", label: "System", icon: Monitor },
              { id: "light", label: "Light", icon: Sun },
              { id: "dark", label: "Dark", icon: Moon },
            ]}
          />
        ),
      },
      {
        id: "palette",
        keys: ["palette"],
        label: "Palette",
        hint: "The neutrals behind everything: surfaces, lines and text. Each has a light and a dark side.",
        keywords: "theme colors scheme high contrast warm cool neutral",
        wide: true,
        render: () => <PalettePicker value={preferences.palette} onChange={(palette) => update({ palette })} />,
      },
      {
        id: "accent",
        keys: ["accent"],
        label: "Accent color",
        hint: "Used for primary actions, selection and progress.",
        keywords: "colour highlight",
        tag: accents.find((a) => a.id === preferences.accent)?.label,
        render: () => <AccentPicker value={preferences.accent} onChange={(accent) => update({ accent })} />,
      },
      {
        id: "accent-reach",
        keys: ["accentReach"],
        label: "Accent reach",
        hint: "Subtle keeps the accent to controls. Tinted adds a wash of it to the title bar, sidebar and status bar. Vivid also fills the status bar and the current page in the sidebar.",
        keywords: "accent colour color tint chrome title bar sidebar status bar vivid subtle",
        render: () => (
          <Choice
            label="Accent reach"
            value={preferences.accentReach}
            onChange={(accentReach) => update({ accentReach })}
            options={[
              { id: "subtle", label: "Subtle" },
              { id: "tinted", label: "Tinted" },
              { id: "vivid", label: "Vivid" },
            ]}
          />
        ),
      },
      {
        id: "text-size",
        keys: ["textScale"],
        label: "Text size",
        hint: `Scales text, spacing and controls together, so layouts keep their proportions. 100% is the default; 200% meets WCAG's resize-text level without ${osName} display scaling.`,
        keywords: "font size zoom bigger smaller scale accessibility",
        render: () => (
          <Choice
            label="Text size"
            value={String(preferences.textScale)}
            onChange={(v) => update({ textScale: Number(v) as Preferences["textScale"] })}
            options={[
              { id: "90", label: "90%" },
              { id: "100", label: "100%" },
              { id: "110", label: "110%" },
              { id: "120", label: "120%" },
              { id: "150", label: "150%" },
              { id: "200", label: "200%" },
            ]}
          />
        ),
      },
      {
        id: "font-ui",
        keys: ["fontUi"],
        label: "Interface font",
        hint: "Menus, tables, buttons and headings.",
        keywords: "typeface family font chrome",
        preview: () => <FontSample role="ui" value={preferences.fontUi} preview={fontPreview.ui} />,
        render: () => <FontPicker role="ui" label="Interface font" value={preferences.fontUi} onChange={(fontUi) => update({ fontUi })} onPreview={previewFont.ui} />,
      },
      {
        id: "font-mono",
        keys: ["fontMono"],
        label: "Code font",
        hint: "Logs, the terminal, files and identifiers. New terminals pick it up.",
        keywords: "monospace typeface family font logs terminal ligatures",
        preview: () => <FontSample role="mono" value={preferences.fontMono} preview={fontPreview.mono} />,
        render: () => <FontPicker role="mono" label="Code font" value={preferences.fontMono} onChange={(fontMono) => update({ fontMono })} onPreview={previewFont.mono} />,
      },
      {
        id: "font-prose",
        keys: ["fontProse"],
        label: "Reading font",
        hint: "READMEs and markdown previews.",
        keywords: "serif typeface family font prose readme markdown",
        preview: () => <FontSample role="prose" value={preferences.fontProse} preview={fontPreview.prose} />,
        render: () => <FontPicker role="prose" label="Reading font" value={preferences.fontProse} onChange={(fontProse) => update({ fontProse })} onPreview={previewFont.prose} />,
      },
      {
        id: "density",
        keys: ["density"],
        label: "Density",
        hint: "Compact fits more rows on screen and hides secondary row details.",
        keywords: "compact comfortable rows spacing",
        render: () => (
          <Choice
            label="Density"
            value={preferences.density}
            onChange={(density) => update({ density })}
            options={[
              { id: "comfortable", label: "Comfortable" },
              { id: "compact", label: "Compact" },
            ]}
          />
        ),
      },
      {
        id: "motion",
        keys: ["motion"],
        label: "Motion",
        hint: `Reduce turns off transitions and spinners. System follows ${osName}'s ${platform === "windows" ? "animation effects" : "reduce motion"} setting.`,
        keywords: "animation reduce accessibility",
        render: () => (
          <Choice
            label="Motion"
            value={preferences.motion}
            onChange={(motion) => update({ motion })}
            options={[
              { id: "system", label: "System" },
              { id: "reduced", label: "Reduce" },
            ]}
          />
        ),
      },
      ...(platform === "linux"
        ? [switchRow("nativeTitleBar", "Use the system title bar", "Your desktop draws the title bar and window buttons. Quayside's search and tools stay in a bar below it.")]
        : []),
    ],
  };
}
