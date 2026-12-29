import { open } from "@tauri-apps/plugin-dialog";
import { call, type ProposedWatchRule } from "./api";
import type { DiffLine } from "./ai";
import type { DockerfileFinding, DockerfileStage } from "./craft";
import { t } from "./i18n";

/**
 * Containerize a Folder (src-tauri/src/craft/scaffold): Quayside reads a project folder, says what
 * it found and why, and drafts a Dockerfile, .dockerignore and compose.yaml. Nothing is written
 * until Write Files, and a file already in the folder is only replaced after its diff is shown.
 */

export type Stack = "node" | "python" | "go" | "dotnet" | "java" | "rust" | "php" | "ruby";

/** A detected value, and the file it came from; `from` is null when it's Quayside's default. */
export interface Fact {
  value: string;
  from: string | null;
}

/** What one file says about the project, in a few words. */
export interface Evidence {
  file: string;
  says: string;
}

export interface Report {
  stack: Stack;
  label: string;
  framework: string | null;
  version: Fact;
  tool: Fact;
  entry: Fact | null;
  port: Fact | null;
  evidence: Evidence[];
  notes: string[];
  /** The apps in the folder to choose from, when there's more than one. */
  apps: AppOption[];
}

/** One of several apps in a folder: its project file or C# file, and what it is. */
export interface AppOption {
  path: string;
  detail: string;
}

/** A base the final image can start from. */
export interface Base {
  id: string;
  label: string;
  image: string;
  detail: string;
}

export type FileState = "new" | "same" | "changed";

export interface ProposedFile {
  name: string;
  path: string;
  text: string;
  state: FileState;
  /** The fingerprint of the file in the folder now; writing checks it hasn't changed. */
  current: string | null;
  /** How the draft changes the file in the folder, for one that's there. */
  diff: DiffLine[];
}

/** The drafted Dockerfile as the workbench shows it: findings, instructions and stages. */
export interface Review {
  findings: DockerfileFinding[];
  instructions: { keyword: string; line: number; endLine: number; stage: number | null }[];
  stages: DockerfileStage[];
}

export interface Proposal {
  folder: string;
  /** The folder's name, which becomes the app's. */
  name: string;
  /** Null when Quayside found no project it knows. */
  report: Report | null;
  /** Projects in subfolders, when the folder itself isn't one. */
  subprojects: { folder: string; stack: Stack }[];
  bases: Base[];
  base: string | null;
  /** The app the files are for, by its path, when the folder holds several. */
  project: string | null;
  port: number | null;
  service: string | null;
  files: ProposedFile[];
  review: Review | null;
  watch: ProposedWatchRule[];
  /** Entries read, and whether the walk stopped early in a very large folder. */
  scanned: number;
  truncated: boolean;
  tookMs: number;
}

export interface Choices {
  base?: string | null;
  port?: number | null;
  project?: string | null;
}

/** A file to write, with the fingerprint of the one the user saw (null when there wasn't one). */
export interface WriteFile {
  name: string;
  text: string;
  current: string | null;
}

export interface Written {
  folder: string;
  files: string[];
  /** The compose file the folder has now, to open as an app. */
  compose: string | null;
}

/** Refine with AI's answer: the drafts it changes, as they'd be, and what Quayside's checks find in the new Dockerfile. */
export interface Refinement {
  /** `diff` is what the answer changes in the draft; `state`, `current` and `replaces` describe the file in the folder as Write Files would see this text. */
  files: { name: string; text: string; diff: DiffLine[]; state: FileState; current: string | null; replaces: DiffLine[] }[];
  skipped: string[];
  problems: number;
  warnings: number;
  /** The Dockerfile with the changes made, as the workbench shows it. */
  review: Review | null;
}

export const containerizeApi = {
  propose: (folder: string, choices?: Choices) => call<Proposal>("craft_containerize_propose", { folder, choices: choices ?? null }),
  write: (folder: string, files: WriteFile[]) => call<Written>("craft_containerize_write", { folder, files }),
};

/** Where Containerize a Folder lives, for a folder or for choosing one. */
export function containerizeHref(folder?: string | null) {
  return folder ? `/builds/containerize?${new URLSearchParams({ path: folder })}` : "/builds/containerize";
}

/** Asks for a project folder; null when the picker is closed. The demo answers the picker by its title. */
export async function chooseFolderToContainerize(): Promise<string | null> {
  const picked = await open({ directory: true, multiple: false, title: t("containerize.folderPicker.title", "Choose a project folder to containerize") });
  return typeof picked === "string" ? picked : null;
}

// i18n-ignore-start: product names
export const STACK_NAMES: Record<Stack, string> = {
  node: "Node.js",
  python: "Python",
  go: "Go",
  dotnet: ".NET",
  java: "Java",
  rust: "Rust",
  php: "PHP",
  ruby: "Ruby",
};
// i18n-ignore-end

/** What a file's state means beside its name. */
export const STATE_WORDS: Record<FileState, string> = {
  get new() {
    return t("containerize.stateWords.new", "New");
  },
  get same() {
    return t("containerize.stateWords.same", "In folder");
  },
  get changed() {
    return t("containerize.stateWords.changed", "Differs");
  },
};

/** "Dockerfile, .dockerignore and compose.yaml". */
export function joinNames(names: readonly string[]) {
  if (names.length <= 1) return names.join("");
  return t("containerize.joinNames.list", "{{names}} and {{last}}", { names: names.slice(0, -1).join(", "), last: names[names.length - 1] });
}

/** What Write Files does with each file: write new ones, replace changed ones only once their diff is shown, and leave ones already there. */
export function writePlan(files: readonly Pick<ProposedFile, "name" | "state">[]) {
  return {
    create: files.filter((f) => f.state === "new").map((f) => f.name),
    replace: files.filter((f) => f.state === "changed").map((f) => f.name),
    same: files.filter((f) => f.state === "same").map((f) => f.name),
  };
}
