import { useContext, useEffect } from "react";
import { ChevronDown } from "lucide-react";
import { Button as AriaButton, Label, ListBox, ListBoxItem, Popover, Radio, RadioGroup, Select, SelectValue } from "react-aria-components";
import { fontStack, type FontRole } from "../lib/fonts";
import { fontChoices } from "../lib/fontChoices";
import { t, useT } from "../lib/i18n";
import { SettingLocked } from "../lib/policyView";
import { palettes, type Palette } from "../lib/preferences";

/** A tiny Quayside window drawn with whatever palette tokens are in scope. */
function MiniWindow() {
  return (
    <span className="mini" aria-hidden="true">
      <span className="mini-side">
        <i data-on />
        <i />
        <i />
        <i />
      </span>
      <span className="mini-main">
        <span className="mini-title" />
        <span className="mini-search" />
        <span className="mini-table">
          <span className="mini-row mini-head">
            <i />
            <i />
          </span>
          <span className="mini-row">
            <b data-tone="ok" />
            <i />
            <u />
          </span>
          <span className="mini-row">
            <b data-tone="ok" />
            <i />
            <u />
          </span>
          <span className="mini-row">
            <b data-tone="warn" />
            <i />
            <u />
          </span>
          <span className="mini-row">
            <b />
            <i />
            <u />
          </span>
        </span>
        <span className="mini-button" />
      </span>
    </span>
  );
}

/** Palettes as live thumbnails, drawn in whichever theme (light or dark) is showing now. */
export function PalettePicker({ value, onChange }: { value: Palette; onChange: (p: Palette) => void }) {
  const t = useT();
  const locked = useContext(SettingLocked);
  return (
    <RadioGroup className="palette-grid" aria-label={t("appearance.palette.label", "Palette")} value={value} onChange={(v) => onChange(v as Palette)} orientation="horizontal" isDisabled={locked}>
      {palettes.map((p) => (
        <Radio key={p.id} value={p.id} className="palette-card" aria-label={t("appearance.palette.option", "{{name}}: {{hint}}", { name: p.label, hint: p.hint })}>
          <span className="palette-thumb" data-palette-preview={p.id}>
            <MiniWindow />
          </span>
          <span className="palette-label">
            <strong>{p.label}</strong>
            <span className="subtle">{p.hint}</span>
          </span>
        </Radio>
      ))}
    </RadioGroup>
  );
}

const samples = (): Record<FontRole, string> => ({
  ui: t("appearance.sample.ui", "Containers, images and volumes · 0123456789"),
  // i18n-ignore: a command and glyphs that show a monospace font.
  mono: "docker run -p 8080:80 nginx:1.27  => != 0O 1lI",
  prose: t("appearance.sample.prose", "Redis is an in-memory data store, used as a cache and message broker."),
});

/** A few telling glyphs shown beside each option in the list. */
const SPECIMEN: Record<FontRole, string> = { ui: "Aa Gg 123", mono: "0O 1lI {}", prose: "Aa Gg 123" }; // i18n-ignore: letters and digits that show a typeface, not words.

const fontStyle = (role: FontRole, family: string) => (family ? { fontFamily: fontStack(role, family) } : { fontFamily: role === "mono" ? "var(--font-mono)" : "var(--font-ui)" });

/**
 * Typical text set in a font. While someone is browsing the list it shows the option they're on,
 * marked as a preview, so they see it before choosing.
 */
export function FontSample({ role, value, preview }: { role: FontRole; value: string; preview?: string | null }) {
  const t = useT();
  const previewing = preview != null && preview !== value;
  return (
    <span className="font-sample" data-role={role} data-previewing={previewing || undefined} aria-hidden="true">
      {previewing && <span className="font-sample-tag">{t("appearance.sample.preview", "Preview")}</span>}
      <span style={fontStyle(role, previewing ? preview : value)}>{samples()[role]}</span>
    </span>
  );
}

/** Reports the option that has focus or hover in the open list. */
function FontOption({ role, family, label, isFocused, onPreview }: { role: FontRole; family: string; label: string; isFocused: boolean; onPreview?: (family: string | null) => void }) {
  useEffect(() => {
    if (isFocused) onPreview?.(family);
  }, [isFocused, family, onPreview]);
  return (
    <>
      <span className="menu-item-label" style={fontStyle(role, family)}>
        {label}
      </span>
      <span className="font-option-specimen" style={fontStyle(role, family)} aria-hidden="true">
        {SPECIMEN[role]}
      </span>
    </>
  );
}

/** A font picker whose options are shown in their own typeface. Only installed fonts are listed. */
export function FontPicker({
  role,
  label,
  value,
  onChange,
  onPreview,
}: {
  role: FontRole;
  label: string;
  value: string;
  onChange: (family: string) => void;
  /** The family being browsed in the open list, or null once it closes. */
  onPreview?: (family: string | null) => void;
}) {
  const choices = fontChoices(role, value);
  const locked = useContext(SettingLocked);
  useT();
  return (
    <div className="font-picker">
      <Select
        className="field"
        aria-label={label}
        isDisabled={locked}
        selectedKey={value || "default"}
        onSelectionChange={(k) => onChange(k === "default" ? "" : String(k))}
        onOpenChange={(open) => !open && onPreview?.(null)}
      >
        <Label className="visually-hidden">{label}</Label>
        <AriaButton className="input select-trigger">
          <SelectValue />
          <ChevronDown size={14} aria-hidden="true" className="subtle" />
        </AriaButton>
        <Popover className="popover" placement="bottom start">
          <ListBox className="menu font-menu" items={choices.map((c) => ({ ...c, id: c.family || "default" }))}>
            {(c) => (
              <ListBoxItem id={c.id} className="menu-item font-option" textValue={c.label}>
                {({ isFocused, isHovered }) => <FontOption role={role} family={c.family} label={c.label} isFocused={isFocused || isHovered} onPreview={onPreview} />}
              </ListBoxItem>
            )}
          </ListBox>
        </Popover>
      </Select>
    </div>
  );
}
