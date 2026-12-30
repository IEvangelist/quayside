import { GROUP_IDS } from "./groups";
import type { SettingsGroupId, SettingsSectionModule } from "./types";

// Every file in ./sections is a section. A new section is a new file; nothing here changes.
const found = import.meta.glob<SettingsSectionModule>("./sections/*.tsx", { eager: true });

/** The section modules in page order: by group, then by order within it. */
export const sectionModules: SettingsSectionModule[] = Object.values(found).sort((a, b) => GROUP_IDS.indexOf(a.group) - GROUP_IDS.indexOf(b.group) || a.order - b.order);

/** A section's module, by its id. */
export const moduleOf = (section: string): SettingsSectionModule | undefined => sectionModules.find((m) => m.id === section);

/** The group a section is in, for deep links that name only the section. */
export const groupOf = (section: string): SettingsGroupId | undefined => moduleOf(section)?.group;
