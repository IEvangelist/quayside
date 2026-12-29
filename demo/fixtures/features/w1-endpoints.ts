/**
 * The Ports page (docs/specs/w1-endpoints.md): every published port with what answers at it, the
 * program holding it, Windows' reserved ranges, and Check a Port. The list is built from the
 * containers the window passes, as the backend does, plus the demo's Kubernetes port-forwards.
 */
import type { Container, EngineErrorPayload, EngineKind } from "../../../src/lib/api";
import type { Answer, Endpoint, Owner, Probe, Reach, Reserved, ReservedRange } from "../../../src/lib/endpoints";
import { kubeForwards, kubeForwardStart } from "../kube";
import type { Handler } from "../plumbing";
import { containerList, onLinux, onMac, scenario } from "../world";
// Quayside's own listeners join the list while local domains are on, as endpoints.rs adds them.
import { domainAnswer, domainEndpoints, domainOwners } from "./w3-local-domains";

const ID = "w1-endpoints";

export const scenarios = {
  [`${ID}-forward`]: "A Kubernetes port-forward runs beside the containers' published ports",
  [`${ID}-conflict`]: "node.exe also listens on shop-api-1's port, and nothing answers behind shop-web-1's",
  [`${ID}-reserved`]: "Windows NAT reserved blocks over common ports, with Windows' dynamic range moved down",
  [`${ID}-empty`]: "Nothing publishes a port",
  [`${ID}-error`]: "Quayside can't read which programs hold ports or Windows' reserved ranges",
};

const is = (name: string) => scenario === `${ID}-${name}`;

if (is("forward")) kubeForwardStart("kind-quayside", "shop", "service/web", 80);

/** The engine the window last listed ports for, so owners can name its relay. */
let engine: EngineKind = onMac ? "apple" : onLinux ? "docker" : "wslc";

function address(ip: string | null, port: number): [string, Reach, string | null] {
  const host = (ip ?? "").replace(/^\[|\]$/g, "");
  if (host === "" || host === "0.0.0.0" || host === "*") return [`localhost:${port}`, "everywhere", `127.0.0.1:${port}`];
  if (host === "::") return [`localhost:${port}`, "everywhere", `[::1]:${port}`];
  if (host.startsWith("127.")) return [`localhost:${port}`, "thisComputer", `${host}:${port}`];
  if (host === "::1") return [`[::1]:${port}`, "thisComputer", `[::1]:${port}`];
  return [host.includes(":") ? `[${host}]:${port}` : `${host}:${port}`, "address", null];
}

/** The backend's `endpoints::build`, over the containers the window sent. */
function build(kind: EngineKind, containers: Container[]): Endpoint[] {
  const out: Endpoint[] = [];
  if (!is("empty")) {
    for (const c of containers) {
      const phase = c.state === "running" ? "live" : c.state === "paused" ? "paused" : c.state === "restarting" ? "restarting" : null;
      if (!phase) continue;
      for (const p of c.ports) {
        if (p.hostPort == null || (p.protocol !== "tcp" && p.protocol !== "udp")) continue;
        const protocol = p.protocol;
        const id = `${kind}:${c.id.slice(0, 12)}:${p.hostPort}/${protocol}`;
        if (out.some((e) => e.id === id)) continue;
        const [addr, reach, check] = address(p.hostIp, p.hostPort);
        const target: Endpoint["target"] =
          c.composeProject && c.composeService
            ? { kind: "service", app: c.composeProject, service: c.composeService, containerId: c.id, container: c.name, image: c.image, port: p.containerPort }
            : { kind: "container", id: c.id, name: c.name, image: c.image, port: p.containerPort };
        out.push({ id, address: addr, hostIp: p.hostIp, hostPort: p.hostPort, protocol, reach, phase, target, engine: kind, check: protocol === "tcp" && phase === "live" ? check : null });
      }
    }
  }
  for (const f of kubeForwards()) {
    if (f.localPort == null) continue;
    out.push({
      id: `forward:${f.id}`,
      address: `localhost:${f.localPort}`,
      hostIp: "127.0.0.1",
      hostPort: f.localPort,
      protocol: "tcp",
      reach: "thisComputer",
      phase: f.state === "running" ? "live" : "starting",
      target: { kind: "forward", id: f.id, context: f.context, namespace: f.namespace, resource: f.target, port: f.remotePort },
      engine: null,
      check: f.state === "running" ? `127.0.0.1:${f.localPort}` : null,
    });
  }
  out.push(...domainEndpoints());
  return out.sort((a, b) => a.hostPort - b.hostPort || a.protocol.localeCompare(b.protocol));
}

const http = (status: number, title: string | null, more: Partial<Extract<Answer, { kind: "http" }>> = {}): Answer => ({ kind: "http", status, title, contentType: "text/html", landed: null, redirect: null, ...more });

