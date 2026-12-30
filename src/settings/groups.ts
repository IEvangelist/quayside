import { Building2, Code2, Cpu, FlaskConical, Info, Layers, Network, Palette, SlidersHorizontal, type LucideIcon } from "lucide-react";
import { useT } from "../lib/i18n";
import type { SettingsGroupId } from "./types";

export interface SettingsGroup {
  id: SettingsGroupId;
  title: string;
  icon: LucideIcon;
}

/** Settings' groups in side-list order. The first is where Settings opens. */
export const GROUP_IDS: SettingsGroupId[] = ["about", "general", "appearance", "engines", "images", "networking", "developer", "organization", "labs"];

const ICONS: Record<SettingsGroupId, LucideIcon> = {
  general: SlidersHorizontal,
  appearance: Palette,
  engines: Cpu,
  images: Layers,
  networking: Network,
  developer: Code2,
  organization: Building2,
  labs: FlaskConical,
  about: Info,
};

export function useSettingsGroups(): SettingsGroup[] {
  const t = useT();
  const titles: Record<SettingsGroupId, string> = {
    general: t("settings.groups.general", "General"),
    appearance: t("settings.groups.appearance", "Appearance"),
    engines: t("settings.groups.engines", "Engines"),
    images: t("settings.groups.images", "Images and storage"),
    networking: t("settings.groups.networking", "Networking"),
    developer: t("settings.groups.developer", "Developer tools"),
    organization: t("settings.groups.organization", "Organization"),
    labs: t("settings.groups.labs", "Labs"),
    about: t("settings.groups.about", "About"),
  };
  return GROUP_IDS.map((id) => ({ id, title: titles[id], icon: ICONS[id] }));
}
