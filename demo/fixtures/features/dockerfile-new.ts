/**
 * New Dockerfile (docs/specs/dockerfile-editor.md, "New Dockerfile"): the starters for a folder and
 * creating the file. `dockerfile-new.json` is written by the Rust test
 * craft::starters::tests::the_demo_shows_the_real_starters: every starter on its own, and what
 * C:\src\catalog (an Express app), C:\src\platform (a Go and a Node.js project in subfolders) and
 * its api add first, so the dialog shows what Quayside makes. The folder picker answers catalog,
 * or the scenario's folder. Created files go in the demo's Dockerfile store, where the workbench
 * reads them back.
 */
import type { EngineErrorPayload } from "../../../src/lib/api";
import { nameProblem, type Created, type Starters } from "../../../src/lib/dockerfileStarters";
import { demoCheck } from "../craft";
import { demoDockerfiles } from "../dockerfileStore";
import type { Handler } from "../plumbing";
import { scenario } from "../world";
import raw from "./dockerfile-new.json";

export const scenarios = {
  "dockerfile-new-existing": "C:\\src\\catalog has a Dockerfile and a .dockerignore already, so New Dockerfile suggests Dockerfile.node, keeps the folder's .dockerignore and offers Open It for Dockerfile.",
  "dockerfile-new-monorepo": "The folder picker answers C:\\src\\platform, which holds api (Go) and catalog (Node.js) in subfolders.",
  "dockerfile-new-unknown": "The folder picker answers C:\\src\\landing, which holds no project Quayside knows.",
  "dockerfile-new-error": "Reading or writing the folder fails: the drive it's on went away.",
};

const is = (name: string) => scenario === `dockerfile-new-${name}`;
const data = raw as unknown as Record<"alone" | "catalog" | "platform" | "api", Starters>;
const CATALOG = "C:\\src\\catalog";
const PLATFORM = "C:\\src\\platform";
const LANDING = "C:\\src\\landing";

/** The folder picker, by its title in src/components/NewDockerfileDialog.tsx. */
export const dialogs = {
  "Choose a folder for the new Dockerfile": () => (is("monorepo") ? PLATFORM : is("unknown") ? LANDING : CATALOG),
};

function fail(message: string, code: EngineErrorPayload["code"] = "io"): never {
  throw { code, message, detail: null } satisfies EngineErrorPayload;
}

const trimmed = (folder: string) => folder.trim().replace(/[\\/]+$/, "");
const key = (folder: string) => trimmed(folder).toLowerCase();
const parentOf = (path: string) => path.replace(/[\\/][^\\/]*$/, "");

/** Folders with a .dockerignore: written by Create, or there already in dockerfile-new-existing. */
const ignores = new Set<string>();
if (is("existing")) {
  demoDockerfiles.set(`${CATALOG}\\Dockerfile`, data.catalog.starters[0].text);
  ignores.add(key(CATALOG));
}

function starters(folder: string | null): Starters {
  if (folder == null || !folder.trim()) return data.alone;
  if (is("error")) fail(`Quayside couldn't read ${trimmed(folder)}: the device is not ready.`);
  const dir = trimmed(folder);
  if (!/^(?:[A-Za-z]:\\|\\\\|\/)/.test(folder.trim())) fail("Choose a folder by its full path.", "invalidInput");
  const own = ({ [key(CATALOG)]: data.catalog, [key(PLATFORM)]: data.platform, [key(`${PLATFORM}\\api`)]: data.api } as Record<string, Starters>)[key(dir)];
  const existing = [...demoDockerfiles.keys()].filter((p) => key(parentOf(p)) === key(dir)).map((p) => p.slice(parentOf(p).length + 1));
  const ignoreExists = ignores.has(key(dir));
  const all = [...(own?.starters ?? []), ...data.alone.starters];
  return {
    ...(own ?? data.alone),
    folder: dir,
    existing: existing.sort((a, b) => a.localeCompare(b)),
    ignoreExists,
    starters: ignoreExists ? all.map((s) => ({ ...s, dockerignore: null })) : all,
  };
}

function create(folder: string, name: string, text: string, dockerignore: string | null): Created {
  if (is("error")) fail(`Quayside couldn't create ${name}: the device is not ready.`);
  const problem = nameProblem(name);
  if (problem) fail(`${name} isn't a Dockerfile's name. Use Dockerfile or Containerfile, or add to that name, as in Dockerfile.dev or api.Dockerfile.`, "invalidInput");
  const dir = trimmed(folder);
  const path = `${dir}\\${name}`;
  const there = [...demoDockerfiles.keys()].find((p) => p.toLowerCase() === path.toLowerCase());
  if (there) return { kind: "exists", path: there };
  demoDockerfiles.set(path, text);
  const wroteIgnore = dockerignore != null && !ignores.has(key(dir));
  if (wroteIgnore) ignores.add(key(dir));
  return { kind: "created", check: demoCheck(path, text), wroteIgnore };
}

export const handlers: Record<string, Handler> = {
  craft_dockerfile_starters: (a) => starters((a.folder as string | null) ?? null),
  craft_dockerfile_create: (a) => create(String(a.folder), String(a.name), String(a.text ?? ""), (a.dockerignore as string | null) ?? null),
};
