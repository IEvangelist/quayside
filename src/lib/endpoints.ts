import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { useEffect, useMemo, useState, useSyncExternalStore } from "react";
import { call, type Container, type EngineKind, type PortBinding } from "./api";
import { useActiveKind } from "./engine";
import { t } from "./i18n";
import { useContainers } from "./queries";
import { forwardedPort, portHost, portsAreRemote } from "./remoteEngines";
import type { RemoteSide } from "./remotePorts";
import { isRecord, readJson, writeJson } from "./storage";

/**
 * Every port published to this computer (src-tauri/src/endpoints): containers' published ports,
 * app services and sandboxes on the active engine, and Quayside's Kubernetes port-forwards. The
 * Ports page builds its list from the shared container query, so opening or refreshing it costs
 * no engine call of its own; it asks what answers at each port once a minute while it's open.
 */

export type Protocol = "tcp" | "udp";
/** Who can connect: every interface, this computer only, or one other address of this computer. */
export type Reach = "everywhere" | "thisComputer" | "address";
export type Phase = "live" | "paused" | "restarting" | "starting";

/** What's behind a port. A kind this version doesn't know shows by its address alone. */
export type Target =
  | { kind: "container"; id: string; name: string; image: string; port: number }
  | { kind: "service"; app: string; service: string; containerId: string; container: string; image: string; port: number }
  | { kind: "sandbox"; id: string; name: string; containerId: string; port: number }
  | { kind: "forward"; id: string; context: string; namespace: string; resource: string; port: number }
  /** Quayside's own listener for local domains; `port` is the listener's. */
  | { kind: "domains"; names: number; https: boolean; port: number };

export interface Endpoint {
  id: string;
  /** Where a program on this computer reaches it: `localhost:8080`, `[::1]:3000`, `192.168.1.20:8080`. */
  address: string;
  hostIp: string | null;
  hostPort: number;
  protocol: Protocol;
  reach: Reach;
  phase: Phase;
  target: Target;
  /** None for a port-forward, which kubectl runs. */
  engine: EngineKind | null;
  /** The loopback address Quayside asks (`127.0.0.1:8080`), or null when it doesn't: UDP, one other address, or nothing can answer now. */
  check: string | null;
  /** A remote engine's port: where it is on that host, and its forward to this computer, if any. */
  remote?: RemoteSide;
}

export type Answer =
  | { kind: "http"; status: number; title: string | null; contentType: string | null; landed: string | null; redirect: string | null }
  | { kind: "https"; status: number | null; title: string | null; trusted: boolean; redirect: string | null }
  | { kind: "tcp"; banner: string | null; slow: boolean }
  | { kind: "noReply" }
  | { kind: "closed" };

export interface Probe {
  check: string;
  answer: Answer;
  ms: number;
  checkedMs: number;
}

export type OwnerRole = "engine" | "kubectl" | "system";

/** A program listening on a host port. */
export interface Owner {
  port: number;
  protocol: Protocol;
  address: string;
  pid: number | null;
  process: string | null;
  role: OwnerRole | null;
}

export interface ReservedRange {
  start: number;
  end: number;
  /** An administrator's range (`*` in netsh's list): a program can still listen there. */
  administered: boolean;
  ipv4: boolean;
  ipv6: boolean;
}

export interface Reserved {
  /** Only Windows reserves ports this way. */
  supported: boolean;
  ranges: ReservedRange[];
  dynamic: { start: number; count: number } | null;
  readMs: number;
  problem: string | null;
}

export const endpointsApi = {
  /** The containers go along, so the backend needn't list them again through the engine. */
  list: (engine: EngineKind, containers: Container[]) => call<Endpoint[]>("endpoints_list", { engine, containers }),
  /** `owners` says who holds each address, in the same order, so an answer isn't reused for another container that took the port over. */
  probe: (checks: string[], fresh: boolean, owners?: string[]) => call<Probe[]>("endpoints_probe", { checks, fresh, owners }),
  owners: (ports: number[]) => call<Owner[]>("host_port_owners", { ports }),
  reserved: (refresh = false) => call<Reserved>("excluded_port_ranges", { refresh }),
};

