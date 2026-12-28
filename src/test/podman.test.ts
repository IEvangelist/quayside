import { describe, expect, it } from "vitest";
import type { Container, EngineInfo } from "../lib/api";
import type { Endpoint, Probe } from "../lib/endpoints";
import { staleKeys } from "../lib/engine";
import { specFromContainer } from "../lib/inspect";
import {
  askFor,
  keptOriginals,
  memberSummary,
  nameProblem,
  podmanSupport,
  podOf,
  podOfEndpoint,
  podPorts,
  quadletWhere,
  secretMountProblem,
  shortReason,
  startsWhen,
  unitDetail,
  unitLamp,
  type Pod,
} from "../lib/podman";
import { statusOf } from "../pages/Ports";

const container = (name: string, more: Partial<Container> = {}): Container => ({
  id: `${name.padEnd(12, "0").replace(/[^0-9a-f]/g, "a").slice(0, 12)}${"0".repeat(52)}`,
  name,
  image: "nginx:1.29-alpine",
  command: null,
  state: "running",
  health: null,
  status: "Up 2 hours",
  createdAt: 1,
  ports: [],
  composeProject: null,
  composeService: null,
  networks: ["podman"],
  ...more,
});

const infra = container("7f3a9c1e2b4d-infra", { id: `7f3a9c1e2b4d${"1".repeat(52)}`, ports: [{ hostIp: "0.0.0.0", hostPort: 8085, containerPort: 8080, protocol: "tcp" }] });
const api = container("ledger-api", { id: `aaaa00000001${"2".repeat(52)}`, ports: infra.ports });
const db = container("ledger-db", { id: `aaaa00000002${"3".repeat(52)}`, state: "exited" });

const ledger: Pod = {
  id: "f".repeat(64),
  name: "ledger",
  status: "degraded",
  createdAt: 1,
  // Podman lists short IDs for a pod's containers; the containers list has long ones.
  infraId: infra.id.slice(0, 12),
  members: [
    { id: api.id.slice(0, 12), name: "ledger-api", state: "running", infra: false },
    { id: db.id.slice(0, 12), name: "ledger-db", state: "exited", infra: false },
    { id: infra.id.slice(0, 12), name: infra.name, state: "running", infra: true },
  ],
  networks: ["podman"],
  labels: {},
};

describe("pods", () => {
  it("say how many of their own containers run, leaving the infra container out", () => {
    expect(memberSummary(ledger)).toBe("1 of 2 running");
    expect(memberSummary({ members: ledger.members.map((m) => ({ ...m, state: "running" as const })) })).toBe("2 containers running");
    expect(memberSummary({ members: [ledger.members[2]] })).toBe("No containers yet");
  });

  it("publish through the infra container, or what their containers list when there's none", () => {
    expect(podPorts(ledger, [api, db, infra])).toEqual(infra.ports);
    const noInfra = { ...ledger, infraId: null };
    const twice = [api, { ...db, ports: [...infra.ports, { hostIp: "0.0.0.0", hostPort: 5432, containerPort: 5432, protocol: "tcp" }] }];
    expect(podPorts(noInfra, twice).map((p) => p.hostPort)).toEqual([8085, 5432]);
  });

  it("are found from any of their containers, by long or short ID", () => {
    expect(podOf([ledger], api)?.name).toBe("ledger");
    expect(podOf([ledger], container("scratchpad"))).toBeUndefined();
    expect(podOf([ledger], { id: "" })).toBeUndefined();
  });

  it("keep the containers they were made from until they're removed, stopped", () => {
    const kept = container("ledger-api-before-pod", { state: "exited" });
    const running = container("ledger-db-before-pod", { state: "running" });
    expect(keptOriginals(ledger, [api, kept, running, container("other-before-pod", { state: "exited" })]).map((c) => c.name)).toEqual(["ledger-api-before-pod"]);
  });

  it("are asked about through a running container of their own, since the infra container has no cat", () => {
    expect(askFor(infra.id, [ledger])).toBe(api.id.slice(0, 12));
    expect(askFor(api.id, [ledger])).toBe(api.id);
    expect(askFor(infra.id, [{ ...ledger, members: ledger.members.map((m) => ({ ...m, state: "exited" as const })) }])).toBe(infra.id);
  });

  it("own the ports Quayside keeps on their infra container", () => {
    const endpoint = (target: Endpoint["target"]): Endpoint => ({ id: "x", address: "localhost:8085", hostIp: null, hostPort: 8085, protocol: "tcp", reach: "everywhere", phase: "live", target, engine: "podman", check: "127.0.0.1:8085" });
    expect(podOfEndpoint(endpoint({ kind: "container", id: infra.id, name: infra.name, image: "pause", port: 8080 }), [ledger])?.name).toBe("ledger");
    expect(podOfEndpoint(endpoint({ kind: "container", id: api.id, name: api.name, image: "nginx", port: 8080 }), [ledger])).toBeUndefined();
  });
});

