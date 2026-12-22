import { useQueryClient } from "@tanstack/react-query";
import { CircleCheck, CircleSlash, CircleX, Copy, Download, FolderInput, Trash, TriangleExclamationPoint } from "lucide-react";
import { Switch } from "react-aria-components";
import { api, type DockerApiStatus, type DockerEndpoint } from "../lib/api";
import { useActivity } from "../lib/activity";
import { DOCKER_API_KEY, DOCKER_TOOLS_KEY, dockerApiLine, dotnetDockerHost, endpointState, toolsReady, useDockerApi, useDockerTools } from "../lib/dockerApi";
import { useActiveKind } from "../lib/engine";
import { useUi } from "../lib/ui";
import { CopyButton } from "./DetailLayout";
import { Lamp, type LampSpec } from "./status";
import { Button, SwitchControl } from "./ui";

function useSetApi() {
  const client = useQueryClient();
  const { notify } = useActivity();
  return async (enabled: boolean, claimDefault: boolean) => {
    client.setQueryData<DockerApiStatus>(DOCKER_API_KEY, (s) => (s ? { ...s, enabled, claimDefault } : s));
    try {
      client.setQueryData(DOCKER_API_KEY, await api.dockerApiSet(enabled, claimDefault));
    } catch (e) {
      void client.invalidateQueries({ queryKey: DOCKER_API_KEY });
      notify({ tone: "danger", title: "Couldn't change the Docker API", description: (e as { message: string }).message }, "failure");
    }
  };
}

export function DockerApiSwitch() {
  const { data } = useDockerApi();
  const set = useSetApi();
  return <SwitchControl label="Docker API" isSelected={data?.enabled ?? false} onChange={(enabled) => void set(enabled, data?.claimDefault ?? true)} />;
}

export function DockerApiStatusLine() {
  const line = dockerApiLine(useDockerApi().data);
  if (!line) return null;
  return (
    <span className="setting-hint" data-tone={line.tone} aria-live="polite">
      {line.text}
    </span>
  );
}

function endpointLamp(endpoint: DockerEndpoint): LampSpec {
  const label = endpointState(endpoint);
  switch (endpoint.state) {
    case "listening":
      return { tone: "ok", label, icon: CircleCheck, filled: false };
    case "failed":
      return { tone: "danger", label, icon: CircleX };
    case "taken":
      return { tone: "warn", label, icon: TriangleExclamationPoint };
    default:
      return { tone: "idle", label, icon: CircleSlash };
  }
}

