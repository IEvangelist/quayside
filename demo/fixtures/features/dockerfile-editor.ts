/**
 * The Dockerfile editor (docs/specs/dockerfile-editor.md, "The editor"): checks of the editor's
 * text, fixes made to it, and Save, which writes into the demo's Dockerfile store so the
 * workbench's check reads the saved text back. Scenarios change api/Dockerfile on disk after the
 * workbench opens it, make checking and saving fail, and make checking slow. C:\src\monolith\Dockerfile
 * is a 1,000-line Dockerfile for the editor's performance budgets.
 */
import { lineDiff } from "../../../src/components/dockerfileEditor/diff";
import type { EngineErrorPayload } from "../../../src/lib/api";
import type { DockerfileCheck } from "../../../src/lib/craft";
import type { SaveResult, TextFix } from "../../../src/lib/dockerfileEditorCalls";
import { demoCheck, DEMO_DOCKERFILE_PATH } from "../craft";
import { demoDockerfiles } from "../dockerfileStore";
import { dockerfileAt } from "../more";
import type { Handler } from "../plumbing";
import { scenario } from "../world";

export const scenarios = {
  "dockerfile-editor-changed": "Someone changes C:\\src\\storefront\\api\\Dockerfile on disk after the workbench reads it: coming back to the window offers Reload, and saving finds the change.",
  "dockerfile-editor-error": "Checking the editor's text and saving it fail: the drive the Dockerfile is on went away.",
  "dockerfile-editor-slow-check": "Checking the editor's text takes two and a half seconds, as it can on a slow drive, so a card opened while you type is still open when the check arrives.",
};

const is = (name: string) => scenario === `dockerfile-editor-${name}`;

/** A multi-stage Dockerfile of about `lines` lines, as the Rust bench writes one (src-tauri/benches/hot_paths.rs). */
export function longDockerfile(lines: number): string {
  let s = "# syntax=docker/dockerfile:1\nARG NODE_VERSION=22\nARG DEBIAN=bookworm\n";
  for (let stage = 0; s.split("\n").length < lines; stage++) {
    const from = stage === 0 ? "node:${NODE_VERSION}-${DEBIAN}" : `stage-${stage - 1}`;
    const port = 3000 + stage;
    s += [
      "",
      `# Stage ${stage}: builds part ${stage} of the app.`,
      `FROM ${from} AS stage-${stage}`,
      `WORKDIR /app/part-${stage}`,
      `ENV PART=${stage} \\`,
      "    NODE_ENV=production",
      `LABEL org.opencontainers.image.title="part ${stage}"`,
      "COPY package*.json ./",
      "RUN apt-get update && \\",
      "    apt-get install -y curl git build-essential && \\",
      "    npm ci --omit=dev",
      "RUN <<EOF",
      "set -e",
      `echo building part ${stage}`,
      `npm run build -- --part ${stage}`,
      "EOF",
      `COPY --from=stage-${stage} /app/part-${stage}/dist ./dist`,
      `ADD https://example.com/assets/part-${stage}.tar.gz /tmp/`,
      `RUN chmod -R 777 /app/part-${stage} && rm -rf /tmp/*`,
      `EXPOSE ${port}`,
      `HEALTHCHECK --interval=30s CMD curl -f http://localhost:${port}/health || exit 1`,
      "USER node",
      `CMD npm start -- --part ${stage}`,
      "",
    ].join("\n");
  }
  return s;
}

export const LONG_DOCKERFILE_PATH = "C:\\src\\monolith\\Dockerfile";
demoDockerfiles.set(LONG_DOCKERFILE_PATH, longDockerfile(1_000));

const IGNORE = ".git\nnode_modules\n.env*\n!.env.example\nDockerfile*\n.dockerignore";
/** The editor's fix wrote api/Dockerfile's .dockerignore. */
let ignoreWritten = false;

function fail(message: string): never {
  throw { code: "io", message, detail: null } satisfies EngineErrorPayload;
}

const folderOf = (path: string) => path.replace(/\\[^\\]+$/, "");
/** What the workbench's check of the file says now, as the base fixture answers it. */
const onDisk = (path: string) => demoCheck(path, dockerfileAt(path));
const ignoreExists = (path: string) => ignoreWritten || onDisk(path).ignoreExists;

/** BuildKit checks the file's `# check=skip=` directive turns off, lower case, as the real rules read them. */
function skippedChecks(text: string): string[] {
  const out: string[] = [];
  for (const line of text.split("\n")) {
    const m = /^\s*#\s*([A-Za-z0-9_]+)\s*=\s*(.*?)\s*$/.exec(line);
    if (!m) break;
    if (m[1].toLowerCase() !== "check") continue;
    for (const part of m[2].split(";")) if (/^\s*skip=/i.test(part)) out.push(...part.trim().slice(5).split(",").map((s) => s.trim().toLowerCase()));
  }
  return out;
}

