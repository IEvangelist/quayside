import { useQueryClient } from "@tanstack/react-query";
import { CircleCheck, CircleSlash, CircleX, Download, FolderInput, Trash, TriangleExclamationPoint } from "lucide-react";
import { Switch } from "react-aria-components";
import { api, type DockerApiStatus, type DockerEndpoint } from "../lib/api";
import { useActivity } from "../lib/activity";
import { DOCKER_API_KEY, DOCKER_TOOLS_KEY, dockerApiLine, endpointState, toolsReady, useDockerApi, useDockerTools } from "../lib/dockerApi";
import { pipeName } from "../lib/dockerClients";
import { useActiveKind } from "../lib/engine";
import { t, useT } from "../lib/i18n";
import { useUi } from "../lib/ui";
import { CopyButton } from "./DetailLayout";
import { CopyFor } from "./DockerClients";
import { Lamp, type LampSpec } from "./status";
import { Button } from "./ui";
import { SwitchControl } from "./pageControls";

// i18n-ignore-start: commands and a config.json key, typed as they are.
const COMPOSE = "docker compose";
const BUILDX = "docker buildx";
const CONTEXT_USE = "docker context use quayside";
const PLUGIN_DIRS = "cliPluginsExtraDirs";
// i18n-ignore-end

function useSetApi() {
  const t = useT();
  const client = useQueryClient();
  const { notify } = useActivity();
  return async (enabled: boolean, claimDefault: boolean) => {
    client.setQueryData<DockerApiStatus>(DOCKER_API_KEY, (s) => (s ? { ...s, enabled, claimDefault } : s));
    try {
      client.setQueryData(DOCKER_API_KEY, await api.dockerApiSet(enabled, claimDefault));
    } catch (e) {
      void client.invalidateQueries({ queryKey: DOCKER_API_KEY });
      notify({ tone: "danger", title: t("dockerApi.set.failed", "Couldn't change the Docker API"), description: (e as { message: string }).message }, "failure");
    }
  };
}

export function DockerApiSwitch() {
  const t = useT();
  const { data } = useDockerApi();
  const set = useSetApi();
  return <SwitchControl label={t("dockerApi.switch.label", "Docker API")} isSelected={data?.enabled ?? false} onChange={(enabled) => void set(enabled, data?.claimDefault ?? true)} />;
}