/** How often the Ports page asks what answers, and who holds each port, while it's open and showing. */
export const CHECK_EVERY = 60_000;
/** Windows' reserved ranges are read once in five minutes. */
export const RESERVED_FOR = 5 * 60_000;
/** Windows' default first dynamic port; a range that starts lower lets Windows NAT reserve common ports. */
export const DYNAMIC_DEFAULT = 49152;
/** The most addresses one probe asks about, as the backend allows. */
export const MAX_CHECKS = 64;

/** A short, stable fingerprint of what the endpoint list depends on, so a refresh that changed nothing reuses it. */
export function containersSignature(containers: Container[]): string {
  let hash = 2166136261;
  for (const c of containers) {
    const ports = c.ports.map((p) => `${p.hostIp ?? ""}:${p.hostPort ?? ""}:${p.containerPort}/${p.protocol}`).join(",");
    const text = `${c.id}|${c.name}|${c.state}|${c.composeProject ?? ""}|${c.composeService ?? ""}|${ports};`;
    for (let i = 0; i < text.length; i++) {
      hash ^= text.charCodeAt(i);
      hash = Math.imul(hash, 16777619);
    }
  }
  return `${containers.length}-${(hash >>> 0).toString(36)}`;
}

/** The endpoints, built from the shared container list (and kept while a new list is read). */
export function useEndpoints() {
  const engine = useActiveKind();
  const containers = useContainers();
  const list = containers.data;
  // When the engine doesn't answer, port-forwards still list.
  const signature = useMemo(() => (list ? containersSignature(list) : containers.isError ? "unavailable" : null), [list, containers.isError]);
  const query = useQuery({
    queryKey: [engine, "endpoints", signature],
    queryFn: () => endpointsApi.list(engine, list ?? []),
    enabled: signature !== null,
    placeholderData: keepPreviousData,
    // Port-forwards start and stop on other pages; reading again costs nothing on the engine.
    refetchInterval: CHECK_EVERY,
  });
  return { endpoints: query.data, isPending: containers.isPending || (signature !== null && query.isPending), containers, error: query.error };
}

/**
 * The addresses to ask about, with who holds each: the ids of the endpoints there, sorted and
 * joined, as the backend keeps an answer. When another container takes a port over, its owner
 * changes, so the port is asked again rather than showing the last app's answer.
 */
export function probeTargets(endpoints: Endpoint[] | undefined): { checks: string[]; owners: string[] } {
  const held = new Map<string, string[]>();
  for (const e of endpoints ?? []) if (e.check) held.set(e.check, [...(held.get(e.check) ?? []), e.id]);
  const checks = [...held.keys()].sort().slice(0, MAX_CHECKS);
  return { checks, owners: checks.map((c) => (held.get(c) ?? []).sort().join(" ")) };
}

/** Where the answers for these addresses and owners are kept. */
export const probesKey = (checks: string[], owners: string[]) => ["endpoint-probes", checks, owners];

/** What answers at each endpoint, asked once a minute while the window shows. Answers from the last minute are reused. */
export function useProbes(endpoints: Endpoint[] | undefined) {
  const { checks, owners } = useMemo(() => probeTargets(endpoints), [endpoints]);
  const query = useQuery({
    queryKey: probesKey(checks, owners),
    queryFn: () => endpointsApi.probe(checks, false, owners),
    enabled: checks.length > 0,
    placeholderData: keepPreviousData,
    refetchInterval: CHECK_EVERY,
    staleTime: CHECK_EVERY - 5_000,
  });
  const byCheck = useMemo(() => new Map((query.data ?? []).map((p) => [p.check, p])), [query.data]);
  return { ...query, checks, owners, byCheck };
}

/** The programs listening on each of `ports`. */
export function useOwners(ports: number[], enabled = true) {
  const key = useMemo(() => [...new Set(ports)].sort((a, b) => a - b).slice(0, 256), [ports]);
  return useQuery({
    queryKey: ["port-owners", key],
    queryFn: () => endpointsApi.owners(key),
    enabled: enabled && key.length > 0,
    placeholderData: keepPreviousData,
    refetchInterval: CHECK_EVERY,
    staleTime: 10_000,
  });
}

/** Windows' reserved port ranges, kept for five minutes. Elsewhere `supported` is false. */
export function useReserved(enabled = true) {
  return useQuery({ queryKey: ["reserved-ports"], queryFn: () => endpointsApi.reserved(false), enabled, staleTime: RESERVED_FOR });
}