/** A check of the editor's text: the demo's rules, with the .dockerignore as it is on disk. */
function checkText(text: string, path: string): DockerfileCheck {
  const check = demoCheck(path, text);
  if (path === DEMO_DOCKERFILE_PATH && !ignoreExists(path)) {
    const missing = demoCheck().findings.find((f) => f.rule === "no-dockerignore");
    const line = text.split("\n").findIndex((l) => l.trim() === "COPY . .") + 1;
    if (missing && line) {
      check.findings = [...check.findings, { ...missing, id: `no-dockerignore:${line}`, line, endLine: line }];
      const rank = { problem: 0, warning: 1, note: 2 };
      check.findings.sort((a, b) => rank[a.severity] - rank[b.severity] || a.line - b.line);
    }
    check.ignoreExists = false;
  }
  const skipped = skippedChecks(text);
  check.findings = check.findings.filter((f) => !f.dockerCheck || !(skipped.includes("all") || skipped.includes(f.dockerCheck.toLowerCase())));
  return check;
}

/** One fix to the text, as the demo's file fixes make it; `null` when it doesn't apply. */
function edit(text: string, id: string): string | null {
  const [rule] = id.split(":");
  const swap = (from: string | RegExp, to: string) => {
    const next = text.replace(from, to);
    return next === text ? null : next;
  };
  if (rule === "relative-workdir") return swap("WORKDIR app", "WORKDIR /app");
  if (rule === "apt-install-recommends") return swap("apt-get install -y curl", "apt-get install -y --no-install-recommends curl");
  if (rule === "apt-lists-left") return swap(/(apt-get install -y[^\n]*curl)\n/, "$1 \\\n    && rm -rf /var/lib/apt/lists/*\n");
  if (rule === "shell-form-cmd") return swap("CMD npm start", 'CMD ["npm","start"]');
  if (rule === "runs-as-root") return text.includes("USER ") ? null : swap(/\n(CMD [^\n]*)/, "\nUSER node\n$1");
  if (rule === "base") return swap(/^FROM \S+/m, `FROM ${id.split(":").slice(2).join(":")}`);
  return null;
}

export const handlers: Record<string, Handler> = {
  craft_dockerfile_check_text: (a) => {
    if (is("error")) fail("Quayside couldn't read C:\\src\\storefront\\api: the drive it's on isn't there.");
    const check = checkText(String(a.text ?? ""), String(a.path ?? DEMO_DOCKERFILE_PATH));
    return is("slow-check") ? new Promise((resolve) => setTimeout(() => resolve(check), 2500)) : check;
  },
  craft_dockerfile_fix_text: (a) => {
    if (is("error")) fail("Quayside couldn't read C:\\src\\storefront\\api: the drive it's on isn't there.");
    const text = String(a.text ?? "");
    const path = String(a.path ?? DEMO_DOCKERFILE_PATH);
    let next = text;
    let ignore = false;
    const applied: string[] = [];
    const skipped: string[] = [];
    for (const id of (a.fixes as string[]) ?? []) {
      if (id.startsWith("no-dockerignore:") && !ignoreExists(path)) {
        ignore = true;
        applied.push(id);
        continue;
      }
      const changed = edit(next, id);
      if (changed === null) skipped.push(`${id}: no longer applies`);
      else {
        next = changed;
        applied.push(id);
      }
    }
    const files: TextFix["files"] = [];
    if (next !== text) files.push({ path, created: false, diff: lineDiff(text, next) });
    if (ignore) files.push({ path: `${folderOf(path)}\\.dockerignore`, created: true, diff: lineDiff("", IGNORE) });
    const wroteIgnore = ignore && a.writeIgnore === true;
    if (wroteIgnore) ignoreWritten = true;
    return { text: next, files, applied, skipped, wroteIgnore } satisfies TextFix;
  },
  craft_dockerfile_save: (a) => {
    if (is("error")) fail("Quayside couldn't save C:\\src\\storefront\\api\\Dockerfile: the drive it's on isn't there.");
    const path = String(a.path ?? DEMO_DOCKERFILE_PATH);
    const text = String(a.text ?? "");
    const now = onDisk(path);
    if (a.overwrite !== true && now.fingerprint !== a.expected) return { kind: "conflict", text: now.text, fingerprint: now.fingerprint } satisfies SaveResult;
    demoDockerfiles.set(path, text);
    return { kind: "saved", check: demoCheck(path, text) } satisfies SaveResult;
  },
};

let changedOnDisk = false;

/** In the changed scenario, api/Dockerfile changes on disk once the workbench has read it. */
export const wraps: Record<string, (base: Handler) => Handler> = {
  craft_dockerfile_check: (base) => (a) => {
    const check = base(a) as DockerfileCheck;
    if (is("changed") && !changedOnDisk && a.path === DEMO_DOCKERFILE_PATH) {
      changedOnDisk = true;
      demoDockerfiles.set(DEMO_DOCKERFILE_PATH, check.text.replace("EXPOSE 3000\n", "EXPOSE 3000\nHEALTHCHECK CMD curl -f http://localhost:3000/health || exit 1\n"));
    }
    return check;
  },
};
