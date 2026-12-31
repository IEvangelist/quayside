/**
 * Containerize a Folder (docs/specs/w1-containerize.md): what Quayside finds in a folder, the files
 * it drafts, writing them, and Refine with AI's changes. The folder picker answers
 * C:\src\catalog, an Express app, or the scenario's folder. The drafts are the generator's own
 * (../containerize-drafts.ts); the base and port choices are made on them as text.
 */
import type { AssistInput } from "../../../src/lib/ai";
import type { EngineErrorPayload } from "../../../src/lib/api";
import type { Choices, Proposal, ProposedFile, Refinement, WriteFile, Written } from "../../../src/lib/containerize";
import { API, CATALOG, SHOP, SHOP_WORKER, REFINE_ANSWER, REFINE_PROSE, REFINED, REFINED_OVER_YOURS, YOUR_COMPOSE, YOUR_COMPOSE_CHANGE } from "../containerize-drafts";
import type { Handler } from "../plumbing";
import { scenario } from "../world";

export const scenarios = {
  "w1-containerize-existing": "catalog already has a compose.yaml of its own, so the draft shows how it would change it.",
  "w1-containerize-monorepo": "The folder picker answers C:\\src\\platform, which holds api (Go) and catalog (Node.js) in subfolders.",
  "w1-containerize-solution": "The folder picker answers C:\\src\\shop, a .NET solution with an API and a worker to choose from.",
  "w1-containerize-unknown": "The folder picker answers C:\\src\\notes, which holds no project Quayside knows.",
  "w1-containerize-error": "Reading or writing the folder fails: the drive it's on went away.",
};

const is = (name: string) => scenario === `w1-containerize-${name}`;
const CATALOG_DIR = "C:\\src\\catalog";
const PLATFORM_DIR = "C:\\src\\platform";
const NOTES_DIR = "C:\\src\\notes";
const SHOP_DIR = "C:\\src\\shop";

/** The folder picker, by its title in src/lib/containerize.ts. */
export const dialogs = {
  "Choose a project folder to containerize": () => (is("monorepo") ? PLATFORM_DIR : is("unknown") ? NOTES_DIR : is("solution") ? SHOP_DIR : CATALOG_DIR),
};

function fail(message: string, code: EngineErrorPayload["code"] = "io"): never {
  throw { code, message, detail: null } satisfies EngineErrorPayload;
}

const nameOf = (folder: string) => folder.split(/[\\/]/).filter(Boolean).pop() ?? folder;
const trimmed = (folder: string) => folder.replace(/[\\/]+$/, "");

/** Every string in a value, changed by `edit`. */
function mapText<T>(value: T, edit: (text: string) => string): T {
  const walk = (v: unknown): unknown =>
    typeof v === "string"
      ? edit(v)
      : Array.isArray(v)
        ? v.map(walk)
        : v && typeof v === "object"
          ? Object.fromEntries(Object.entries(v).map(([k, x]) => [k, walk(x)]))
          : v;
  return walk(value) as T;
}

/** A draft made for a sample, placed in `folder`. */
const placed = <T,>(value: T, folder: string) => mapText(value, (t) => t.replaceAll("{{FOLDER}}", folder).replaceAll("{{NAME}}", nameOf(folder)));

/** catalog's drafts with another base or port, which only change these words. */
const varied = <T,>(value: T, alpine: boolean, port: number) =>
  alpine || port !== 3000 ? mapText(value, (t) => (alpine ? t.replaceAll("node:26-slim", "node:26-alpine") : t).replace(/\b3000\b/g, String(port))) : value;

/** What the demo's folders hold: files written here, and catalog's own compose.yaml in w1-containerize-existing. */
const disk = new Map<string, string>(is("existing") ? [[`${CATALOG_DIR}\\compose.yaml`, YOUR_COMPOSE]] : []);

/** A file's fingerprint, as writing checks it; catalog's own compose.yaml keeps Quayside's real one. */
function fingerprint(text: string) {
  if (text === YOUR_COMPOSE) return YOUR_COMPOSE_CHANGE.current!;
  let h = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) h = Math.imul(h ^ text.charCodeAt(i), 0x01000193);
  return (h >>> 0).toString(16).padStart(16, "0");
}

