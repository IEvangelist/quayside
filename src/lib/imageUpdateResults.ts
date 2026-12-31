/**
 * The latest image update results (src-tauri/src/layers/updates), read from Quayside's own file,
 * and matching them to images and containers. Small on purpose: the Containers page, which loads
 * at startup, needs only this. Checking, previews, signatures and updating are in `imageUpdates`.
 */
import { useQuery } from "@tanstack/react-query";
import { call, type EngineKind } from "./api";
import { useActiveKind } from "./engine";

export type UpdateStatus = "upToDate" | "updateAvailable" | "notFound" | "needsSignIn" | "error" | "local";

/** One tag on the active engine, as the last check left it. */
export interface UpdateCheck {
  reference: string;
  imageId: string;
  status: UpdateStatus;
  current: string | null;
  latest: string | null;
  published: string | null;
  message: string | null;
  registry: string;
  checkedMs: number;
}

/** An update Quayside took, which can be rolled back until `untilMs`. */
export interface AppliedUpdate {
  engine: EngineKind;
  reference: string;
  previousId: string;
  previousDigest: string | null;
  id: string;
  digest: string;
  containers: string[];
  atMs: number;
  untilMs: number;
  rolledBackMs: number | null;
  /** The save points it took of its containers' volumes, which Roll Back can put back. */
  saved?: { group: string; volumes: string[] };
}

export interface ImageUpdates {
  checks: UpdateCheck[];
  /** When every image was last checked. */
  checkedMs: number | null;
  /** Updates that can be rolled back, newest first. */
  undoable: AppliedUpdate[];
}

/** The latest results, from Quayside's own records: no registry is asked. */
export const readUpdates = (engine: EngineKind) => call<ImageUpdates>("image_updates", { engine });

export const updatesKey = (engine: EngineKind) => [engine, "imageUpdates"] as const;

/** The latest results for the active engine. They change only when a check, update or roll back runs. */
export function useImageUpdates(enabled = true) {
  const engine = useActiveKind();
  return useQuery({ queryKey: updatesKey(engine), queryFn: () => readUpdates(engine), staleTime: Infinity, enabled });
}

/** A reference as engines list Docker Hub's images, without `docker.io/` and `library/`. WSL Containers keeps them on a container created with them. */
const familiar = (reference: string) => reference.replace(/^(?:(?:index\.|registry-1\.)?docker\.io\/)?(?:library\/)?/, "");

/** The result for whatever a container was created from: a reference, or an image ID. */
export function checkForContainer(updates: ImageUpdates | undefined, imageRef: string): UpdateCheck | null {
  if (!updates) return null;
  const name = familiar(imageRef);
  const withTag = /:[^/]*$/.test(name) ? name : `${name}:latest`;
  return updates.checks.find((c) => c.reference === withTag || c.reference === name) ?? null;
}

export const hasUpdate = (c: UpdateCheck | null) => c?.status === "updateAvailable";
