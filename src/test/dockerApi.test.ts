import { describe, expect, it } from "vitest";
import { dotnetDockerHost } from "../lib/dockerApi";

describe("dotnetDockerHost", () => {
  it("gives Docker.DotNet's form of a pipe, and nothing for sockets", () => {
    expect(dotnetDockerHost("npipe:////./pipe/quayside-docker")).toBe("npipe://./pipe/quayside-docker");
    expect(dotnetDockerHost("npipe:////./pipe/docker_engine")).toBe("npipe://./pipe/docker_engine");
    expect(dotnetDockerHost("unix:///run/user/1000/quayside/docker.sock")).toBeNull();
  });
});
