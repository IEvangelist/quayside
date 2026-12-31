import type { LucideIcon } from "lucide-react";
import { useContext, useEffect, useState } from "react";
import { Input, Radio, RadioGroup, TextField } from "react-aria-components";
import { formatCount } from "../lib/format";
import { useT } from "../lib/i18n";
import { SettingLocked } from "../lib/policyView";
import type { Preferences } from "../lib/preferences";
import type { SettingRow } from "./types";

/** A row that is just a switch bound to a preference. */
export const switchRow = (key: keyof Preferences, label: string, hint?: string): SettingRow => ({
  id: key,
  label,
  hint,
  isSwitch: { key },
  keys: [key],
  render: () => null,
});

/** One of a few mutually exclusive choices, as a joined segmented control. */
export function Choice<T extends string>({ label, value, options, onChange }: { label: string; value: T; options: { id: T; label: string; icon?: LucideIcon }[]; onChange: (v: T) => void }) {
  const locked = useContext(SettingLocked);
  return (
    <RadioGroup className="segmented choice" aria-label={label} value={value} onChange={(v) => onChange(v as T)} orientation="horizontal" isDisabled={locked}>
      {options.map((o) => {
        const Icon = o.icon;
        return (
          <Radio key={o.id} value={o.id} className="segment">
            {Icon && <Icon size={14} aria-hidden="true" />}
            {o.label}
          </Radio>
        );
      })}
    </RadioGroup>
  );
}

/**
 * Presets as chips plus a Custom field for anything else; values outside the bounds are clamped
 * rather than refused, and the clamp is shown.
 */
export function NumberChoice({
  label,
  value,
  presets,
  min,
  max,
  unit,
  onChange,
}: {
  label: string;
  value: number;
  presets: { value: number; label: string }[];
  min: number;
  max: number;
  unit: string;
  onChange: (v: number) => void;
}) {
  const t = useT();
  const isPreset = presets.some((p) => p.value === value);
  const locked = useContext(SettingLocked);
  const [custom, setCustom] = useState(!isPreset);
  const [draft, setDraft] = useState(String(value));
  useEffect(() => setDraft(String(value)), [value]);
  const commit = () => {
    const n = Math.round(Number(draft.replace(/[,\s_]/g, "")));
    if (!Number.isFinite(n) || n <= 0) return setDraft(String(value));
    const clamped = Math.min(max, Math.max(min, n));
    setDraft(String(clamped));
    onChange(clamped);
  };
  return (
    <div className="number-choice">
      <span className="number-choice-label" aria-hidden="true">
        {label}
      </span>
      <RadioGroup
        className="segmented choice"
        aria-label={label}
        orientation="horizontal"
        isDisabled={locked}
        value={custom ? "custom" : String(value)}
        onChange={(v) => {
          if (v === "custom") return setCustom(true);
          setCustom(false);
          onChange(Number(v));
        }}
      >
        {presets.map((p) => (
          <Radio key={p.value} value={String(p.value)} className="segment">
            {p.label}
          </Radio>
        ))}
        <Radio value="custom" className="segment">
          {t("settings.controls.custom", "Custom")}
        </Radio>
      </RadioGroup>
      {custom && (
        <TextField
          className="number-choice-field"
          aria-label={t("settings.controls.customLabel", "{{label}}, custom", { label })}
          value={draft}
          onChange={setDraft}
          onBlur={commit}
          isDisabled={locked}
          onKeyDown={(e) => (e.key === "Enter" ? commit() : e.continuePropagation())}
        >
          <Input className="input num" inputMode="numeric" />
          <span className="subtle">
            {unit} · {formatCount(min)}–{formatCount(max)}
          </span>
        </TextField>
      )}
    </div>
  );
}
