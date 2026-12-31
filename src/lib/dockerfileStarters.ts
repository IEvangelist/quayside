import { call } from "./api";
import type { Report, Review, Stack } from "./containerize";
import type { DockerfileCheck } from "./craft";
import { isRecord, readJson, writeJson } from "./storage";

/**
 * New Dockerfile (src-tauri/src/craft/starters.rs): starters that fit a folder, and creating the
 * file. A folder Quayside can read gets the starter Containerize a Folder would draft for its
 * project first, then one for each language, a static site, a multi-stage skeleton and an empty file.
 */

export type StarterKind = "detected" | "language" | "skeleton" | "empty";

export interface Starter {
  /** `detected`, a language's stack (`node`, `python` …), `static`, `multistage` or `empty`. */
  id: string;
  kind: StarterKind;
  /** The stack it's drafted for, for detected and language starters. */
  stack: Stack | null;
  text: string;
  /** The .dockerignore it comes with; null when the folder has one, which stays as it is. */
  dockerignore: string | null;
  /** The image the final stage starts from. */
  image: string | null;
  /** What installs and what runs, in a few words each: "npm", "node server.js". */
  tool: string | null;
  entry: string | null;
  port: number | null;
  /** Quayside's checks of the text against the folder; null for the empty file. */
  review: Review | null;
}

export interface Starters {
  folder: string | null;
  /** What Quayside found in the folder, as Containerize a Folder reports it. */
  report: Report | null;
  /** The app the detected starter is for, when the folder holds several. */
  project: string | null;
  /** Projects in subfolders, when the folder itself isn't one. */
  subprojects: { folder: string; stack: Stack }[];
  /** Dockerfiles already in the folder, by name. */
  existing: string[];
  /** Whether the folder has a .dockerignore, which a new Dockerfile leaves as it is. */
  ignoreExists: boolean;
  starters: Starter[];
}

/** What Create did: wrote the file (and the .dockerignore, when asked and the folder had none), or found one there already. */
export type Created = { kind: "created"; check: DockerfileCheck; wroteIgnore: boolean } | { kind: "exists"; path: string };

export const startersApi = {
  starters: (folder: string | null) => call<Starters>("craft_dockerfile_starters", { folder }),
  create: (folder: string, name: string, text: string, dockerignore: string | null) => call<Created>("craft_dockerfile_create", { folder, name, text, dockerignore }),
};

// ───────────── File names ─────────────

export type NameProblem = "empty" | "characters" | "form" | "device" | "runnable" | "exists";

const DEVICE = /^(con|prn|aux|nul|com\d|lpt\d)$/i;
/** Endings a system opens by running something, which a Dockerfile.<name> mustn't take. */
const RUNNABLE = new Set(
  // i18n-ignore: file endings, which no language changes
  "app bash bat cmd com command cpl csh desktop exe fish hta inf jar js jse ksh lnk msc msi msp pif pl plist ps1 psd1 psm1 py pyw rb reg scf scr service sh url vb vbe vbs ws wsc wsf wsh zsh".split(" "),
);

/**
 * Why `name` can't be a new Dockerfile's name, or null when it can: `Dockerfile`, `Containerfile`,
 * `Dockerfile.<name>` or `<name>.Dockerfile`, in letters, numbers, dots, dashes and underscores.
 * The backend holds names to the same rules (src-tauri/tests/fixtures/dockerfile-names/cases.json).
 */
export function nameProblem(name: string, existing: readonly string[] = []): NameProblem | null {
  if (name === "") return "empty";
  if (name.length > 128 || !/^[A-Za-z0-9._-]+$/.test(name)) return "characters";
  const parts = name.toLowerCase().split(".");
  if (parts.includes("")) return "form";
  const named = (p: string) => p === "dockerfile" || p === "containerfile";
  const ending = parts[parts.length - 1];
  if ((!named(parts[0]) && !named(ending)) || ending === "dockerignore") return "form";
  if (DEVICE.test(parts[0])) return "device";
  if (!named(ending) && RUNNABLE.has(ending)) return "runnable";
  if (existing.some((e) => e.toLowerCase() === name.toLowerCase())) return "exists";
  return null;
}

/** The suffix a second Dockerfile in a folder takes from its starter: `Dockerfile.node`. */
export function suffixOf(starter: Pick<Starter, "id" | "stack">): string {
  if (starter.id === "empty") return "new";
  return starter.id === "detected" ? (starter.stack ?? "app") : starter.id;
}

/** `Dockerfile`, or `Dockerfile.<suffix>` when the folder has one, numbered past any taken. */
export function suggestName(existing: readonly string[], suffix: string): string {
  const taken = new Set(existing.map((n) => n.toLowerCase()));
  // i18n-ignore-start: file names, the same in every language
  if (!taken.has("dockerfile")) return "Dockerfile";
  for (let n = 1; ; n++) {
    const name = n === 1 ? `Dockerfile.${suffix}` : `Dockerfile.${suffix}-${n}`;
    if (!taken.has(name.toLowerCase())) return name;
  }
  // i18n-ignore-end
}

// ───────────── Folders ─────────────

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

/** A folder path as compared: without trailing separators, in lower case, as Windows and macOS treat names. */
const folderKey = (path: string) => path.replace(/[\\/]+$/, "").toLowerCase();

/** The folders to offer: the last one used, then the build folders of recent Dockerfiles, each once. */
export function folderChoices(last: string | null, recent: readonly { context: string }[], max = 4): string[] {
  const out: string[] = [];
  for (const folder of [last, ...recent.map((r) => r.context)]) {
    if (folder && !out.some((f) => folderKey(f) === folderKey(folder))) out.push(folder.replace(/(.)[\\/]+$/, "$1"));
  }
  return out.slice(0, max);
}

/** Whether a typed folder is a full path Quayside can read: `C:\src`, `\\server\share`, `/home/ana`. */
export const isFullPath = (path: string) => /^(?:[A-Za-z]:[\\/]|\\\\[^\\]|\/)/.test(path.trim());

/** A folder's last name, for buttons and messages. */
export const folderName = (path: string) => path.split(/[\\/]/).filter(Boolean).pop() ?? path;
