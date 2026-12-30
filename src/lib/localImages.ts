import type { Image } from "./api";

/** `repository:tag`, as compare.ts's imageReference has it; untagged images have none. */
const referenceOf = (i: Image) => (i.repository && i.tag ? `${i.repository}:${i.tag}` : null);

/** An image on the engine that Run… can run without pulling. */
export interface LocalImage {
  reference: string;
  sizeBytes: number | null;
  createdAt: number | null;
  containers: number | null;
}

/** A reference as people type it: without Docker Hub's host or its `library/` prefix. */
export function shortReference(reference: string) {
  return reference.replace(/^(docker\.io|index\.docker\.io|registry-1\.docker\.io)\//i, "").replace(/^library\//i, "");
}

/** The engine's tagged images, newest first: what Run… and the command palette offer to run. */
export function localImages(images: readonly Image[]): LocalImage[] {
  const seen = new Set<string>();
  const out: LocalImage[] = [];
  for (const i of [...images].sort((a, b) => (b.createdAt ?? 0) - (a.createdAt ?? 0))) {
    const reference = referenceOf(i);
    if (!reference || seen.has(reference)) continue;
    seen.add(reference);
    out.push({ reference, sizeBytes: i.sizeBytes, createdAt: i.createdAt, containers: i.containers });
  }
  return out;
}

/** The ones whose name holds what's typed, however Docker Hub's names are written. */
export function matchLocal(images: readonly LocalImage[], term: string): LocalImage[] {
  const needle = shortReference(term.trim()).toLowerCase();
  return needle ? images.filter((i) => shortReference(i.reference).toLowerCase().includes(needle)) : [...images];
}

/** The image here that `reference` names, however Docker Hub's names are written, so running it needs no pull. */
export function findLocal(images: readonly LocalImage[], reference: string): LocalImage | undefined {
  const wanted = shortReference(reference).toLowerCase();
  return images.find((i) => shortReference(i.reference).toLowerCase() === wanted);
}
