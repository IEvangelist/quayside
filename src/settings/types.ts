import type { ReactNode } from "react";
import type { FeatureId } from "../lib/features";
import type { Translate } from "../lib/i18n";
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

/** The groups Settings' side list shows, one at a time; src/settings/groups.ts names them. */
export type SettingsGroupId = "general" | "appearance" | "engines" | "images" | "networking" | "developer" | "organization" | "labs" | "about";

/**
 * One file in src/settings/sections. `group` says which page of Settings it's on, `order` places it
 * within that group (gaps of 10 leave room for new ones), and `heading` is its title, which the side
 * list shows without building the section. `useSection` builds it, so it may call hooks: it runs in
 * a component of its own, only while the section's group is open or a search looks through every
 * group, and new data for it renders that section alone. It returns null when the section has
 * nothing to show right now.
 */
export interface SettingsSectionModule {
  id: string;
  order: number;
  group: SettingsGroupId;
  heading: (t: Translate) => string;
  /**
   * A Labs flag the section waits for. While it's off, `useSection` returns null unless the section
   * still has something to do (Local domains, for a certificate authority made while it was on), the
   * side list leaves it out of a closed group, and a link to it that finds nothing opens Labs at the
   * flag.
   */
  flag?: FeatureId;
  useSection: () => SettingsSection | null;
}