// ───────────── Words and links ─────────────

/** The URL a browser opens for an endpoint: HTTPS when that's what it speaks. */
export function urlOf(e: Pick<Endpoint, "address">, answer?: Answer | null): string {
  return `${answer?.kind === "https" ? "https" : "http"}://${e.address}/`;
}

/** The loopback address that reaches a port published on `hostIp`, as the backend asks it; null for one other address. */
export function loopbackCheck(hostIp: string | null, port: number): string | null {
  const ip = (hostIp ?? "").trim().replace(/^\[|\]$/g, "");
  if (ip === "" || ip === "0.0.0.0" || ip === "*") return `127.0.0.1:${port}`;
  if (ip === "::" || ip === "::1") return `[::1]:${port}`;
  if (/^127\.\d+\.\d+\.\d+$/.test(ip)) return `${ip}:${port}`;
  return null;
}

/** Whether a program is the forwarder for this endpoint: the engine's relay or kubectl. WSL Containers' relay runs in a COM surrogate, dllhost.exe. */
export function isRelay(owner: Owner, endpoint: Pick<Endpoint, "engine" | "target">): boolean {
  if (owner.role === "engine") return true;
  if (owner.role === "kubectl") return endpoint.target.kind === "forward";
  return endpoint.engine === "wslc" && /^dllhost\.exe$/i.test(owner.process ?? "");
}

/** The programs on an endpoint's port: its forwarder, and any other program listening there too (which the browser may reach instead). */
export function holdersOf(endpoint: Endpoint, owners: Owner[] | undefined) {
  const on = (owners ?? []).filter((o) => o.port === endpoint.hostPort && o.protocol === endpoint.protocol);
  const relays = on.filter((o) => isRelay(o, endpoint));
  const relayPids = new Set(relays.map((o) => o.pid));
  // Only a program beside a forwarder Quayside recognizes counts as a clash; alone, it may be a forwarder it doesn't know.
  const others = relays.length > 0 ? on.filter((o) => !isRelay(o, endpoint) && !relayPids.has(o.pid) && o.role !== "system") : [];
  const unique = (list: Owner[]) => list.filter((o, i) => list.findIndex((p) => p.pid === o.pid && p.process === o.process) === i);
  return { all: on, relays: unique(relays), others: unique(others), shown: unique(relays.length ? relays : on)[0] ?? null };
}

/** A program as people say it: `node.exe (PID 4812)`. */
export function programName(o: Pick<Owner, "process" | "pid">): string {
  const name = o.process ?? t("endpoints.program.unnamed", "A program Quayside can't name");
  return o.pid != null ? t("endpoints.program.withPid", "{{name}} (PID {{pid}})", { name, pid: String(o.pid) }) : name;
}

/** The range Windows NAT reserved that keeps programs off `port`. An administrator's range doesn't. */
export function blockingRange(ranges: ReservedRange[] | undefined, port: number): ReservedRange | null {
  return (ranges ?? []).find((r) => !r.administered && r.start <= port && port <= r.end) ?? null;
}

export function anyRange(ranges: ReservedRange[] | undefined, port: number): ReservedRange | null {
  return (ranges ?? []).find((r) => r.start <= port && port <= r.end) ?? null;
}

/** `50000 to 50059`, or one port. */
export function rangeText(r: Pick<ReservedRange, "start" | "end">): string {
  return r.start === r.end ? String(r.start) : t("endpoints.range.span", "{{start}} to {{end}}", { start: String(r.start), end: String(r.end) });
}

/** Whether Windows' dynamic port range starts below its default, which lets Windows NAT reserve common ports. */
export function dynamicMoved(reserved: Reserved | undefined): boolean {
  return !!reserved?.dynamic && reserved.dynamic.start < DYNAMIC_DEFAULT;
}