describe("names and secrets", () => {
  it("checks a name the way Podman does", () => {
    expect(nameProblem("", "pod")).toBe("Enter a name for the pod.");
    expect(nameProblem("-web", "secret")).toMatch(/^Start with a letter or number/);
    expect(nameProblem("ledger", "pod", ["ledger"])).toBe("A pod named ledger already exists.");
    expect(nameProblem("x".repeat(129), "container")).toBe("Use 128 characters or fewer.");
    expect(nameProblem("web.v2_blue", "container")).toBeNull();
  });

  it("asks a variable's name when the secret's own can't be one", () => {
    const names = ["db-password", "api_token"];
    expect(secretMountProblem({ name: "", env: false, target: null }, names)).toBe("Choose a secret.");
    expect(secretMountProblem({ name: "nope", env: false, target: null }, names)).toMatch(/^There's no secret named nope\./);
    expect(secretMountProblem({ name: "nope", env: false, target: null }, undefined)).toBeNull();
    expect(secretMountProblem({ name: "db-password", env: true, target: null }, names)).toBe("db-password can't be a variable's name. Enter one, like DB_PASSWORD.");
    expect(secretMountProblem({ name: "db-password", env: true, target: "DB_PASSWORD" }, names)).toBeNull();
    expect(secretMountProblem({ name: "api_token", env: true, target: null }, names)).toBeNull();
    expect(secretMountProblem({ name: "db-password", env: true, target: "2FA" }, names)).toMatch(/^Use letters, numbers and _/);
    expect(secretMountProblem({ name: "db-password", env: false, target: "../etc/shadow" }, names)).toBe("Use a path without ..");
  });

  it("goes with a container that's edited: its pod, and its file secrets, without the pod's ports", () => {
    const inspect = {
      Name: "/ledger-api",
      Pod: "f".repeat(64),
      Config: { Image: "ghcr.io/contoso/ledger-api:1.4", Env: [], Secrets: [{ Name: "ledger-db-password", ID: "abc" }] },
      HostConfig: { NetworkMode: "container:7f3a9c1e2b4d", RestartPolicy: { Name: "no" } },
    };
    const spec = specFromContainer(inspect, {}, infra.ports);
    expect(spec.pod).toBe("f".repeat(64));
    expect(spec.secrets).toEqual([{ name: "ledger-db-password", env: false, target: null }]);
    expect(spec.ports).toEqual([]);
    expect(spec.network).toBeNull();
    const docker = specFromContainer({ Name: "/web", Config: { Image: "nginx" }, HostConfig: { NetworkMode: "bridge" } }, {}, infra.ports);
    expect([docker.pod, docker.secrets, docker.ports.length]).toEqual([undefined, undefined, 1]);
  });
});

describe("what Podman can do here", () => {
  const info = (kind: EngineInfo["kind"], capabilities: EngineInfo["capabilities"]): EngineInfo => ({ kind, displayName: kind === "podman" ? "Podman" : "Docker Engine", state: { kind: "ready", version: "1" }, executable: null, capabilities });

  it("says why in a few words in a menu, from the engine's reason", () => {
    const podman = info("podman", [{ feature: "containers.checkpoint", support: "unsupported", reason: "Rootless Podman can't checkpoint containers: CRIU needs root." }]);
    const support = podmanSupport(podman, "checkpoint");
    expect(support).toEqual({ ok: false, reason: "Rootless Podman can't checkpoint containers: CRIU needs root." });
    expect(shortReason(podman, "Rootless Podman can't checkpoint containers: CRIU needs root.")).toBe("Needs rootful Podman");
    expect(shortReason(podman, "Checkpoint and restore need CRIU, which isn't installed. Install the criu package, then check again.")).toBe("Needs CRIU");
    expect(shortReason(podman, "Checkpoint and restore need rootful Podman on Linux with CRIU. A Podman machine doesn't include CRIU, so Quayside can't checkpoint containers here.")).toBe(
      "Linux only",
    );
    expect(shortReason(podman, "systemd isn't running in the Podman machine x, so nothing there can run Quadlet units.")).toBe("Needs systemd");
    expect(
      shortReason(podman, "Podman runs as root here, and Quayside writes rootful Quadlet units only when it runs as root too. Use rootless Podman, or write the unit in /etc/containers/systemd yourself."),
    ).toBe("Needs Quayside as root");
    expect(
      shortReason(podman, "Quayside writes systemd units only for Podman on this computer or in its machine. On build-01, put the unit in ~/.config/containers/systemd yourself."),
    ).toBe("Not on a remote engine");
    expect(shortReason(podman, "Quayside checkpoints containers only with Podman on this computer. On build-01, run podman container checkpoint yourself.")).toBe("Not on a remote engine");
    expect(shortReason(info("docker", []), "anything")).toBe("Not on Docker Engine");
    expect(podmanSupport(info("docker", []), "pods").ok).toBe(false);
  });

  it("names where units live and when they start", () => {
    expect(quadletWhere({ host: { kind: "machine", name: "podman-machine-default", system: true }, dir: "/etc/containers/systemd" })).toBe(
      "System units in the Podman machine podman-machine-default, in /etc/containers/systemd",
    );
    expect(quadletWhere({ host: { kind: "local", system: false }, dir: "/home/dev/.config/containers/systemd" })).toBe("Your user's units, in /home/dev/.config/containers/systemd");
    expect([startsWhen({ host: { kind: "local", system: false } }), startsWhen({ host: { kind: "local", system: true } }), startsWhen({ host: { kind: "machine", name: "m", system: true } })]).toEqual([
      "at login",
      "at boot",
      "when the machine starts",
    ]);
  });

  it("reads a unit's state, a file systemd couldn't load first", () => {
    const state = { load: "loaded", active: "active", sub: "running", result: "success", since: "Mon 2026-12-28 09:12:44 UTC" };
    expect([unitLamp(state).label, unitDetail(state)]).toEqual(["Active", "Since Mon 2026-12-28 09:12:44 UTC"]);
    expect([unitLamp({ ...state, active: "failed", result: "exit-code" }).tone, unitDetail({ ...state, active: "failed", result: "exit-code" })]).toEqual(["danger", "Last run ended with exit-code"]);
    expect([unitLamp({ ...state, load: "not-found", active: "inactive" }).label, unitDetail({ ...state, load: "not-found" })]).toEqual([
      "Not loaded",
      "Quadlet made no service from it: the file has a mistake",
    ]);
  });
});

describe("Podman's events", () => {
  it("refresh the pods when a container or a pod changes, and the secrets when one does", () => {
    expect(staleKeys("container", "start")).toContain("pods");
    expect(staleKeys("pod", "create")).toEqual(["pods", "containers"]);
    expect(staleKeys("secret", "remove")).toEqual(["secrets"]);
  });
});

describe("a port Podman's forwarder answers for", () => {
  it("says nothing listens inside when the container's tables say so", () => {
    const e: Endpoint = { id: "podman:7f3a:3001/tcp", address: "localhost:3001", hostIp: null, hostPort: 3001, protocol: "tcp", reach: "everywhere", phase: "live", target: { kind: "container", id: infra.id, name: infra.name, image: "pause", port: 3000 }, engine: "podman", check: "127.0.0.1:3001" };
    const quiet: Probe = { check: "127.0.0.1:3001", answer: { kind: "tcp", banner: null, slow: true }, ms: 1000, checkedMs: 1 };
    expect(statusOf(e, quiet).lamp.label).toBe("TCP open");
    const inside = statusOf(e, quiet, true);
    expect([inside.lamp.label, inside.lamp.tone, inside.detail]).toEqual(["No reply", "warn", "Nothing listens inside the container"]);
    const http: Probe = { ...quiet, answer: { kind: "http", status: 200, title: "Grafana", contentType: "text/html", landed: null, redirect: null } };
    expect(statusOf(e, http, true).lamp.label).toBe("HTTP 200");
  });
});
