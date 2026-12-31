import { useQuery } from "@tanstack/react-query";
import { useEffect } from "react";
import { call, type EngineKind } from "./api";
import { useActiveKind, useEngine } from "./engine";
import { usePageVisible } from "./queries";

/** A container's live TCP connections (src-tauri/src/netdiag/connections.rs). */
export interface ConnectionsReport {
  status: "watching" | "stopped" | "networkOff" | "hostNetwork" | "needsHelper" | "unsupported";
  note: string | null;
  helperImage: string;
  intervalSecs: number;
  sinceMs: number | null;
  sampledMs: number | null;
  listening: number[];
  peers: Peer[];
}

export interface Peer {
  direction: "in" | "out";
  /** Another container, the engine's host (a network's gateway), or any other address. */
  kind: "container" | "host" | "address";
  name: string | null;
  containerId: string | null;
  address: string;
  /** The service's port: the container's own for incoming, the peer's for outgoing. */
  port: number;
  protocol: string | null;
  /** Sockets open to it in the latest look; 0 once they've closed. */
  now: number;
  phase: "open" | "opening" | "closing" | null;
  firstSeenMs: number;
  lastSeenMs: number;
  looks: number;
}

export const connectionsApi = {
  look: (engine: EngineKind, id: string, allowPull: boolean) => call<ConnectionsReport>("container_connections", { engine, id, allowPull }),
  stop: (engine: EngineKind, id: string) => call<void>("container_connections_stop", { engine, id }),
};

/**
 * Looks at a container's connections every few seconds while it runs and the page is on screen,
 * and removes the helper that reads them when the panel goes away.
 */
export function useConnections(id: string, running: boolean, allowPull: boolean) {
  const engine = useActiveKind();
  const { connected } = useEngine();
  const visible = usePageVisible();
  const query = useQuery({
    queryKey: [engine, "connections", id, allowPull],
    queryFn: () => connectionsApi.look(engine, id, allowPull),
    enabled: running && visible && connected,
    refetchInterval: (q) => (q.state.data?.status === "watching" ? q.state.data.intervalSecs * 1000 : false),
    refetchIntervalInBackground: false,
    refetchOnWindowFocus: false,
    staleTime: 2_000,
  });
  useEffect(() => () => void connectionsApi.stop(engine, id).catch(() => undefined), [engine, id]);
  return query;
}

/** A peer's label for people: the container's name, "this computer", or its address. */
export function peerKey(p: Peer): string {
  return p.kind === "container" && p.name ? `c:${p.name}` : p.kind === "host" ? "host" : `a:${p.address}`;
}

/** Peers merged by who they are, for the graph: one node per container or address, with its ports. */
export function graphNodes(peers: Peer[], direction: Peer["direction"]) {
  const nodes = new Map<string, { key: string; peer: Peer; ports: Set<string>; open: boolean }>();
  for (const p of peers.filter((x) => x.direction === direction)) {
    const key = peerKey(p);
    const node = nodes.get(key) ?? { key, peer: p, ports: new Set<string>(), open: false };
    node.ports.add(p.protocol ?? String(p.port));
    node.open ||= p.now > 0;
    nodes.set(key, node);
  }
  return [...nodes.values()].sort((a, b) => Number(b.open) - Number(a.open) || b.peer.lastSeenMs - a.peer.lastSeenMs);
}
