import { GROUP_IDS } from "./groups";
import type { SettingsGroupId, SettingsSection, SettingsSectionModule } from "./types";

// Every file in ./sections is a section. A new section is a new file; nothing here changes.
const found = import.meta.glob<SettingsSectionModule>("./sections/*.tsx", { eager: true });

/** The section modules in page order: by group, then by order within it. */
export const sectionModules: SettingsSectionModule[] = Object.values(found).sort((a, b) => GROUP_IDS.indexOf(a.group) - GROUP_IDS.indexOf(b.group) || a.order - b.order);

/** The group a section is in, for deep links that name only the section. */
export const groupOf = (section: string): SettingsGroupId | undefined => sectionModules.find((m) => m.id === section)?.group;

/**
 * Builds every section for this render, each tagged with its group. The module list is fixed when
 * the app is built, so each section's hooks run in the same order on every render, as React requires.
 */
export function useSettingsSections(): (SettingsSection & { group: SettingsGroupId })[] {
  return sectionModules.flatMap((m) => {
    const s = m.useSection();
    return s ? [{ ...s, group: m.group }] : [];
  });
}
