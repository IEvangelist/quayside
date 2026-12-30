import { EngineResourcesPanel } from "../../components/EngineResources";
import { useEngine } from "../../lib/engine";
import { useT, type Translate } from "../../lib/i18n";
import type { SettingsSection, SettingsGroupId } from "../types";

export const id = "resources";
export const order = 60;
export const group: SettingsGroupId = "engines";
export const heading = (t: Translate) => t("settings.resources.title", "Engine resources");

export function useSection(): SettingsSection | null {
  const t = useT();
  const { engines, active } = useEngine();
  if (!active) return null;
  const engineName = engines.find((e) => e.kind === active.kind)?.displayName ?? t("settings.resources.engineResources.unnamed", "The engine");
  return {
    id,
    title: heading(t),
    rows: [
      {
        id: "engine-resources",
        label: engineName,
        tag: t("settings.resources.engineResources.tag", "In use"),
        hint: t("settings.resources.engineResources.hint", "The processors, memory and disk the engine in use may use. Changes apply when it restarts."),
        keywords: t("settings.resources.engineResources.keywords", "resources cpu cpus memory ram disk idle timeout restart engine ports network"),
        wide: true,
        render: () => <EngineResourcesPanel engine={active.kind} engineName={engineName} />,
      },
    ],
  };
}
