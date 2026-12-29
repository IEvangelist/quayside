import { listen } from "@tauri-apps/api/event";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { call, type Container } from "./api";
import { useEngine } from "./engine";
import { bindListener } from "./listen";
import { setForwardedPorts, type RemoteRef } from "./remoteEngines";

/**
 * A remote engine's published ports on this computer (`src-tauri/src/engine/remote/ports`,
 * docs/specs/remote-ports.md): one ssh per port carries `127.0.0.1:<port>` and `[::1]:<port>` here
 * to the port on the engine's host. Nothing here polls: the backend says when a forward changes.
 */

export type ForwardState = { kind: "starting" } | { kind: "listening" } | { kind: "reconnecting"; attempt: number; retryMs: number } | { kind: "failed" };

/** Why a forward isn't working, or what it found on the host, and what to change. */
export interface ForwardProblem {
  /** `refused`, `nothingListens`, `unreachable`, `noPort`, `sshConfig`, `timedOut`, `ssh`, or ssh's own reasons. */
  code: string;
  message: string;
  fix: string | null;
}

/** Why the port here isn't the host's number: another program has it, another forward has it, or the system keeps it. */
export type Moved = "taken" | "forwarded" | "reserved";

export interface Forward {
  /** `<container ID, 12 digits>:<container port>`. */
  id: string;
  /** The remote engine's id. */
  engine: string;
  containerId: string;
  container: string;
  app: string | null;
  service: string | null;
  containerPort: number;
  hostIp: string | null;
  hostPort: number;
  /** The host as a browser reaches it. */
  host: string;
  /** The port on this computer; 0 before one is picked. */
  localPort: number;
  moved: Moved | null;
  /** It listens on `[::1]` as well. */
  ipv6: boolean;
  state: ForwardState;
  problem: ForwardProblem | null;
  /** Kept by Forward This App's Ports. */
  byApp: boolean;
  startedMs: number;
  restarts: number;
  readyMs: number | null;
}

/** The remote engine in use, its forwards, and the apps whose ports it keeps forwarded. */
export interface RemotePorts {
  engine: RemoteRef | null;
  forwards: Forward[];
  apps: string[];
}

/** A remote engine's published port as the Ports page lists it. */
export interface RemoteSide {
  /** The remote engine's name. */
  engine: string;
  /** `build-box:8080`. */
  address: string;
  hostIp: string | null;
  port: number;
  forward: Forward | null;
}

export const remotePortsApi = {
  overview: () => call<RemotePorts>("remote_ports"),
  /** Answers once the forwards listen or have failed. */
  forward: (container: string, port: number | null) => call<Forward[]>("remote_port_forward", { container, port }),
  unforward: (id: string) => call<RemotePorts>("remote_port_unforward", { id }),
  app: (name: string, on: boolean) => call<RemotePorts>("remote_app_forward", { name, on }),
};

export const REMOTE_PORTS_EVENT = "remote-ports://changed";
export const remotePortsKey = (engine: string | null | undefined) => ["remote-ports", engine ?? null];

/** Whether a forward carries its port to this computer now, or will once it reconnects. */
export function isOpenHere(f: Forward): boolean {
  return f.localPort !== 0 && f.state.kind !== "failed";
}

/** Port links read the forwards from here (`forwardedPort` in remoteEngines.ts). */
function publish(overview: RemotePorts) {
  setForwardedPorts(overview.forwards.filter(isOpenHere).map((f) => ({ hostIp: f.hostIp, hostPort: f.hostPort, localPort: f.localPort })));
}

/** The forwards of the remote engine in use, as last read; `RemotePortsRunner` keeps them current. */
export function useRemotePorts() {
  const remote = useEngine().active?.remote ?? null;
  return useQuery({
    queryKey: remotePortsKey(remote?.id),
    queryFn: async () => {
      const overview = await remotePortsApi.overview();
      publish(overview);
      return overview;
    },
    enabled: remote != null,
    staleTime: Infinity,
    refetchOnWindowFocus: false,
  });
}

/**
 * Mounted while a remote engine is in use: reads its forwards once and takes each change the
 * backend sends, so links across the app open forwarded ports here. Lists of ports read again,
 * since their addresses change.
 */
export default function RemotePortsRunner() {
  const client = useQueryClient();
  const { active } = useEngine();
  const remote = active?.remote?.id ?? null;
  const kind = active?.kind;
  useRemotePorts();
  useEffect(() => {
    if (!remote) return;
    // Another engine in use: what was read for it before may have changed since, and its events may
    // have come before the switch did, so read it again.
    if (client.getQueryData(remotePortsKey(remote))) void client.invalidateQueries({ queryKey: remotePortsKey(remote) });
    const unlisten = bindListener(
      listen<RemotePorts>(REMOTE_PORTS_EVENT, ({ payload }) => {
        const id = payload.engine?.id ?? null;
        if (id) client.setQueryData(remotePortsKey(id), payload);
        if (id === remote) publish(payload);
        void client.invalidateQueries({ queryKey: [kind, "endpoints"] });
      }),
      REMOTE_PORTS_EVENT,
    );
    return () => {
      unlisten();
      setForwardedPorts([]);
    };
  }, [client, remote, kind]);
  return null;
}

/** A forward of `container`'s port `port`, by the container's ID or name. */
export function forwardOf(forwards: Forward[] | undefined, container: Pick<Container, "id" | "name">, port: number): Forward | null {
  const id = container.id.slice(0, 12);
  return (forwards ?? []).find((f) => f.containerPort === port && (f.containerId.startsWith(id) || id.startsWith(f.containerId) || f.container === container.name)) ?? null;
}

/** `build-box:8080`, with brackets around an IPv6 host. */
export function hostAddress(host: string, port: number): string {
  return `${host.includes(":") && !host.startsWith("[") ? `[${host}]` : host}:${port}`;
}
