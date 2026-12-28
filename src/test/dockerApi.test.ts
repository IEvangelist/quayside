import { describe, expect, it } from "vitest";
import type { DockerApiStatus, DockerEndpoint } from "../lib/api";
import { dotnetDockerHost, endpointState } from "../lib/dockerApi";
import { pipeWarnings } from "../lib/dockerPipes";

describe("dotnetDockerHost", () => {
  it("gives Docker.DotNet's form of a pipe, and nothing for sockets", () => {
    expect(dotnetDockerHost("npipe:////./pipe/quayside-docker")).toBe("npipe://./pipe/quayside-docker");
    expect(dotnetDockerHost("npipe:////./pipe/docker_engine")).toBe("npipe://./pipe/docker_engine");
    expect(dotnetDockerHost("unix:///run/user/1000/quayside/docker.sock")).toBeNull();
  });
});

describe("pipes someone else holds", () => {
  const pipe = (more: Partial<DockerEndpoint>): DockerEndpoint => ({
    address: "\\\\.\\pipe\\docker_engine",
    dockerHost: "npipe:////./pipe/docker_engine",
    state: "taken",
    reason: null,
    ...more,
  });
  const status = (endpoints: DockerEndpoint[], enabled = true): DockerApiStatus => ({
    enabled,
    claimDefault: true,
    endpoints,
    engine: "wslc",
    route: null,
    connections: 0,
    requests: 0,
    context: { name: "quayside", exists: false, current: false, configDir: null },
  });
  const fallback = pipe({
    address: "\\\\.\\pipe\\quayside-docker-7c1e9a04d2b85f36a1e0c4d9b72f8e15",
    state: "listening",
    holder: { kind: "account", name: "DEV-PC\\sam" },
    warning: "Another account on this computer (DEV-PC\\sam) holds \\\\.\\pipe\\quayside-docker, so Quayside serves on a pipe of its own instead.",
  });

  it("warns about another account or a sandboxed program, Quayside's own pipe first", () => {
    const sandboxed = pipe({ holder: { kind: "sandboxed", program: "helper.exe" }, warning: "A sandboxed program running as you (helper.exe) holds \\\\.\\pipe\\docker_engine." });
    expect(pipeWarnings(status([fallback, sandboxed]))).toEqual([
      { pipe: "own", label: "Quayside's pipe", holder: fallback.holder, text: fallback.warning },
      { pipe: "default", label: "Windows' default Docker pipe", holder: sandboxed.holder, text: sandboxed.warning },
    ]);
    expect(endpointState(sandboxed)).toBe("A sandboxed program holds it");
    expect(endpointState(pipe({ holder: { kind: "account", name: null } }))).toBe("Another account holds it");
    expect(endpointState(fallback)).toBe("Listening");
  });

  it("stays quiet about Podman, a backend that names nobody, and an endpoint that's off", () => {
    const podman = pipe({ holder: { kind: "yours", program: "Podman" }, reason: "Podman already serves this pipe, so Quayside leaves it alone." });
    expect(pipeWarnings(status([pipe({ state: "listening" }), podman]))).toEqual([]);
    expect(endpointState(podman)).toBe("In use by another program");
    expect(endpointState(pipe({})), "an older backend sends no holder").toBe("In use by another program");
    expect(pipeWarnings(status([fallback], false))).toEqual([]);
    expect(pipeWarnings(status([pipe({ holder: { kind: "unknown" }, warning: "?" })])), "only another account or a sandbox warns").toEqual([]);
    expect(pipeWarnings(undefined)).toEqual([]);
  });
});
