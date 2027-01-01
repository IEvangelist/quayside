import { call } from "./api";
import type { DockerfileCheck } from "./craft";
import { isRecord, readJson, writeJson } from "./storage";

/**
 * New Dockerfile (src-tauri/src/craft/new_dockerfile.rs): the system's Save dialog picks where, the
 * backend writes an empty file there, and the editor opens on it.
 */

/** What Create did: wrote the empty file, or found one there already. */
export type Created = { kind: "created"; check: DockerfileCheck } | { kind: "exists"; path: string };

export const newDockerfileApi = {
  create: (folder: string, name: string) => call<Created>("craft_dockerfile_create", { folder, name }),
};

export const NEW_DOCKERFILE_KEY = "quayside.newDockerfile.v1";

/** What New Dockerfile remembers between uses: the folder it last created one in. */
export interface NewDockerfileMemory {
  folder: string;
}

const isMemory = (v: unknown): v is NewDockerfileMemory => isRecord(v) && typeof v.folder === "string" && v.folder.length > 0;

/** The folder New Dockerfile last created a Dockerfile in, if any. */
export function lastFolder(): string | null {
  const saved = readJson<unknown>(NEW_DOCKERFILE_KEY, null, isMemory);
  return isMemory(saved) ? saved.folder : null;
}

export function rememberFolder(folder: string) {
  writeJson(NEW_DOCKERFILE_KEY, { folder } satisfies NewDockerfileMemory);
}

/** A path split into its folder and its file's name: `C:\src\app\Dockerfile` is `C:\src\app` and `Dockerfile`. */
export function splitPath(path: string): { folder: string; name: string } {
  const at = Math.max(path.lastIndexOf("\\"), path.lastIndexOf("/"));
  const folder = path.slice(0, at);
  return { folder: /^[A-Za-z]:$/.test(folder) || folder === "" ? path.slice(0, at + 1) : folder, name: path.slice(at + 1) };
}

/** Where the Save dialog starts: `Dockerfile` in the last folder used, in that folder's own separators. */
export function suggestedPath(folder: string | null): string {
  // i18n-ignore-start: a file name, the same in every language
  if (!folder) return "Dockerfile";
  const sep = folder.includes("\\") || !folder.includes("/") ? "\\" : "/";
  return `${folder.replace(/[\\/]+$/, "")}${sep}Dockerfile`;
  // i18n-ignore-end
}
