import { listen } from "@tauri-apps/api/event";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { api, type DockerApiStatus, type DockerEndpoint, type DockerToolsStatus } from "./api";
import { holderLabel } from "./dockerPipes";
import { pluralize } from "./format";
import { bindListener } from "./listen";

export const DOCKER_API_KEY = ["docker-api"];
export const DOCKER_TOOLS_KEY = ["docker-tools"];

/** The Docker API endpoint's state, refreshed when it starts, stops or changes engine. */
export function useDockerApi() {
  const client = useQueryClient();
  useEffect(() => bindListener(listen("docker-api://status", () => void client.invalidateQueries({ queryKey: DOCKER_API_KEY })), "docker-api://status"), [client]);
  return useQuery({ queryKey: DOCKER_API_KEY, queryFn: api.dockerApiStatus, refetchInterval: 15_000 });
}

export function useDockerTools() {
  return useQuery({ queryKey: DOCKER_TOOLS_KEY, queryFn: api.dockerToolsStatus, staleTime: 60_000 });
}

/** The endpoint in one sentence. */
export function dockerApiLine(status: DockerApiStatus | undefined): { text: string; tone?: "ok" | "danger" } | null {
  if (!status) return null;
  if (!status.enabled) return { text: "Off. Docker clients can't reach Quayside's engine." };
  const own = status.endpoints[0];
  if (own?.state === "failed") return { text: own.reason ?? "The Docker API couldn't start.", tone: "danger" };
  if (own?.state !== "listening") return { text: "Starting…" };
  const clients = status.connections ? ` ${pluralize(status.connections, "client")} connected.` : "";
  return { text: `On.${clients}`, tone: "ok" };
}

/** What an endpoint's state means, in words. */
export function endpointState(endpoint: DockerEndpoint): string {
  switch (endpoint.state) {
    case "listening":
      return "Listening";
    case "taken":
      return holderLabel(endpoint.holder);
    case "skipped":
      return "Left alone";
    case "failed":
      return "Couldn't open";
    default:
      return "Off";
  }
}

/**
 * A pipe's `DOCKER_HOST` as .NET's Docker client (Docker.DotNet, so Testcontainers for .NET) reads
 * it: `npipe://./pipe/name`, where the docker CLI takes `npipe:////./pipe/name`. Null for sockets,
 * which both read the same way.
 */
export function dotnetDockerHost(dockerHost: string): string | null {
  const pipe = /^npipe:\/\/\/\/\.\/pipe\/(.+)$/.exec(dockerHost);
  return pipe ? `npipe://./pipe/${pipe[1]}` : null;
}

/** Every tool is there and Docker can find the plugins. */
export function toolsReady(tools: DockerToolsStatus | undefined): boolean {
  return !!tools && tools.tools.every((t) => t.installed) && tools.pluginsLinked;
}