/** Where clients connect, each with its `DOCKER_HOST`, and the default pipe's switch. */
export function DockerEndpoints() {
  const { data } = useDockerApi();
  const set = useSetApi();
  const { notify } = useActivity();
  if (!data?.enabled) return null;
  const [own, fallback] = data.endpoints;
  return (
    <div className="docker-endpoints">
      <ul className="docker-endpoint-list">
        {data.endpoints.map((e) => {
          const name = e === own ? "Quayside's pipe" : "the default pipe";
          const dotnet = dotnetDockerHost(e.dockerHost);
          return (
            <li key={e.address} className="docker-endpoint">
              <span className="mono docker-endpoint-address">{e.address}</span>
              <Lamp spec={endpointLamp(e)} />
              {e.state === "listening" && <CopyButton value={e.dockerHost} label={`Copy DOCKER_HOST for ${name}`} />}
              {e.state === "listening" && dotnet && (
                <Button
                  size="sm"
                  variant="quiet"
                  icon={Copy}
                  aria-label={`Copy DOCKER_HOST for ${name}, for .NET and Testcontainers for .NET`}
                  onPress={async () => {
                    await navigator.clipboard.writeText(dotnet);
                    notify({ tone: "ok", title: `Copied DOCKER_HOST for ${name}, for .NET` }, "info");
                  }}
                >
                  .NET
                </Button>
              )}
              {e.reason && <span className="setting-hint docker-endpoint-reason">{e.reason}</span>}
            </li>
          );
        })}
      </ul>
      {fallback && (
        <Switch className="switch switch-labeled" isSelected={data.claimDefault} onChange={(claim) => void set(true, claim)}>
          <span className="switch-track" aria-hidden="true">
            <span className="switch-thumb" />
          </span>
          <span className="setting-hint">Also serve Windows' default Docker pipe when it's free</span>
        </Switch>
      )}
      {data.route && <p className="setting-hint">Connections reach the engine's own daemon through {data.route}.</p>}
    </div>
  );
}

/** The `quayside` Docker context: make it, switch to it, or switch back. */
export function DockerContextActions() {
  const { data } = useDockerApi();
  const client = useQueryClient();
  const { notify } = useActivity();
  if (!data) return null;
  const set = async (current: boolean | null, done: string) => {
    try {
      client.setQueryData(DOCKER_API_KEY, await api.dockerContextSet(current));
      notify({ tone: "ok", title: done }, "success");
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't change Docker's context", description: (e as { message: string }).message }, "failure");
    }
  };
  const { context } = data;
  return (
    <span style={{ display: "inline-flex", gap: "var(--s2)" }}>
      {!context.exists && (
        <Button size="sm" isDisabled={!data.enabled} onPress={() => void set(null, "Created the quayside context")}>
          Create Context
        </Button>
      )}
      {context.exists && !context.current && (
        <Button size="sm" isDisabled={!data.enabled} onPress={() => void set(true, "The docker CLI now uses Quayside")}>
          Use It
        </Button>
      )}
      {context.current && (
        <Button size="sm" onPress={() => void set(false, "The docker CLI is back on its default context")}>
          Stop Using It
        </Button>
      )}
    </span>
  );
}

export function dockerContextHint(status: DockerApiStatus | undefined): string {
  const base = "A quayside context lets the docker CLI switch to Quayside with docker context use quayside, next to your other contexts.";
  if (!status) return base;
  if (status.context.current) return `${base} It's the current context.`;
  if (status.context.exists) return `${base} It exists; your current context is another one.`;
  return base;
}

/** Install, add to PATH, or remove the docker CLI with Compose and Buildx. */
export function DockerToolsActions() {
  const engine = useActiveKind();
  const { data } = useDockerTools();
  const { runTask, notify } = useActivity();
  const { confirm } = useUi();
  const client = useQueryClient();
  if (!data) return null;
  const ready = toolsReady(data);
  const versions = data.tools.map((t) => t.pinned).filter(Boolean);

  const install = async () => {
    if (!engine) return;
    const [cli, compose, buildx] = data.tools.map((t) => t.pinned);
    const ok = await confirm({
      title: "Get the docker CLI?",
      body: `Quayside downloads the docker CLI ${cli} from download.docker.com, and Docker Compose ${compose} and Buildx ${buildx} from their GitHub releases, into its own folder, checking each against a pinned checksum. It then adds that folder to cliPluginsExtraDirs in Docker's config.json so docker compose and docker buildx work. Nothing is installed system-wide.`,
      confirmLabel: "Download",
      tone: "primary",
    });
    if (!ok) return;
    runTask(
      engine,
      "Get the docker CLI",
      (id, onOutput) =>
        api.dockerToolsInstall(id, onOutput).then((status) => {
          client.setQueryData(DOCKER_TOOLS_KEY, status);
        }),
      { title: "The docker CLI, Compose and Buildx are ready", invalidate: [] },
    );
  };
  const path = async (add: boolean) => {
    try {
      client.setQueryData(DOCKER_TOOLS_KEY, await api.dockerToolsPath(add));
      notify({ tone: "ok", title: add ? "Added to your PATH. New terminals find docker." : "Removed from your PATH" }, "success");
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't change your PATH", description: (e as { message: string }).message }, "failure");
    }
  };
  const remove = async () => {
    const ok = await confirm({
      title: "Remove Quayside's docker CLI?",
      body: "Quayside deletes its copies of the docker CLI, Compose and Buildx, and takes its folder back out of Docker's config.json and your PATH. Your containers and images aren't touched.",
      confirmLabel: "Remove",
      tone: "danger",
    });
    if (!ok) return;
    try {
      client.setQueryData(DOCKER_TOOLS_KEY, await api.dockerToolsUninstall());
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't remove the docker CLI", description: (e as { message: string }).message }, "failure");
    }
  };

  return (
    <span style={{ display: "inline-flex", gap: "var(--s2)", flexWrap: "wrap" }}>
      {!ready && (
        <Button size="sm" icon={Download} isDisabled={!engine || versions.length === 0} onPress={() => void install()}>
          Get the docker CLI…
        </Button>
      )}
      {ready && data.canEditPath && !data.onPath && (
        <Button size="sm" icon={FolderInput} onPress={() => void path(true)}>
          Add to PATH
        </Button>
      )}
      {ready && (
        <Button size="sm" variant="quiet" icon={Trash} onPress={() => void remove()}>
          Remove
        </Button>
      )}
    </span>
  );
}

export function dockerToolsHint(tools: ReturnType<typeof useDockerTools>["data"], engine: string | null): string {
  if (!tools) return "";
  if (toolsReady(tools)) {
    const where = tools.onPath ? "It's on your PATH." : tools.canEditPath ? `It's in ${tools.dir}; add that to your PATH to use docker from any terminal.` : `Add ${tools.dir} to PATH in your shell's profile.`;
    return `Quayside's copy of the docker CLI, with docker compose and docker buildx, is ready. ${where}`;
  }
  const other = tools.otherDocker ? ` You already have one at ${tools.otherDocker}; it works with Quayside's pipe too.` : "";
  const needs = engine ? "" : " Choose an engine first.";
  return `Use Quayside's engine from a terminal with docker, docker compose and docker buildx.${other}${needs}`;
}
