import { DockerApiStatusLine, DockerApiSwitch, DockerContextActions, dockerContextHint, DockerEndpoints, DockerToolsActions, dockerToolsHint } from "../../components/DockerApi";
import { PipeWarningLamp, UseQuaysideContext } from "../../components/DockerPipes";
import { useDockerApi, useDockerTools } from "../../lib/dockerApi";
import { pipeWarnings } from "../../lib/dockerPipes";
import { useEngine } from "../../lib/engine";
import { useT, type Translate } from "../../lib/i18n";
import { platform } from "../../lib/platform";
import type { SettingRow, SettingsSection, SettingsGroupId } from "../types";

export const id = "docker-api";
export const order = 70;
export const group: SettingsGroupId = "networking";
export const heading = (t: Translate) => t("settings.dockerApi.title", "Docker API");

export function useSection(): SettingsSection {
  const t = useT();
  const dockerApi = useDockerApi();
  const dockerTools = useDockerTools();
  const { active } = useEngine();
  // Another account or a sandboxed program holding a pipe Docker clients use, each with what to do.
  const warnings = pipeWarnings(dockerApi.data).map(
    (warning, i): SettingRow => ({
      id: `docker-api-taken-${warning.pipe}`,
      label: warning.label,
      hint: warning.text,
      keywords: t("settings.dockerApi.taken.keywords", "docker pipe taken held another account sandbox sandboxed program security warning docker_engine quayside-docker docker_host context"),
      preview: () => <PipeWarningLamp warning={warning} />,
      // The quayside context fixes both pipes, so one button is enough.
      render: () => (i === 0 ? <UseQuaysideContext /> : null),
    }),
  );
  const title = heading(t);
  return {
    id,
    title,
    rows: [
      {
        id: "docker-api-on",
        label: title,
        hint: t(
          "settings.dockerApi.on.hint",
          "Lets Docker clients (the docker CLI, Compose, Testcontainers, VS Code's container tools) use the engine selected here, WSL Containers included. Only you can connect, and anything that can connect can run containers as you.",
        ),
        keywords: t("settings.dockerApi.on.keywords", "docker api socket pipe named pipe docker_engine docker_host compose testcontainers devcontainers vscode client daemon dockerd emulation"),
        preview: () => <DockerApiStatusLine />,
        render: () => <DockerApiSwitch />,
      },
      ...warnings,
      ...(dockerApi.data?.enabled
        ? [
            {
              id: "docker-api-endpoints",
              label: t("settings.dockerApi.endpoints.label", "Where clients connect"),
              hint: t(
                "settings.dockerApi.endpoints.hint",
                {
                  windows: "Set DOCKER_HOST to one of these, or use the quayside context. Windows' default pipe works with no setup at all, when Docker Desktop and Podman aren't using it.",
                  other: "Set DOCKER_HOST to one of these, or use the quayside context.",
                },
                { select: platform },
              ),
              keywords: t("settings.dockerApi.endpoints.keywords", "docker_host npipe pipe socket address endpoint default docker_engine"),
              wide: true,
              render: () => <DockerEndpoints />,
            } satisfies SettingRow,
            {
              id: "docker-context",
              label: t("settings.dockerApi.context.label", "Docker context"),
              hint: dockerContextHint(dockerApi.data),
              keywords: t("settings.dockerApi.context.keywords", "docker context use switch current default"),
              render: () => <DockerContextActions />,
            } satisfies SettingRow,
          ]
        : []),
      {
        id: "docker-cli",
        label: t("settings.dockerApi.cli.label", "docker CLI, Compose and Buildx"),
        hint: dockerToolsHint(dockerTools.data, active?.kind ?? null),
        keywords: t("settings.dockerApi.cli.keywords", "docker cli compose buildx install download path terminal command line plugin"),
        render: () => <DockerToolsActions />,
      },
    ],
  };
}
