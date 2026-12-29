import { useQuery, type QueryClient } from "@tanstack/react-query";
import { call, engineNames, type ActiveEngine, type EngineKind } from "./api";
import { detectedKey, useDetected, useRemotesKey, type DetectedEngine, type EnginePortability, type PortabilityFinding, type PortabilityReport } from "./portability";

/**
 * Portability for remote engines and single containers (docs/specs/portability-remote.md): a
 * report's columns, which run after this computer's engines with one per remote engine; a
 * container's report for its Portability tab; the image platforms Check Images looks up; which
 * findings Duplicate with This Changed fixes; and the volume sizes a move across SSH shows before
 * it starts.
 */

/** A report's column: an engine's kind (`docker`), or `remote:<id>` for a remote engine. */
export type ColumnId = string;

export const remoteColumnId = (id: string): ColumnId => `remote:${id}`;

/** The engines a report compared before it had remote columns. */
const LOCAL_COLUMNS: ColumnId[] = ["wslc", "docker", "podman", "apple"];

/** The column of the engine in use: a remote engine's when it's on another computer. */
export function activeColumn(active: Pick<ActiveEngine, "kind" | "remote"> | null | undefined): ColumnId | null {
  if (!active) return null;
  return active.remote ? remoteColumnId(active.remote.id) : active.kind;
}

/** A report's columns in its rows' order. */
export function columnsOf(report: PortabilityReport): ColumnId[] {
  return report.columns ?? LOCAL_COLUMNS;
}

export function columnOf(e: EnginePortability): ColumnId {
  return e.id ?? e.engine;
}

/** An engine's report by column. */
export function reportColumn(report: PortabilityReport | undefined, column: ColumnId | null | undefined): EnginePortability | undefined {
  return column ? report?.engines.find((e) => columnOf(e) === column) : undefined;
}

/** An engine's name in a report: a remote engine goes by its own. */
export function columnName(e: Pick<EnginePortability, "engine" | "remote">): string {
  return e.remote?.name ?? engineNames[e.engine];
}

/** A remote column whose host Quayside hasn't read yet: Test Connection settles it. */
export function unread(e: EnginePortability): boolean {
  return !!e.remote && !e.remote.summary;
}

/** Checks every report again, as after Check Images found something. */
export function refreshPortability(client: QueryClient) {
  void client.invalidateQueries({ predicate: (q) => q.queryKey.includes("portability") });
}

// ───────────── The backend ─────────────

export interface ImagePlatforms {
  image: string;
  /** `linux/amd64`, `linux/arm64`; empty when its registry couldn't be read. */
  platforms: string[];
  error?: string;
}

export interface VolumeSize {
  name: string;
  sizeBytes: number | null;
  error?: string;
}

export const portabilityRemoteApi = {
  /** A container's report, from one inspect when its tab opens. */
  container: (engine: EngineKind, id: string, detected: DetectedEngine[]) => call<PortabilityReport>("container_portability", { engine, id, detected }),
  /** Check Images: asks each image's registry which platforms it comes for. */
  imagePlatforms: (images: string[]) => call<ImagePlatforms[]>("portability_image_platforms", { images }),
  /** How much each volume holds on the engine a move reads from. */
  volumeSizes: (engine: EngineKind, remote: string | null, volumes: string[]) => call<VolumeSize[]>("move_volume_sizes", { engine, remote, volumes }),
};

/** A container's report, read when its Portability tab opens. */
export function useContainerPortability(engine: EngineKind | null | undefined, id: string | null | undefined) {
  const detected = useDetected();
  const remotes = useRemotesKey();
  return useQuery({
    queryKey: [engine, "container", id, "portability", detectedKey(detected), remotes],
    queryFn: () => portabilityRemoteApi.container(engine!, id!, detected),
    enabled: !!engine && !!id,
    staleTime: 30_000,
    retry: false,
  });
}

// ───────────── Duplicate with This Changed ─────────────

/** Whether a container's finding can be fixed by a copy with something changed (`containerOpsForm.duplicateChanges` reads its ids). */
export function duplicable(f: PortabilityFinding): boolean {
  return !!f.duplicate?.length;
}
