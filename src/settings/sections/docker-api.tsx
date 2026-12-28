import { DockerApiStatusLine, DockerApiSwitch, DockerContextActions, dockerContextHint, DockerEndpoints, DockerToolsActions, dockerToolsHint } from "../../components/DockerApi";
import { PipeWarningLamp, UseQuaysideContext } from "../../components/DockerPipes";
import { useDockerApi, useDockerTools } from "../../lib/dockerApi";
import { pipeWarnings } from "../../lib/dockerPipes";
import { useEngine } from "../../lib/engine";
import { platform } from "../../lib/platform";
import type { SettingRow, SettingsSection } from "../types";

export const id = "docker-api";
export const order = 70;

export function useSection(): SettingsSection {
  const dockerApi = useDockerApi();
  const dockerTools = useDockerTools();
  const { active } = useEngine();
  // Another account or a sandboxed program holding a pipe Docker clients use, each with what to do.
  const warnings = pipeWarnings(dockerApi.data).map(
    (warning, i): SettingRow => ({
      id: `docker-api-taken-${warning.pipe}`,
      label: warning.label,
      hint: warning.text,
      keywords: "docker pipe taken held another account sandbox sandboxed program security warning docker_engine quayside-docker docker_host context",
      preview: () => <PipeWarningLamp warning={warning} />,
      // The quayside context fixes both pipes, so one button is enough.
      render: () => (i === 0 ? <UseQuaysideContext /> : null),
    }),
  );
  return {
    id,
    title: "Docker API",
    rows: [
      {
        id: "docker-api-on",
        label: "Docker API",
        hint: "Lets Docker clients (the docker CLI, Compose, Testcontainers, VS Code's container tools) use the engine selected here, WSL Containers included. Only you can connect, and anything that can connect can run containers as you.",
        keywords: "docker api socket pipe named pipe docker_engine docker_host compose testcontainers devcontainers vscode client daemon dockerd emulation",
        preview: () => <DockerApiStatusLine />,
        render: () => <DockerApiSwitch />,
      },
      ...warnings,
      ...(dockerApi.data?.enabled
        ? [
            {
              id: "docker-api-endpoints",
              label: "Where clients connect",
              hint: `Set DOCKER_HOST to one of these, or use the quayside context.${platform === "windows" ? " Windows' default pipe works with no setup at all, when Docker Desktop and Podman aren't using it." : ""}`,
              keywords: "docker_host npipe pipe socket address endpoint default docker_engine",
              wide: true,
              render: () => <DockerEndpoints />,
            } satisfies SettingRow,
            {
              id: "docker-context",
              label: "Docker context",
              hint: dockerContextHint(dockerApi.data),
              keywords: "docker context use switch current default",
              render: () => <DockerContextActions />,
            } satisfies SettingRow,
          ]
        : []),
      {
        id: "docker-cli",
        label: "docker CLI, Compose and Buildx",
        hint: dockerToolsHint(dockerTools.data, active?.kind ?? null),
        keywords: "docker cli compose buildx install download path terminal command line plugin",
        render: () => <DockerToolsActions />,
      },
    ],
  };
}