/** The file in the folder against the draft: new, the same, or changed (every line, for a file written here). */
function inFolder(f: ProposedFile, alpine: boolean, port: number): ProposedFile {
  const there = disk.get(f.path);
  if (there === undefined) return f;
  if (there.replace(/\r\n/g, "\n") === f.text) return { ...f, state: "same", current: fingerprint(there), diff: [] };
  if (there === YOUR_COMPOSE) return { ...f, ...varied(YOUR_COMPOSE_CHANGE, alpine, port) };
  const old = there.replace(/\n$/, "").split("\n");
  const next = f.text.replace(/\n$/, "").split("\n");
  return {
    ...f,
    state: "changed",
    current: fingerprint(there),
    diff: [...old.map((text, i) => ({ kind: "remove" as const, old: i + 1, new: null, text })), ...next.map((text, i) => ({ kind: "add" as const, old: null, new: i + 1, text }))],
  };
}

const NO_PROJECT: Omit<Proposal, "folder" | "name"> = { report: null, subprojects: [], bases: [], base: null, project: null, port: null, service: null, files: [], review: null, watch: [], scanned: 0, truncated: false, tookMs: 1 };

function propose(folder: string, choices: Choices | null): Proposal {
  if (is("error")) fail(`Quayside couldn't read ${folder}: the device is not ready.`);
  const dir = trimmed(folder);
  if (dir === PLATFORM_DIR) return { ...NO_PROJECT, folder: dir, name: nameOf(dir), subprojects: [{ folder: "api", stack: "go" }, { folder: "catalog", stack: "node" }], scanned: 96, tookMs: 2 };
  if (dir === NOTES_DIR) return { ...NO_PROJECT, folder: dir, name: nameOf(dir), scanned: 3 };
  if (/[\\/]shop$/i.test(dir)) {
    const project = choices?.project ?? null;
    if (project && !SHOP.report!.apps.some((a) => a.path === project)) fail(`${project} isn't one of the apps Quayside found.`, "invalidInput");
    const shop = placed(project === SHOP_WORKER.project ? SHOP_WORKER : SHOP, dir);
    const base = choices?.base ?? "debian";
    const tag = ({ debian: "", alpine: "-alpine", chiseled: "-noble-chiseled" } as Record<string, string>)[base];
    if (tag === undefined) fail(".NET images can start from Debian, Alpine or Chiseled.", "invalidInput");
    const swapped = mapText({ files: shop.files, review: shop.review }, (t) => t.replace(/(mcr\.microsoft\.com\/dotnet\/(?:aspnet|runtime):10\.0)(?![-\w])/g, `$1${tag}`));
    return { ...shop, base, files: swapped.files.map((f) => inFolder(f, false, shop.port ?? 0)), review: swapped.review };
  }
  if (/[\\/]api$/i.test(dir)) {
    const go = placed(API, dir);
    const base = choices?.base ?? "distroless";
    if (!go.bases.some((b) => b.id === base)) fail("Go images can start from Distroless or Alpine.", "invalidInput");
    const swapped = base === "alpine" ? mapText({ files: go.files, review: go.review }, (t) => t.replaceAll("gcr.io/distroless/static-debian13:nonroot", "alpine:3.25")) : go;
    return { ...go, base, files: swapped.files.map((f) => inFolder(f, false, 8080)), review: swapped.review };
  }
  const draft = placed(CATALOG, dir);
  const base = choices?.base ?? "slim";
  if (!draft.bases.some((b) => b.id === base)) fail("Node.js images can start from Debian slim or Alpine.", "invalidInput");
  const port = choices?.port ?? 3000;
  if (port < 1 || port > 65535) fail("Choose a port from 1 to 65535.", "invalidInput");
  const alpine = base === "alpine";
  const made = varied({ files: draft.files, review: draft.review }, alpine, port);
  return { ...draft, base, port, files: made.files.map((f) => inFolder(f, alpine, port)), review: made.review };
}

