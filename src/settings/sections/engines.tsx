import { useNavigate } from "react-router";
import { EngineAction, engineSentence } from "../../components/EngineSwitcher";
import { EngineReset } from "../../components/EngineReset";
import { EngineUpdateButton, useEngineVersions, versionHint } from "../../components/EngineUpdates";
import { GpuSettings } from "../../components/GpuSettings";
import { elsewhereLamp, engineLamp, Lamp } from "../../components/status";
import { Button } from "../../components/ui";
import { enginesElsewhere, useEngine } from "../../lib/engine";
import type { SettingRow, SettingsSection } from "../types";

export const id = "engines";
export const order = 50;

export function useSection(): SettingsSection {
  const { engines, active, connected } = useEngine();
  const engineVersions = useEngineVersions();
  const navigate = useNavigate();
  return {
    id,
    title: "Engines",
    rows: [
      ...engines.map<SettingRow>((info) => ({
        id: `engine-${info.kind}`,
        label: info.displayName,
        hint: [engineSentence(info), versionHint(engineVersions.data, info.kind)].filter(Boolean).join(" "),
        keywords: "engine wsl docker podman machine default version update install upgrade reset clean delete everything factory",
        render: () => (
          <span style={{ display: "inline-flex", flexWrap: "wrap", justifyContent: "flex-end", gap: "var(--s3)", alignItems: "center" }}>
            <Lamp spec={engineLamp(info.state, active?.kind === info.kind ? connected : true)} />
            <EngineUpdateButton info={info} />
            <EngineReset info={info} />
            <EngineAction info={info} isCurrent={active?.kind === info.kind} />
          </span>
        ),
      })),
      ...enginesElsewhere(engines).map<SettingRow>((e) => ({
        id: `engine-${e.kind}`,
        label: e.displayName,
        hint: e.reason,
        keywords: "engine wsl apple container mac windows unavailable",
        render: () => <Lamp spec={elsewhereLamp} />,
      })),
      {
        id: "engine-gpus",
        label: "GPUs",
        hint: "This computer's GPUs and what each engine can give containers. Check GPU runs a container to prove it.",
        keywords: "gpu gpus graphics nvidia cuda amd radeon intel directx directml dxg dri vulkan toolkit cdi nvidia-smi machine learning ai",
        wide: true,
        render: () => <GpuSettings engines={engines} />,
      },
      {
        id: "engine-move",
        label: "Move to another engine",
        hint: "Bring apps, containers, volumes and images from one engine to another, like from Docker Desktop to WSL Containers or Podman. Nothing is deleted from the engine they come from.",
        keywords: "move migrate transfer docker desktop copy containers volumes images",
        render: () => (
          <Button size="sm" onPress={() => navigate("/move")}>
            Move…
          </Button>
        ),
      },
      {
        id: "engine-data-location",
        label: "Where data lives",
        hint: "See which folder and drive Quayside and each engine keep their data on, and move it to a drive with more room.",
        keywords: "storage location folder drive disk space move data vhdx path",
        render: () => (
          <Button size="sm" onPress={() => navigate("/storage")}>
            Open Storage
          </Button>
        ),
      },
      {
        id: "engine-default",
        label: "Which engine opens",
        hint: "Quayside opens with the engine you last used. If it isn't ready, Quayside asks you instead of switching on its own.",
        keywords: "default engine startup",
        note: true,
        render: () => null,
      },
    ],
  };
}
