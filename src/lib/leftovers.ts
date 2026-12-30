import { useQuery } from "@tanstack/react-query";
import { call, type Container, type EngineKind, type Network, type Volume, type VolumeUser } from "./api";
import { useActiveKind } from "./engine";

/** Where a network or volume came from, as its row and its page say. */
export type Origin =
  | { kind: "builtin" }
  | { kind: "app"; app: string; hasContainers: boolean }
  | { kind: "cluster" }
  | { kind: "anonymous"; container: { id: string; name: string } | null }
  | { kind: "none" };

export const leftoversApi = {
  /** Which containers use each volume, from one inspect of them all. */
  volumesUsedBy: (engine: EngineKind) => call<Record<string, VolumeUser[]>>("volumes_used_by", { engine }),
};

/** Anonymous volumes are named with 64 hex digits, on every engine. */
export function isAnonymous(name: string): boolean {
  return /^[0-9a-f]{64}$/i.test(name);
}

/** An anonymous volume's name as rows show it: its first 12 digits, as engines show IDs. */
export function shortVolumeName(name: string): string {
  return isAnonymous(name) ? name.slice(0, 12) : name;
}

function appHasContainers(app: string, containers: Container[]): boolean {
  return containers.some((c) => c.composeProject === app);
}

export function networkOrigin(n: Network, containers: Container[]): Origin {
  if (n.builtin) return { kind: "builtin" };
  if (n.cluster) return { kind: "cluster" };
  if (n.app) return { kind: "app", app: n.app, hasContainers: appHasContainers(n.app, containers) };
  return { kind: "none" };
}

/** `usedBy` maps each volume to the containers that mount it; an anonymous volume's is the one that made it. */
export function volumeOrigin(v: Volume, containers: Container[], usedBy: Record<string, VolumeUser[]> | undefined): Origin {
  if (v.cluster) return { kind: "cluster" };
  if (v.app) return { kind: "app", app: v.app, hasContainers: appHasContainers(v.app, containers) };
  if (isAnonymous(v.name)) {
    const maker = usedBy?.[v.name]?.[0];
    return { kind: "anonymous", container: maker ? { id: maker.id, name: maker.name } : null };
  }
  return { kind: "none" };
}

/**
 * What Remove Unused takes from the Networks page, as the engine side picks it
 * (`engine::networks::unused`): custom networks no container is on, running or stopped, leaving
 * out the parts of Quayside's cluster.
 */
export function unusedNetworks(networks: Network[], containers: Container[]): string[] {
  const used = new Set(containers.flatMap((c) => c.networks ?? []));
  return networks.filter((n) => !n.builtin && !n.cluster && !used.has(n.name)).map((n) => n.name);
}

/**
 * What Remove Unused takes from the Volumes page, as the engine side picks it
 * (`engine::volumes::unused`): anonymous volumes no container uses. Named volumes keep their data
 * until someone deletes them, and the parts of Quayside's cluster stay.
 */
export function unusedVolumes(volumes: Volume[], usedBy: Record<string, VolumeUser[]>): string[] {
  return volumes.filter((v) => isAnonymous(v.name) && !v.cluster && !(usedBy[v.name]?.length ?? 0)).map((v) => v.name);
}

/**
 * Each volume's users for the Volumes page. One inspect of every container, made when the page
 * opens and again when a container is made or removed (those events refresh `volumes`), never on a
 * timer; only while some volume needs it.
 */
export function useVolumesUsedBy(enabled: boolean) {
  const engine = useActiveKind();
  return useQuery({ queryKey: [engine, "volumes", "usedBy"], queryFn: () => leftoversApi.volumesUsedBy(engine), staleTime: 30_000, enabled });
}
