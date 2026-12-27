import { EngineResourcesPanel } from "../../components/EngineResources";
import { useEngine } from "../../lib/engine";
import type { SettingsSection } from "../types";

export const id = "resources";
export const order = 60;

export function useSection(): SettingsSection | null {
  const { engines, active } = useEngine();
  if (!active) return null;
  const engineName = engines.find((e) => e.kind === active.kind)?.displayName ?? "The engine";
  return {
    id,
    title: "Engine resources",
    rows: [
      {
        id: "engine-resources",
        label: engineName,
        tag: "In use",
        hint: "The processors, memory and disk the engine in use may use. Changes apply when it restarts.",
        keywords: "resources cpu cpus memory ram disk idle timeout restart engine ports network",
        wide: true,
        render: () => <EngineResourcesPanel engine={active.kind} engineName={engineName} />,
      },
    ],
  };
}