/** The ways to free Windows' reserved ports, each with its commands. Quayside shows them and never runs them. */
export function freeingSteps(port: number | null, reserved: Reserved | undefined): { title: string; detail: string; commands: string }[] {
  const keep = port ?? 8080;
  const steps = [
    {
      title: t("endpoints.freeing.restartNat", "Free the ranges now"),
      detail: t("endpoints.freeing.restartNatDetail", "Restarting Windows NAT releases the blocks it reserved. Containers and WSL lose their network while it's stopped, and now and then only get it back after Windows restarts."),
      // i18n-ignore: commands people type
      commands: "net stop winnat\nnet start winnat",
    },
    {
      title: t("endpoints.freeing.keepPort", "Keep one port for good"),
      detail:
        port == null
          ? t("endpoints.freeing.keepPortExample", "Reserve the port you use, here 8080, while Windows NAT is stopped. It then shows here as reserved by an administrator: Windows NAT leaves it alone, and your program can still listen on it.")
          : t("endpoints.freeing.keepPortDetail", "Reserve the port yourself while Windows NAT is stopped. It then shows here as reserved by an administrator: Windows NAT leaves it alone, and your program can still listen on it."),
      commands: `net stop winnat\nnetsh int ipv4 add excludedportrange protocol=tcp startport=${keep} numberofports=1\nnetsh int ipv6 add excludedportrange protocol=tcp startport=${keep} numberofports=1\nnet start winnat`,
    },
  ];
  if (dynamicMoved(reserved)) {
    steps.push({
      title: t("endpoints.freeing.dynamicRange", "Move the dynamic range back"),
      detail: t("endpoints.freeing.dynamicRangeDetail", "Windows lends ports from {{start}} up here, so its reserved blocks can land on ports like 3000, 5000 and 8080. Its default starts at {{default}}. Restart Windows after changing it.", { start: String(reserved!.dynamic!.start), default: String(DYNAMIC_DEFAULT) }),
      commands: `netsh int ipv4 set dynamic tcp start=${DYNAMIC_DEFAULT} num=16384\nnetsh int ipv6 set dynamic tcp start=${DYNAMIC_DEFAULT} num=16384`,
    });
  }
  return steps;
}

// ───────────── Checking one port ─────────────

export type PortVerdict =
  | { kind: "free" }
  | { kind: "reserved"; range: ReservedRange }
  | { kind: "published"; endpoints: Endpoint[] }
  | { kind: "inUse"; owners: Owner[] };

export interface PortCheck {
  port: number;
  verdict: PortVerdict;
  /** An administrator's range around it, which doesn't stop a program listening. */
  administered: ReservedRange | null;
  /** The next port after it that's free, when one is near. */
  next: number | null;
}

/** Everything about one host port, from what Quayside already read: who publishes it, who listens on it, and Windows' reserved ranges. */
export function checkPort(port: number, endpoints: Endpoint[], owners: Owner[], reserved: Reserved | undefined, candidates: number[] = []): PortCheck {
  const ranges = reserved?.ranges;
  const published = endpoints.filter((e) => e.hostPort === port && e.protocol === "tcp");
  const listening = owners.filter((o) => o.port === port && o.protocol === "tcp");
  const range = blockingRange(ranges, port);
  const busy = (p: number) => endpoints.some((e) => e.hostPort === p && e.protocol === "tcp") || owners.some((o) => o.port === p && o.protocol === "tcp") || !!blockingRange(ranges, p);
  const verdict: PortVerdict = range
    ? { kind: "reserved", range }
    : published.length
      ? { kind: "published", endpoints: published }
      : listening.length
        ? { kind: "inUse", owners: listening.filter((o, i) => listening.findIndex((p) => p.pid === o.pid) === i) }
        : { kind: "free" };
  const administered = (ranges ?? []).find((r) => r.administered && r.start <= port && port <= r.end) ?? null;
  const next = verdict.kind === "free" ? null : (candidates.find((p) => p > port && p <= 65535 && !busy(p)) ?? null);
  return { port, verdict, administered, next };
}

/** The ports after `port` worth asking about for a free one, skipping ranges Windows NAT reserved. */
export function candidatesAfter(port: number, count = 32, ranges?: ReservedRange[]): number[] {
  const out: number[] = [];
  for (let p = port + 1; p <= 65535 && out.length < count; p++) {
    const range = blockingRange(ranges, p);
    if (range) p = range.end;
    else out.push(p);
  }
  return out;
}

/** A port number typed by a person, or null. */
export function parsePort(text: string): number | null {
  const n = Number(text.trim());
  return text.trim() !== "" && Number.isInteger(n) && n >= 1 && n <= 65535 ? n : null;
}

