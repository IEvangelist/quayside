import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Container, PortBinding } from "../lib/api";
import {
  BROWSER_PORTS_KEY,
  browserUrl,
  candidatesAfter,
  checkPort,
  chosenWebPort,
  containersSignature,
  freeingSteps,
  holdersOf,
  loopbackCheck,
  parsePort,
  probesKey,
  probeTargets,
  rangeText,
  reloadBrowserPorts,
  rememberBrowserPort,
  savedBrowserPorts,
  urlOf,
  type Endpoint,
  type Owner,
  type Reserved,
} from "../lib/endpoints";

const store = new Map<string, string>();
vi.stubGlobal("localStorage", { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v), removeItem: (k: string) => void store.delete(k), clear: () => store.clear() });

beforeEach(() => {
  store.clear();
  reloadBrowserPorts();
});

const port = (hostPort: number | null, containerPort: number, hostIp: string | null = "0.0.0.0", protocol = "tcp"): PortBinding => ({ hostIp, hostPort, containerPort, protocol });

const endpoint = (hostPort: number, more: Partial<Endpoint> = {}): Endpoint => ({
  id: `wslc:abc:${hostPort}/tcp`,
  address: `localhost:${hostPort}`,
  hostIp: "0.0.0.0",
  hostPort,
  protocol: "tcp",
  reach: "everywhere",
  phase: "live",
  target: { kind: "container", id: "abc", name: "web", image: "nginx", port: 80 },
  engine: "wslc",
  check: `127.0.0.1:${hostPort}`,
  ...more,
});

const owner = (port: number, process: string, pid: number, more: Partial<Owner> = {}): Owner => ({ port, protocol: "tcp", address: "127.0.0.1", pid, process, role: null, ...more });

const reserved = (ranges: Reserved["ranges"], dynamic = 49152): Reserved => ({ supported: true, ranges, dynamic: { start: dynamic, count: 16384 }, readMs: 0, problem: null });

describe("endpoints", () => {
  it("asks the loopback address that reaches the same listener", () => {
    expect(loopbackCheck(null, 8080)).toBe("127.0.0.1:8080");
    expect(loopbackCheck("0.0.0.0", 8080)).toBe("127.0.0.1:8080");
    expect(loopbackCheck("::", 8080)).toBe("[::1]:8080");
    expect(loopbackCheck("[::1]", 3000)).toBe("[::1]:3000");
    expect(loopbackCheck("127.0.0.2", 53)).toBe("127.0.0.2:53");
    expect(loopbackCheck("192.168.1.20", 8080)).toBeNull();
  });

  it("opens HTTPS when that's what a port speaks", () => {
    expect(urlOf(endpoint(8443), { kind: "https", status: 200, title: null, trusted: true, redirect: null })).toBe("https://localhost:8443/");
    expect(urlOf(endpoint(8080), { kind: "tcp", banner: null, slow: false })).toBe("http://localhost:8080/");
    expect(urlOf(endpoint(8080))).toBe("http://localhost:8080/");
  });

  it("changes the list's key only when what the list shows changes", () => {
    const c: Container = { id: "abc", name: "web", image: "nginx", command: null, state: "running", health: null, status: "Up 1 minute", createdAt: 1, ports: [port(8080, 80)], composeProject: null, composeService: null, networks: [] };
    const same = { ...c, status: "Up 2 minutes", health: "healthy" as const };
    expect(containersSignature([c])).toBe(containersSignature([same]));
    expect(containersSignature([c])).not.toBe(containersSignature([{ ...c, state: "exited" }]));
    expect(containersSignature([c])).not.toBe(containersSignature([{ ...c, ports: [port(8081, 80)] }]));
  });

  it("asks a port again when another container takes it over", () => {
    const shop = [endpoint(8080, { id: "docker:5f0c7a1d2e3b:8080/tcp" }), endpoint(5432, { id: "docker:5f0c7a1d2e3b:5432/tcp", check: null })];
    const before = probeTargets(shop);
    expect(before).toEqual({ checks: ["127.0.0.1:8080"], owners: ["docker:5f0c7a1d2e3b:8080/tcp"] });
    const after = probeTargets([endpoint(8080, { id: "docker:9a8b7c6d5e4f:8080/tcp" })]);
    expect(after.checks).toEqual(before.checks);
    expect(probesKey(after.checks, after.owners)).not.toEqual(probesKey(before.checks, before.owners));
    // Two endpoints on one address, as while a container takes it over: one check, owned by both.
    const both = probeTargets([endpoint(8080, { id: "podman:b:8080/tcp" }), endpoint(8080, { id: "podman:a:8080/tcp" }), endpoint(3000)]);
    expect(both).toEqual({ checks: ["127.0.0.1:3000", "127.0.0.1:8080"], owners: ["wslc:abc:3000/tcp", "podman:a:8080/tcp podman:b:8080/tcp"] });
  });

  it("names a program that listens beside the engine's relay, and nothing else", () => {
    const e = endpoint(3000);
    // WSL Containers forwards from dllhost.exe; on its own, any program might be a relay Quayside doesn't know.
    expect(holdersOf(e, [owner(3000, "dllhost.exe", 31108)]).others).toEqual([]);
    expect(holdersOf(e, [owner(3000, "node.exe", 4812)])).toMatchObject({ others: [], shown: { process: "node.exe" } });
    const shared = holdersOf(e, [owner(3000, "dllhost.exe", 31108), owner(3000, "dllhost.exe", 31108, { address: "::1" }), owner(3000, "node.exe", 4812)]);
    expect(shared.relays.map((o) => o.process)).toEqual(["dllhost.exe"]);
    expect(shared.others.map((o) => o.process)).toEqual(["node.exe"]);
    expect(shared.shown?.process).toBe("dllhost.exe");
    const docker = { ...e, engine: "docker" as const };
    expect(holdersOf(docker, [owner(3000, "dllhost.exe", 31108)]).relays, "dllhost.exe only forwards for WSL Containers").toEqual([]);
    expect(holdersOf(docker, [owner(3000, "com.docker.backend.exe", 1, { role: "engine" }), owner(3000, "System", 4, { role: "system" })]).others).toEqual([]);
    expect(holdersOf(e, [owner(3001, "node.exe", 1)]).all).toEqual([]);
  });

  it("checks a port: free, published, held by a program, or reserved by Windows", () => {
    const ranges = reserved([
      { start: 4980, end: 5079, administered: false, ipv4: true, ipv6: true },
      { start: 50000, end: 50059, administered: true, ipv4: true, ipv6: true },
    ]);
    const published = [endpoint(8080)];
    const owners = [owner(5432, "postgres.exe", 4120, { address: "0.0.0.0" }), owner(5433, "postgres.exe", 4120)];
    const check = (p: number) => checkPort(p, published, owners, ranges, candidatesAfter(p, 32, ranges.ranges));
    expect(check(6000)).toEqual({ port: 6000, verdict: { kind: "free" }, administered: null, next: null });
    expect(check(5000)).toMatchObject({ verdict: { kind: "reserved", range: { start: 4980, end: 5079 } }, next: 5080 });
    expect(candidatesAfter(4990, 3, ranges.ranges)).toEqual([5080, 5081, 5082]);
    expect(check(5432)).toMatchObject({ verdict: { kind: "inUse", owners: [{ process: "postgres.exe" }] }, next: 5434 });
    expect(check(8080)).toMatchObject({ verdict: { kind: "published" }, next: 8081 });
    expect(check(50051)).toMatchObject({ verdict: { kind: "free" }, administered: { start: 50000 } });
    expect(checkPort(65535, [], [owner(65535, "x", 1)], undefined, candidatesAfter(65535)).next).toBeNull();
  });

  it("shows the commands that free a range, with moving the dynamic range back when Windows moved it", () => {
    const usual = freeingSteps(5000, reserved([]));
    expect(usual.map((s) => s.title)).toEqual(["Free the ranges now", "Keep one port for good"]);
    expect(usual[0].commands).toBe("net stop winnat\nnet start winnat");
    expect(usual[1].commands).toContain("netsh int ipv4 add excludedportrange protocol=tcp startport=5000 numberofports=1");
    const moved = freeingSteps(null, reserved([], 1025));
    expect(moved.map((s) => s.title)).toContain("Move the dynamic range back");
    expect(moved.at(-1)!.detail).toContain("from 1025 up");
    expect(moved.at(-1)!.commands).toContain("netsh int ipv4 set dynamic tcp start=49152 num=16384");
    // With no port asked about, the example is 8080, not one inside a range an administrator holds, like 50000 to 50059 on the test PC.
    expect(moved[1].commands).toContain("startport=8080 ");
    expect(moved[1].detail).toContain("here 8080");
  });

  it("reads ports and ranges as people write them", () => {
    expect([parsePort(" 8080 "), parsePort("0"), parsePort("65536"), parsePort("80.5"), parsePort("")]).toEqual([8080, null, null, null, null]);
    expect(rangeText({ start: 2869, end: 2869 })).toBe("2869");
    expect(rangeText({ start: 4980, end: 5079 })).toBe("4980 to 5079");
  });
});

