import { describe, expect, it } from "vitest";
import findings from "../../src-tauri/tests/golden/docker-clients.json";
import type { DockerApiStatus, DockerEndpoint } from "../lib/api";
import { clientHosts, defaultPipeFor, fourSlashes, pipeName, twoSlashes, type ClientGroup } from "../lib/dockerClients";

const OWN = "\\\\.\\pipe\\quayside-docker";
const DEFAULT = "\\\\.\\pipe\\docker_engine";

const endpoint = (address: string, state: DockerEndpoint["state"] = "listening"): DockerEndpoint => ({ address, dockerHost: `npipe://${address.replace(/\\/g, "/")}`, state, reason: null });
const status = (...endpoints: DockerEndpoint[]): Pick<DockerApiStatus, "endpoints"> => ({ endpoints });

describe("the DOCKER_HOST each client reads", () => {
  it("writes a pipe with four slashes for the docker CLI, Go, Java and Python, two for .NET, and none for Node.js", () => {
    expect(clientHosts(endpoint(OWN))).toEqual([
      { group: "four", host: "npipe:////./pipe/quayside-docker" },
      { group: "dotnet", host: "npipe://./pipe/quayside-docker" },
      { group: "node", host: null },
    ]);
    const fallback = "\\\\.\\pipe\\quayside-docker-7c1e9a04d2b85f36a1e0c4d9b72f8e15";
    expect(clientHosts(endpoint(fallback))?.map((h) => h.host)).toEqual([
      "npipe:////./pipe/quayside-docker-7c1e9a04d2b85f36a1e0c4d9b72f8e15",
      "npipe://./pipe/quayside-docker-7c1e9a04d2b85f36a1e0c4d9b72f8e15",
      null,
    ]);
    expect(fourSlashes("LOCAL\\quayside")).toBe("npipe:////./pipe/LOCAL/quayside");
    expect(twoSlashes("LOCAL\\quayside")).toBe("npipe://./pipe/LOCAL/quayside");
  });

  it("has one value for a socket, which every client reads alike", () => {
    expect(pipeName("/run/user/1000/quayside/docker.sock")).toBeNull();
    expect(clientHosts({ address: "/Users/dev/Library/Application Support/quayside/docker.sock" })).toBeNull();
  });

  it("says where Testcontainers for Node.js goes instead: Windows' default pipe, served, held or off", () => {
    expect(defaultPipeFor(endpoint(DEFAULT), status(endpoint(OWN), endpoint(DEFAULT)))).toBe("self");
    expect(defaultPipeFor(endpoint(OWN), status(endpoint(OWN), endpoint(DEFAULT)))).toBe("served");
    expect(defaultPipeFor(endpoint(OWN), status(endpoint(OWN), endpoint(DEFAULT, "taken")))).toBe("taken");
    expect(defaultPipeFor(endpoint(OWN), status(endpoint(OWN), endpoint(DEFAULT, "skipped")))).toBe("off");
    expect(defaultPipeFor(endpoint(OWN), status(endpoint(OWN)))).toBe("off");
    expect(defaultPipeFor(endpoint(OWN), undefined)).toBe("off");
  });

  it("gives each client a form it was seen to read against Quayside's pipe", () => {
    const group: Record<string, ClientGroup> = { "docker-cli": "four", go: "four", java: "four", python: "four", dotnet: "dotnet", node: "node" };
    const hosts = clientHosts(endpoint(OWN))!;
    expect(findings.clients.length).toBeGreaterThan(0);
    for (const client of findings.clients) {
      const host = hosts.find((h) => h.group === group[client.id])?.host;
      expect(host, `${client.id} is in a group`).not.toBeUndefined();
      if (host === null) {
        expect(client.reads, `${client.name} reads a pipe, so give it one`).toEqual([]);
        continue;
      }
      const form = findings.forms.find((f) => f.address === host);
      expect(form, `${host} is one of the forms the clients ran with`).toBeTruthy();
      expect(client.reads, `${client.name} is given ${host}`).toContain(form!.id);
    }
  });
});
