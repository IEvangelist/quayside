/**
 * The `DOCKER_HOST` each Docker client reads for one of Quayside's endpoints, for Settings' Copy
 * for menu and the Tests page. Which form a client reads comes from running it against Quayside's
 * pipe (`src-tauri/src/dockerapi/clients.rs`, kept in `src-tauri/tests/golden/docker-clients.json`);
 * `src/test/dockerClients.test.ts` holds this file to those findings.
 */
import type { DockerApiStatus, DockerEndpoint } from "./api";

/** Who reads which form: the docker CLI with Go, Java and Python; .NET; and Node.js. */
export type ClientGroup = "four" | "dotnet" | "node";

export interface ClientHost {
  group: ClientGroup;
  /** The `DOCKER_HOST` to copy, or null when the client reads none for this endpoint. */
  host: string | null;
}

/** Where Testcontainers for Node.js ends up when it can't take the endpoint's pipe. */
export type DefaultPipe = "self" | "served" | "taken" | "off";

/** The name in `\\.\pipe\<name>`, or null for a socket. */
export function pipeName(address: string): string | null {
  const match = /^\\\\\.\\pipe\\(.+)$/.exec(address);
  return match ? match[1] : null;
}

/** The docker CLI's form, which Docker's Go client, docker-java and docker-py read too. */
export function fourSlashes(name: string): string {
  return `npipe:////./pipe/${name.replace(/\\/g, "/")}`;
}

/** .NET's Docker client's form (Docker.DotNet, so Testcontainers for .NET), which refuses four slashes. */
export function twoSlashes(name: string): string {
  return `npipe://./pipe/${name.replace(/\\/g, "/")}`;
}

/**
 * What each client gets for a pipe. A pipe has a form per client, and none for Testcontainers for
 * Node.js, which parses `DOCKER_HOST` as a URL that loses the `.` in `//./pipe/` and finds only
 * Windows' default pipe, by itself. Null for a socket, which every client reads as `dockerHost`.
 */
export function clientHosts(endpoint: Pick<DockerEndpoint, "address">): ClientHost[] | null {
  const name = pipeName(endpoint.address);
  if (!name) return null;
  return [
    { group: "four", host: fourSlashes(name) },
    { group: "dotnet", host: twoSlashes(name) },
    { group: "node", host: null },
  ];
}

/** Whether `endpoint` is Windows' default pipe, which clients find with no `DOCKER_HOST` at all. */
export function isDefaultPipe(endpoint: Pick<DockerEndpoint, "address">): boolean {
  return pipeName(endpoint.address)?.toLowerCase() === "docker_engine";
}

/**
 * What Testcontainers for Node.js reaches while it can't take `endpoint`: the endpoint itself when
 * it's the default pipe, or the default pipe served by Quayside, held by another program, or off.
 */
export function defaultPipeFor(endpoint: Pick<DockerEndpoint, "address">, status: Pick<DockerApiStatus, "endpoints"> | undefined): DefaultPipe {
  if (isDefaultPipe(endpoint)) return "self";
  const fallback = status?.endpoints.find(isDefaultPipe);
  if (fallback?.state === "listening") return "served";
  if (fallback?.state === "taken") return "taken";
  return "off";
}