describe("Open in Browser's port", () => {
  const ports = [port(18888, 18888), port(4317, 18889), port(null, 18890), port(9000, 9000, "0.0.0.0", "udp")];

  it("opens a container's only web port, and asks when there are several", () => {
    expect(chosenWebPort("web", [port(8080, 80), port(8080, 80, "::")], {})).toMatchObject({ chosen: { url: "http://localhost:8080" }, remembered: false });
    const several = chosenWebPort("aspire-dashboard", ports, {});
    expect(several.choices.map((w) => w.address)).toEqual(["localhost:18888", "localhost:4317"]);
    expect(several.chosen).toBeNull();
    expect(browserUrl("aspire-dashboard", ports, {})).toBe("http://localhost:18888");
  });

  it("remembers the port picked for a container, by name, and forgets it on request", () => {
    rememberBrowserPort("aspire-dashboard", 18889);
    expect(JSON.parse(store.get(BROWSER_PORTS_KEY)!)).toEqual({ "aspire-dashboard": 18889 });
    reloadBrowserPorts();
    expect(savedBrowserPorts()).toEqual({ "aspire-dashboard": 18889 });
    expect(chosenWebPort("aspire-dashboard", ports, savedBrowserPorts())).toMatchObject({ chosen: { address: "localhost:4317" }, remembered: true });
    expect(browserUrl("aspire-dashboard", ports, savedBrowserPorts())).toBe("http://localhost:4317");
    rememberBrowserPort("aspire-dashboard", null);
    expect(savedBrowserPorts()).toEqual({});
  });

  it("keeps the newest 500 and ignores what isn't a port", () => {
    store.set(BROWSER_PORTS_KEY, JSON.stringify({ web: "80" }));
    expect(savedBrowserPorts()).toEqual({});
    reloadBrowserPorts();
    for (let i = 0; i < 505; i++) rememberBrowserPort(`c${i}`, 80);
    const kept = Object.keys(savedBrowserPorts());
    expect(kept).toHaveLength(500);
    expect(kept[0]).toBe("c5");
  });
});
