/**
 * The latest image update results (src-tauri/src/layers/updates), read from Quayside's own file,
 * and matching them to images and containers. Small on purpose: the Containers page, which loads
 * at startup, needs only this. Checking, previews, signatures and updating are in `imageUpdates`.
 */
import { useQuery } from "@tanstack/react-query";
import { call, type EngineKind, type Image } from "./api";
import { formatRelative } from "./format";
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

const bareId = (id: string) => id.replace(/^sha256:/, "");
/** IDs match when one starts the other, as engines shorten them differently. */
export const sameId = (a: string, b: string) => {
  const [x, y] = [bareId(a), bareId(b)];
  return x === y || (Math.min(x.length, y.length) >= 12 && (x.startsWith(y) || y.startsWith(x)));
};

/** The result for one image row, when it's still about that image: a pull since then makes it stale. */
export function checkFor(updates: ImageUpdates | undefined, image: Pick<Image, "id" | "repository" | "tag">): UpdateCheck | null {
  if (!updates || !image.repository || !image.tag) return null;
  const reference = `${image.repository}:${image.tag}`;
  return updates.checks.find((c) => c.reference === reference && sameId(c.imageId, image.id)) ?? null;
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

/** The update of `reference` that can still be rolled back, if there's one. */
export const undoableFor = (updates: ImageUpdates | undefined, reference: string | null, now = Date.now()) =>
  (reference && updates?.undoable.find((a) => a.reference === reference && a.untilMs > now)) || null;

/** Unix seconds for an RFC 3339 time, or null. */
export function seconds(iso: string | null | undefined): number | null {
  const ms = iso ? Date.parse(iso) : NaN;
  return Number.isNaN(ms) ? null : ms / 1000;
}

/** "published 3 days ago", or nothing when the registry didn't say. */
export function publishedText(iso: string | null | undefined, now = Date.now()): string | null {
  const s = seconds(iso);
  return s == null ? null : `published ${formatRelative(s, now)}`;
}