export function DockerApiStatusLine() {
  useT();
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
  const t = useT();
  const { data } = useDockerApi();
  const set = useSetApi();
  if (!data?.enabled) return null;
  const [own, fallback] = data.endpoints;
  return (
    <div className="docker-endpoints">
      <ul className="docker-endpoint-list">
        {data.endpoints.map((e) => {
          const name = e === own ? t("dockerApi.endpoint.own", "Quayside's pipe") : t("dockerApi.endpoint.default", "the default pipe");
          return (
            <li key={e.address} className="docker-endpoint">
              <span className="mono docker-endpoint-address">{e.address}</span>
              <Lamp spec={endpointLamp(e)} />
              {e.state === "listening" && <CopyButton value={e.dockerHost} label={t("dockerApi.endpoint.copy", "Copy DOCKER_HOST for {{pipe}}", { pipe: name })} />}
              {e.state === "listening" && pipeName(e.address) && <CopyFor endpoint={e} status={data} pipe={name} />}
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
          <span className="setting-hint">{t("dockerApi.defaultPipe.label", "Also serve Windows' default Docker pipe when it's free")}</span>
        </Switch>
      )}
      {data.route && <p className="setting-hint">{t("dockerApi.route", "Connections reach the engine's own daemon through {{route}}.", { route: data.route })}</p>}
    </div>
  );
}

/** The `quayside` Docker context: make it, switch to it, or switch back. */
export function DockerContextActions() {
  const t = useT();
  const { data } = useDockerApi();
  const client = useQueryClient();
  const { notify } = useActivity();
  if (!data) return null;
  const set = async (current: boolean | null, done: string) => {
    try {
      client.setQueryData(DOCKER_API_KEY, await api.dockerContextSet(current));
      notify({ tone: "ok", title: done }, "success");
    } catch (e) {
      notify({ tone: "danger", title: t("dockerApi.context.failed", "Couldn't change Docker's context"), description: (e as { message: string }).message }, "failure");
    }
  };
  const { context } = data;
  return (
    <span style={{ display: "inline-flex", gap: "var(--s2)" }}>
      {!context.exists && (
        <Button size="sm" isDisabled={!data.enabled} onPress={() => void set(null, t("dockerApi.context.created", "Created the quayside context"))}>
          {t("dockerApi.context.create", "Create Context")}
        </Button>
      )}
      {context.exists && !context.current && (
        <Button size="sm" isDisabled={!data.enabled} onPress={() => void set(true, t("dockerApi.context.inUse", "The docker CLI now uses Quayside"))}>
          {t("dockerApi.context.use", "Use It")}
        </Button>
      )}
      {context.current && (
        <Button size="sm" onPress={() => void set(false, t("dockerApi.context.backToDefault", "The docker CLI is back on its default context"))}>
          {t("dockerApi.context.stop", "Stop Using It")}
        </Button>
      )}
    </span>
  );
}

export function dockerContextHint(status: DockerApiStatus | undefined): string {
  const base = t("dockerApi.context.hint", "A quayside context lets the docker CLI switch to Quayside with {{command}}, next to your other contexts.", { command: CONTEXT_USE });
  if (!status) return base;
  if (status.context.current) return `${base} ${t("dockerApi.context.hintCurrent", "It's the current context.")}`;
  if (status.context.exists) return `${base} ${t("dockerApi.context.hintOther", "It exists; your current context is another one.")}`;
  return base;
}

/** Install, add to PATH, or remove the docker CLI with Compose and Buildx. */
export function DockerToolsActions() {
  const t = useT();
  const engine = useActiveKind();
  const { data } = useDockerTools();
  const { runTask, notify } = useActivity();
  const { confirm } = useUi();
  const client = useQueryClient();
  if (!data) return null;
  const ready = toolsReady(data);
  const versions = data.tools.map((tool) => tool.pinned).filter(Boolean);

  const install = async () => {
    if (!engine) return;
    const [cli, compose, buildx] = data.tools.map((tool) => tool.pinned);
    const ok = await confirm({
      title: t("dockerApi.tools.getConfirm", "Get the docker CLI?"),
      body: t(
        "dockerApi.tools.getBody",
        "Quayside downloads the docker CLI {{cli}} from download.docker.com, and Docker Compose {{compose}} and Buildx {{buildx}} from their GitHub releases, into its own folder, checking each against a pinned checksum. It then adds that folder to {{setting}} in Docker's config.json so {{composeCommand}} and {{buildxCommand}} work. Nothing is installed system-wide.",
        { cli: String(cli), compose: String(compose), buildx: String(buildx), setting: PLUGIN_DIRS, composeCommand: COMPOSE, buildxCommand: BUILDX },
      ),
      confirmLabel: t("dockerApi.tools.download", "Download"),
      tone: "primary",
    });
    if (!ok) return;
    runTask(
      engine,
      t("dockerApi.tools.getTask", "Get the docker CLI"),
      (id, onOutput) =>
        api.dockerToolsInstall(id, onOutput).then((status) => {
          client.setQueryData(DOCKER_TOOLS_KEY, status);
        }),
      { title: t("dockerApi.tools.ready", "The docker CLI, Compose and Buildx are ready"), invalidate: [] },
    );
  };
  const path = async (add: boolean) => {
    try {
      client.setQueryData(DOCKER_TOOLS_KEY, await api.dockerToolsPath(add));
      notify({ tone: "ok", title: add ? t("dockerApi.tools.pathAdded", "Added to your PATH. New terminals find docker.") : t("dockerApi.tools.pathRemoved", "Removed from your PATH") }, "success");
    } catch (e) {
      notify({ tone: "danger", title: t("dockerApi.tools.pathFailed", "Couldn't change your PATH"), description: (e as { message: string }).message }, "failure");
    }
  };
  const remove = async () => {
    const ok = await confirm({
      title: t("dockerApi.tools.removeConfirm", "Remove Quayside's docker CLI?"),
      body: t(
        "dockerApi.tools.removeBody",
        "Quayside deletes its copies of the docker CLI, Compose and Buildx, and takes its folder back out of Docker's config.json and your PATH. Your containers and images aren't touched.",
      ),
      confirmLabel: t("dockerApi.tools.remove", "Remove"),
      tone: "danger",
    });
    if (!ok) return;
    try {
      client.setQueryData(DOCKER_TOOLS_KEY, await api.dockerToolsUninstall());
    } catch (e) {
      notify({ tone: "danger", title: t("dockerApi.tools.removeFailed", "Couldn't remove the docker CLI"), description: (e as { message: string }).message }, "failure");
    }
  };

  return (
    <span style={{ display: "inline-flex", gap: "var(--s2)", flexWrap: "wrap" }}>
      {!ready && (
        <Button size="sm" icon={Download} isDisabled={!engine || versions.length === 0} onPress={() => void install()}>
          {t("dockerApi.tools.get", "Get the docker CLI…")}
        </Button>
      )}
      {ready && data.canEditPath && !data.onPath && (
        <Button size="sm" icon={FolderInput} onPress={() => void path(true)}>
          {t("dockerApi.tools.addToPath", "Add to PATH")}
        </Button>
      )}
      {ready && (
        <Button size="sm" variant="quiet" icon={Trash} onPress={() => void remove()}>
          {t("dockerApi.tools.remove", "Remove")}
        </Button>
      )}
    </span>
  );
}

export function dockerToolsHint(tools: ReturnType<typeof useDockerTools>["data"], engine: string | null): string {
  if (!tools) return "";
  if (toolsReady(tools)) {
    const where = tools.onPath
      ? t("dockerApi.tools.hint.onPath", "It's on your PATH.")
      : tools.canEditPath
        ? t("dockerApi.tools.hint.inFolder", "It's in {{folder}}; add that to your PATH to use docker from any terminal.", { folder: tools.dir })
        : t("dockerApi.tools.hint.addFolder", "Add {{folder}} to PATH in your shell's profile.", { folder: tools.dir });
    return `${t("dockerApi.tools.hint.ready", "Quayside's copy of the docker CLI, with {{compose}} and {{buildx}}, is ready.", { compose: COMPOSE, buildx: BUILDX })} ${where}`;
  }
  const parts = [t("dockerApi.tools.hint.use", "Use Quayside's engine from a terminal with docker, {{compose}} and {{buildx}}.", { compose: COMPOSE, buildx: BUILDX })];
  if (tools.otherDocker) parts.push(t("dockerApi.tools.hint.elsewhere", "You already have one at {{path}}; it works with Quayside's pipe too.", { path: tools.otherDocker }));
  if (!engine) parts.push(t("dockerApi.tools.hint.chooseEngine", "Choose an engine first."));
  return parts.join(" ");
}
