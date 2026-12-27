import type { SettingsSection, SettingsSectionModule } from "./types";

// Every file in ./sections is a section. A new section is a new file; nothing here changes.
const found = import.meta.glob<SettingsSectionModule>("./sections/*.tsx", { eager: true });

/** The section modules in page order. */
export const sectionModules: SettingsSectionModule[] = Object.values(found).sort((a, b) => a.order - b.order);

/**
 * Builds every section for this render. The module list is fixed when the app is built, so each
 * section's hooks run in the same order on every render, as React requires.
 */
export function useSettingsSections(): SettingsSection[] {
  return sectionModules.map((m) => m.useSection()).filter((s): s is SettingsSection => s !== null);
}
