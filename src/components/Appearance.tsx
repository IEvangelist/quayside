import { ChevronDown } from "lucide-react";
import { Button as AriaButton, Label, ListBox, ListBoxItem, Popover, Radio, RadioGroup, Select, SelectValue } from "react-aria-components";
import { fontChoices, fontStack, type FontRole } from "../lib/fonts";
import { palettes, type Palette } from "../lib/preferences";

/** A tiny Berth window drawn with whatever palette tokens are in scope. */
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
  return (
    <RadioGroup className="palette-grid" aria-label="Palette" value={value} onChange={(v) => onChange(v as Palette)} orientation="horizontal">
      {palettes.map((p) => (
        <Radio key={p.id} value={p.id} className="palette-card" aria-label={`${p.label}: ${p.hint}`}>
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

const SAMPLES: Record<FontRole, string> = {
  ui: "Containers, images and volumes",
  mono: "docker run -p 8080:80 nginx:1.27",
  prose: "Redis is an in-memory data store.",
};

const fontStyle = (role: FontRole, family: string) => (family ? { fontFamily: fontStack(role, family) } : { fontFamily: role === "mono" ? "var(--font-mono)" : "var(--font-ui)" });

/** A line of typical text set in the chosen font, so the choice is visible before you look elsewhere. */
export function FontSample({ role, value }: { role: FontRole; value: string }) {
  return (
    <span className="font-sample" data-role={role} style={fontStyle(role, value)} aria-hidden="true">
      {SAMPLES[role]}
    </span>
  );
}

/** A font picker whose options are shown in their own typeface. Only installed fonts are listed. */
export function FontPicker({ role, label, value, onChange }: { role: FontRole; label: string; value: string; onChange: (family: string) => void }) {
  const choices = fontChoices(role, value);
  const style = (family: string) => fontStyle(role, family);
  return (
    <div className="font-picker">
      <Select className="field" aria-label={label} selectedKey={value || "default"} onSelectionChange={(k) => onChange(k === "default" ? "" : String(k))}>
        <Label className="visually-hidden">{label}</Label>
        <AriaButton className="input select-trigger">
          <SelectValue />
          <ChevronDown size={14} aria-hidden="true" className="subtle" />
        </AriaButton>
        <Popover className="popover" placement="bottom start">
          <ListBox className="menu font-menu" items={choices.map((c) => ({ ...c, id: c.family || "default" }))}>
            {(c) => (
              <ListBoxItem id={c.id} className="menu-item" textValue={c.label}>
                <span className="menu-item-label" style={style(c.family)}>
                  {c.label}
                </span>
              </ListBoxItem>
            )}
          </ListBox>
        </Popover>
      </Select>
    </div>
  );
}
