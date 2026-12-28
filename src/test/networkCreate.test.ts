import { describe, expect, it } from "vitest";
import type { EngineInfo } from "../lib/api";
import { check, emptyForm, type NetworkDriver, type NetworkSpace } from "../lib/networkCreate";

const space: NetworkSpace = {
  engine: "docker",
  used: [],
  interfaces: [
    { name: "wlp2s0", subnet: "192.168.1.0/24", address: "192.168.1.20", gateway: "192.168.1.1", default: true },
    { name: "enp3s0", subnet: "10.10.0.0/24", address: "10.10.0.5", gateway: null, default: false },
  ],
  networks: 0,
  routes: 2,
  networksProblem: null,
  routesProblem: null,
  ms: 1,
  readMs: 0,
};
const docker = { kind: "docker", displayName: "Docker Engine", capabilities: [] } as unknown as EngineInfo;
const parentIssue = (driver: NetworkDriver, parent: string) => check({ ...emptyForm(), name: "lan", driver, parent }, { engine: docker, networks: [], space, submitted: false }).fields.parent;

describe("a parent interface on the LAN", () => {
  it("points macvlan on Wi-Fi to IPvlan, whose containers share the interface's MAC address", () => {
    const issue = parentIssue("macvlan", "wlp2s0");
    expect(issue?.tone).toBe("warning");
    expect(issue?.text).toBe("wlp2s0 is Wi-Fi. Access points drop traffic from MAC addresses that didn't connect to them, and macvlan gives each container its own. IPvlan containers share wlp2s0's, so they work over Wi-Fi.");
    expect(issue?.fix).toEqual({ label: "Use IPvlan", set: { driver: "ipvlan" } });
    expect(parentIssue("ipvlan", "wlp2s0")).toBeUndefined();
    expect(parentIssue("macvlan", "enp3s0")).toBeUndefined();
  });
});