function answerFor(check: string): Answer {
  const port = Number(check.slice(check.lastIndexOf(":") + 1));
  const ours = domainAnswer(port);
  if (ours) return ours;
  if (kubeForwards().some((f) => f.localPort === port)) return http(200, "Welcome to nginx!");
  switch (port) {
    case 8080:
      return is("conflict") ? { kind: "noReply" } : http(200, "Shop · Handmade ceramics");
    case 3000:
      return http(200, null, { contentType: "application/json" });
    case 18888:
      return http(200, "Aspire Dashboard", { landed: "/login?returnUrl=%2F" });
    case 4317:
      return { kind: "tcp", banner: null, slow: false };
    case 48080:
      return http(200, "Customer orders reconciliation service · operations console for the finance ledger exports and replays");
    case 48443:
      return { kind: "https", status: null, title: null, trusted: false, redirect: null };
    case 49090:
      return { kind: "tcp", banner: null, slow: true };
    // The Podman world's pods (w2-podman-extras): ledger's API, Prometheus, and Grafana's port,
    // which the pod's port forwarder answers for though Grafana has exited.
    case 8085:
      return http(200, null, { contentType: "application/json" });
    case 9090:
      return http(200, "Prometheus Time Series Collection and Processing Server");
    case 3001:
      return { kind: "tcp", banner: null, slow: true };
    case 8088:
    case 8090:
      return http(200, "Welcome to nginx!");
    default:
      return { kind: "closed" };
  }
}

/** The program that forwards an engine's published ports on this computer. */
function relay(port: number): Owner | null {
  switch (engine) {
    case "wslc":
      // WSL Containers forwards ports from a COM surrogate, as a live run shows.
      return { port, protocol: "tcp", address: "127.0.0.1", pid: 31108, process: "dllhost.exe", role: null };
    case "docker":
      return onLinux
        ? { port, protocol: "tcp", address: "0.0.0.0", pid: 2211, process: "docker-proxy", role: "engine" }
        : { port, protocol: "tcp", address: "127.0.0.1", pid: 9644, process: "wslrelay.exe", role: "engine" };
    case "podman":
      return { port, protocol: "tcp", address: onLinux ? "*" : "0.0.0.0", pid: 7320, process: onLinux ? "rootlessport" : "gvproxy.exe", role: "engine" };
    default:
      return null;
  }
}

function owners(ports: number[]): Owner[] {
  const published = new Set(
    is("empty") ? [] : containerList().flatMap((c) => (c.state === "running" ? c.ports.flatMap((p) => (p.hostPort != null && p.protocol === "tcp" ? [p.hostPort] : [])) : [])),
  );
  const out: Owner[] = [];
  for (const port of new Set(ports)) {
    const forwarded = kubeForwards().find((f) => f.localPort === port);
    if (forwarded) out.push({ port, protocol: "tcp", address: "127.0.0.1", pid: 22816, process: onMac || onLinux ? "kubectl" : "kubectl.exe", role: "kubectl" });
    if (published.has(port)) {
      const held = relay(port);
      if (held) out.push(held);
    }
    if (is("conflict") && port === 3000) out.push({ port, protocol: "tcp", address: "127.0.0.1", pid: 4812, process: "node.exe", role: null });
    if (port === 5432 && !onMac) out.push({ port, protocol: "tcp", address: "0.0.0.0", pid: 4120, process: onLinux ? "postgres" : "postgres.exe", role: null });
  }
  out.push(...domainOwners(ports));
  return out;
}

/** What a Windows 11 PC with Hyper-V and WSL usually has: blocks above 49152, and one an installer reserved. */
const TYPICAL: ReservedRange[] = [
  [49696, 49795],
  [49796, 49895],
  [50000, 50059, true],
  [50060, 50159],
  [50277, 50376],
  [62757, 62856],
].map(([start, end, administered]) => ({ start: start as number, end: end as number, administered: !!administered, ipv4: true, ipv6: true }));

/** Windows' dynamic range moved down to 1025, so Windows NAT's blocks land on ports people use. */
const LOW: ReservedRange[] = [
  [1025, 1124],
  [1125, 1224],
  [2869, 2869],
  [4980, 5079],
  [5357, 5357],
  [7680, 7779],
  [50000, 50059, true],
].map(([start, end, administered]) => ({ start: start as number, end: end as number, administered: !!administered, ipv4: true, ipv6: !(start === 7680) }));

function reserved(): Reserved {
  const readMs = Date.now();
  if (onMac || onLinux) return { supported: false, ranges: [], dynamic: null, readMs, problem: null };
  if (is("error")) return { supported: true, ranges: [], dynamic: null, readMs, problem: "netsh couldn't list the reserved ports: it didn't answer within 5 seconds." };
  if (is("reserved")) return { supported: true, ranges: LOW, dynamic: { start: 1025, count: 64510 }, readMs, problem: null };
  return { supported: true, ranges: TYPICAL, dynamic: { start: 49152, count: 16384 }, readMs, problem: null };
}

export const handlers: Record<string, Handler> = {
  endpoints_list: (a) => {
    engine = a.engine as EngineKind;
    return build(engine, (a.containers as Container[] | undefined) ?? []);
  },
  endpoints_probe: (a) =>
    (a.checks as string[]).map((check, i): Probe => ({ check, answer: answerFor(check), ms: 2 + ((i * 7) % 11), checkedMs: Date.now() })),
  host_port_owners: (a) => {
    if (is("error")) throw { code: "io", message: "Couldn't read which programs hold ports: Access is denied. (os error 5)", detail: null } satisfies EngineErrorPayload;
    return owners(a.ports as number[]);
  },
  excluded_port_ranges: () => reserved(),
};
