import { useNavigate } from "react-router";
import { EngineAction } from "../../components/EngineAction";
import { engineSentence } from "../../components/EngineSwitcher";
import { EngineReset } from "../../components/EngineReset";
import { EngineUpdateButton, versionHint } from "../../components/EngineUpdateButton";
import { useEngineVersions } from "../../components/EngineUpdates";
import { GpuSettings } from "../../components/GpuSettings";
import { elsewhereLamp, engineLamp, Lamp } from "../../components/status";
import { Button } from "../../components/ui";
import { enginesElsewhere, useEngine } from "../../lib/engine";
import { useT, type Translate } from "../../lib/i18n";
import type { SettingRow, SettingsSection, SettingsGroupId } from "../types";

export const id = "engines";
export const order = 50;
export const group: SettingsGroupId = "engines";
export const heading = (t: Translate) => t("settings.engines.title", "Engines");

export function useSection(): SettingsSection {
  const t = useT();
  const { engines, detecting, active, connected } = useEngine();
  const engineVersions = useEngineVersions();
  const navigate = useNavigate();
  return {
    id,
    title: heading(t),
    rows: [
      ...engines.map<SettingRow>((info) => ({
        id: `engine-${info.kind}`,
        label: info.displayName,
        hint: [engineSentence(info), versionHint(engineVersions.data, info.kind)].filter(Boolean).join(" "),
        keywords: t("settings.engines.engine.keywords", "engine wsl docker podman machine default version update install upgrade reset clean delete everything factory"),
        render: () => (
          <span style={{ display: "inline-flex", flexWrap: "wrap", justifyContent: "flex-end", gap: "var(--s3)", alignItems: "center" }}>
            <Lamp spec={engineLamp(info.state, active?.kind === info.kind ? connected : true)} />
            <EngineUpdateButton info={info} />
            <EngineReset info={info} />
            <EngineAction info={info} isCurrent={active?.kind === info.kind} />
          </span>
        ),
      })),
      ...enginesElsewhere(engines, detecting).map<SettingRow>((e) => ({
        id: `engine-${e.kind}`,
        label: e.displayName,
        hint: e.reason,
        keywords: t("settings.engines.elsewhere.keywords", "engine wsl apple container mac windows unavailable"),
        render: () => <Lamp spec={elsewhereLamp} />,
      })),
      {
        id: "engine-gpus",
        label: t("settings.engines.gpus.label", "GPUs"),
        hint: t("settings.engines.gpus.hint", "This computer's GPUs and what each engine can give containers. Check GPU runs a container to prove it."),
        keywords: t("settings.engines.gpus.keywords", "gpu gpus graphics nvidia cuda amd radeon intel directx directml dxg dri vulkan toolkit cdi nvidia-smi machine learning ai"),
        wide: true,
        render: () => <GpuSettings engines={engines} />,
      },
      {
        id: "engine-move",
        label: t("settings.engines.move.label", "Move to another engine"),
        hint: t(
          "settings.engines.move.hint",
          "Bring apps, containers, volumes and images from one engine to another, like from Docker Desktop to WSL Containers or Podman. Nothing is deleted from the engine they come from.",
        ),
        keywords: t("settings.engines.move.keywords", "move migrate transfer docker desktop copy containers volumes images"),
        render: () => (
          <Button size="sm" onPress={() => navigate("/move")}>
            {t("settings.engines.move.button", "Move…")}
          </Button>
        ),
      },
      {
        id: "engine-data-location",
        label: t("settings.engines.dataLocation.label", "Where data lives"),
        hint: t("settings.engines.dataLocation.hint", "See which folder and drive Quayside and each engine keep their data on, and move it to a drive with more room."),
        keywords: t("settings.engines.dataLocation.keywords", "storage location folder drive disk space move data vhdx path"),
        render: () => (
          <Button size="sm" onPress={() => navigate("/storage")}>
            {t("settings.engines.dataLocation.button", "Open Storage")}
          </Button>
        ),
      },
      {
        id: "engine-default",
        label: t("settings.engines.default.label", "Which engine opens"),
        hint: t("settings.engines.default.hint", "Quayside opens with the engine you last used. If it isn't ready, Quayside asks you instead of switching on its own."),
        keywords: t("settings.engines.default.keywords", "default engine startup"),
        note: true,
        render: () => null,
      },
    ],
  };
}