function write(folder: string, files: WriteFile[]): Written {
  const dir = trimmed(folder);
  if (is("error")) fail(`Quayside couldn't save ${files[0]?.name ?? "the files"}: the device is not ready.`);
  for (const f of files) {
    const there = disk.get(`${dir}\\${f.name}`);
    if (there !== undefined && f.current == null) fail(`${f.name} appeared since Quayside read the folder, so it wasn't overwritten. Look at the files again.`, "invalidInput");
    if (there !== undefined && f.current !== fingerprint(there)) fail(`${f.name} changed since Quayside read the folder, so it wasn't overwritten. Look at the files again.`, "invalidInput");
  }
  const written = files.map((f) => {
    const path = `${dir}\\${f.name}`;
    disk.set(path, f.text);
    return path;
  });
  return { folder: dir, files: written, compose: `${dir}\\compose.yaml` };
}

/** What Quayside sends Refine with AI, laid out as the real request is. */
function facts(input: Extract<AssistInput, { assist: "containerize" }>) {
  const p = propose(input.folder, null);
  const r = p.report;
  const found = r
    ? [
        `Stack: ${r.label}`,
        ...(r.framework ? [`Framework: ${r.framework}`] : []),
        `Runtime version: ${r.version.value} ${r.version.from ? `(from ${r.version.from})` : "(Quayside's default)"}`,
        `Installs with: ${r.tool.value} (from ${r.tool.from})`,
        ...(r.entry ? [`Runs: ${r.entry.value} (from ${r.entry.from})`] : []),
        ...(r.port ? [`Port: ${r.port.value} (from ${r.port.from})`] : []),
      ]
    : [];
  const drafts = input.files.map((f) => `\nThe drafted ${f.name}:\n\`\`\`\n${f.text}\`\`\``).join("\n");
  const checks = (p.review?.findings ?? []).map((f) => `${f.rule} on line ${f.line} (${f.severity}): ${f.title}`);
  return [
    "A project folder Quayside is containerizing, and the files it drafted for it.",
    "Engine: WSL Containers 3.1.0",
    `Folder: ${input.folder}`,
    "",
    "What Quayside found:",
    ...found,
    "",
    "Evidence:",
    ...(r?.evidence ?? []).map((e) => `${e.file}: ${e.says}`),
    "",
    "Quayside's Dockerfile checks of the draft:",
    ...checks,
    drafts,
  ].join("\n");
}

/** Refine with AI on catalog: an HTTP health check and a restart policy, as edit blocks Quayside makes on the drafts. */
export const assists = {
  containerize: (input: AssistInput) => {
    if (input.assist !== "containerize") return null;
    const dockerfile = input.files.find((f) => /^(Docker|Container)file$/.test(f.name))?.text ?? "";
    const alpine = dockerfile.includes("node:26-alpine");
    const port = Number(/^EXPOSE (\d+)/m.exec(dockerfile)?.[1] ?? 3000);
    const folder = trimmed(input.folder);
    const refined: Refinement = varied(placed(REFINED, folder), alpine, port);
    // As Quayside does: each refined file against what the folder holds now.
    const files = refined.files.map((f) => {
      const path = `${folder}\\${f.name}`;
      const there = disk.get(path);
      if (there === undefined) return f;
      if (there === YOUR_COMPOSE) return { ...f, ...varied(REFINED_OVER_YOURS, alpine, port) };
      const now = inFolder({ name: f.name, path, text: f.text, state: "new", current: null, diff: [] }, alpine, port);
      return { ...f, state: now.state, current: now.current, replaces: now.diff };
    });
    const refine: Refinement = { ...refined, files };
    return {
      name: "Refine with AI",
      system:
        "Quayside drafted a Dockerfile, .dockerignore and compose.yaml for the project below; none of them is written yet. Improve them where the facts show the draft misses something. Give each change as an edit block after a line naming its file.",
      prompt: facts(input),
      steps: [],
      text: varied(placed(REFINE_ANSWER, folder), alpine, port),
      answer: { text: varied(placed(REFINE_PROSE, folder), alpine, port), refine },
    };
  },
};

export const handlers: Record<string, Handler> = {
  craft_containerize_propose: (a) => propose(String(a.folder), (a.choices as Choices | null) ?? null),
  craft_containerize_write: (a) => write(String(a.folder), a.files as WriteFile[]),
};