/** `value` once it has stayed the same for `ms`, so typing asks once rather than at every key. */
export function useSettled<T>(value: T, ms: number): T {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const timer = window.setTimeout(() => setSettled(value), ms);
    return () => window.clearTimeout(timer);
  }, [value, ms]);
  return settled;
}

// ───────────── Open in Browser's port, per container ─────────────

/** Which container port Open in Browser opens, by container name: names survive recreation, Compose's included. */
export const BROWSER_PORTS_KEY = "quayside.browserPorts";
const MAX_REMEMBERED = 500;

const validPorts = (value: unknown) => isRecord(value) && Object.values(value).every((p) => Number.isInteger(p) && (p as number) >= 1 && (p as number) <= 65535);
let remembered: Record<string, number> | null = null;
const listeners = new Set<() => void>();

export function savedBrowserPorts(): Record<string, number> {
  return (remembered ??= readJson<Record<string, number>>(BROWSER_PORTS_KEY, {}, validPorts));
}

/** Reads the remembered ports from storage again (tests, and another window's change). */
export function reloadBrowserPorts() {
  remembered = null;
}

/** Remembers the container port Open in Browser opens for `container`, or forgets it. */
export function rememberBrowserPort(container: string, port: number | null) {
  const next = { ...savedBrowserPorts() };
  delete next[container];
  if (port != null) next[container] = port;
  const names = Object.keys(next);
  for (const old of names.slice(0, Math.max(0, names.length - MAX_REMEMBERED))) delete next[old];
  remembered = next;
  writeJson(BROWSER_PORTS_KEY, next);
  listeners.forEach((l) => l());
}

export function useBrowserPorts(): Record<string, number> {
  return useSyncExternalStore(
    (l) => (listeners.add(l), () => void listeners.delete(l)),
    savedBrowserPorts,
    savedBrowserPorts,
  );
}

export interface WebPort {
  containerPort: number;
  hostPort: number;
  url: string;
  /** `localhost:8080`, as the Ports page shows it. */
  address: string;
  check: string | null;
}

function hostOf(hostIp: string | null): string {
  if (portsAreRemote()) return portHost(hostIp) ?? (hostIp ?? "");
  const ip = (hostIp ?? "").replace(/^\[|\]$/g, "");
  if (!ip || ip === "0.0.0.0" || ip === "::" || ip === "*" || /^127\./.test(ip)) return "localhost";
  return ip.includes(":") ? `[${ip}]` : ip;
}

/** A container's published TCP ports a browser could open, one per container port. */
export function webPorts(ports: PortBinding[]): WebPort[] {
  const out: WebPort[] = [];
  const remote = portsAreRemote();
  for (const p of ports) {
    if (p.hostPort == null || p.protocol !== "tcp" || out.some((w) => w.containerPort === p.containerPort)) continue;
    // A remote engine's port forwarded here opens on this computer.
    const local = forwardedPort(p.hostIp, p.hostPort);
    if (local != null) {
      const address = `localhost:${local}`;
      out.push({ containerPort: p.containerPort, hostPort: local, url: `http://${address}`, address, check: `127.0.0.1:${local}` });
      continue;
    }
    // A port on a remote engine's loopback isn't reachable from here.
    if (remote && portHost(p.hostIp) == null) continue;
    const address = `${hostOf(p.hostIp)}:${p.hostPort}`;
    out.push({ containerPort: p.containerPort, hostPort: p.hostPort, url: `http://${address}`, address, check: remote ? null : loopbackCheck(p.hostIp, p.hostPort) });
  }
  return out;
}

/** The port Open in Browser opens for a container: the remembered one, else its only web port, else none until someone picks. */
export function chosenWebPort(name: string, ports: PortBinding[], saved: Record<string, number>): { choices: WebPort[]; chosen: WebPort | null; remembered: boolean } {
  const choices = webPorts(ports);
  const pick = choices.find((w) => w.containerPort === saved[name]);
  if (pick) return { choices, chosen: pick, remembered: true };
  return { choices, chosen: choices.length === 1 ? choices[0] : null, remembered: false };
}

/** The URL to open where there's no room to ask (a menu item): the remembered port's, else the first. */
export function browserUrl(name: string, ports: PortBinding[], saved: Record<string, number>): string | null {
  const { choices, chosen } = chosenWebPort(name, ports, saved);
  return (chosen ?? choices[0])?.url ?? null;
}
