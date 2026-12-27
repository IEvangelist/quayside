import type { ReactNode } from "react";
import type { Preferences } from "../lib/preferences";

export interface SettingRow {
  id: string;
  label: string;
  hint?: string;
  keywords?: string;
  render: () => ReactNode;
  wide?: boolean;
  isSwitch?: { key: keyof Preferences };
  /** The preferences the row's control sets, so a policy's lock shows on it and disables it. */
  keys?: (keyof Preferences)[];
  /** A small tag after the label, such as "In use". */
  tag?: string;
  /** Extra content under the hint, such as a font sample. */
  preview?: () => ReactNode;
  /** A plain note with no control; the hint is all there is. */
  note?: boolean;
  /** The control is the whole row, with its own heading (About). */
  bare?: boolean;
}

export interface SettingsSection {
  id: string;
  title: string;
  resetKeys?: (keyof Preferences)[];
  rows: SettingRow[];
  /** Short label-and-value rows flow into columns when there's room. */
  grid?: boolean;
}

/**
 * One file in src/settings/sections. `order` places the section on the page (gaps of 10 leave room
 * for new ones), and `useSection` builds it on every render, so it may call hooks. It returns null
 * when the section has nothing to show right now.
 */
export interface SettingsSectionModule {
  id: string;
  order: number;
  useSection: () => SettingsSection | null;
}
