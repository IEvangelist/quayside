/**
 * What the Dockerfile editor knows about a file's lines without CodeMirror: which lines are
 * directives, instructions, continuations and heredoc bodies, where stages and heredocs fold,
 * Format Document, and the edit Skip This Check makes. It reads lines as the Rust parser does
 * (src-tauri/src/craft/dockerfile.rs).
 */

export type LineRole = "directive" | "comment" | "blank" | "instruction" | "continuation" | "heredoc" | "heredocEnd";

export interface ScannedInstruction {
  /** Upper case: `RUN`. */
  keyword: string;
  /** First and last line, from 1. A heredoc's lines belong to its instruction. */
  line: number;
  endLine: number;
  /** The last line of the instruction itself, before any heredoc body. */
  argsEndLine: number;
}

export interface Structure {
  /** One role per line, from 0. */
  roles: LineRole[];
  instructions: ScannedInstruction[];
  /** Each stage from its FROM to its last instruction, from 1. */
  stages: { line: number; endLine: number }[];
  /** Each heredoc from the line that opens it to the line that ends it, from 1. */
  heredocs: { line: number; endLine: number }[];
  escape: string;
}

/** Every instruction BuildKit knows. */
export const INSTRUCTIONS = ["FROM", "RUN", "CMD", "LABEL", "MAINTAINER", "EXPOSE", "ENV", "ADD", "COPY", "ENTRYPOINT", "VOLUME", "USER", "WORKDIR", "ARG", "ONBUILD", "STOPSIGNAL", "HEALTHCHECK", "SHELL"];

/** `# name=value` at the top of the file. */
export const DIRECTIVE = /^\s*#\s*([A-Za-z0-9_]+)\s*=\s*(.*?)\s*$/;

/** Whether a line ends with the escape character, after trailing spaces. */
const continues = (line: string, escape: string) => line.trimEnd().endsWith(escape);

/** Heredoc markers in an instruction's arguments: `<<EOF`, `<<-EOF`, `<<"EOF"`, `<<'EOF'`. Quoted text doesn't count. */
export function heredocMarkers(text: string): { name: string; strip: boolean; quoted: boolean }[] {
  const out: { name: string; strip: boolean; quoted: boolean }[] = [];
  let quote: string | null = null;
  for (let i = 0; i + 2 < text.length; i++) {
    const c = text[i];
    if (quote) {
      if (c === quote) quote = null;
      continue;
    }
    if (c === '"' || c === "'") {
      quote = c;
      continue;
    }
    if (c !== "<" || text[i + 1] !== "<" || text[i - 1] === "<") continue;
    const m = /^<<(-?)(["']?)([A-Za-z0-9_]+)(["']?)/.exec(text.slice(i));
    if (m && m[2] === m[4]) {
      out.push({ name: m[3], strip: m[1] === "-", quoted: m[2] !== "" });
      i += m[0].length - 1;
    }
  }
  return out;
}

/** The arguments after an instruction's keyword and its `--flags`. */
function argsAfterFlags(rest: string) {
  let r = rest.trimStart();
  for (let m = /^--\S+\s*/.exec(r); m; m = /^--\S+\s*/.exec(r)) r = r.slice(m[0].length);
  return r;
}

/** Reads a Dockerfile's lines the way BuildKit's parser does. */
export function scanDockerfile(lines: readonly string[]): Structure {
  const roles: LineRole[] = new Array<LineRole>(lines.length);
  const instructions: ScannedInstruction[] = [];
  const heredocs: Structure["heredocs"] = [];
  let escape = "\\";
  let i = 0;
  const seen = new Set<string>();
  for (; i < lines.length; i++) {
    const m = DIRECTIVE.exec(lines[i]);
    if (!m || seen.has(m[1].toLowerCase())) break;
    seen.add(m[1].toLowerCase());
    if (m[1].toLowerCase() === "escape" && (m[2] === "\\" || m[2] === "`")) escape = m[2];
    roles[i] = "directive";
  }
  while (i < lines.length) {
    const trimmed = lines[i].trim();
    if (!trimmed || trimmed.startsWith("#")) {
      roles[i++] = trimmed ? "comment" : "blank";
      continue;
    }
    const start = i;
    roles[i] = "instruction";
    let logical = "";
    for (;;) {
      if (!continues(lines[i], escape)) {
        logical += lines[i];
        break;
      }
      logical += lines[i].trimEnd().slice(0, -1);
      let next = i + 1;
      while (next < lines.length && (lines[next].trim() === "" || lines[next].trimStart().startsWith("#"))) {
        roles[next] = lines[next].trim() ? "comment" : "blank";
        next++;
      }
      if (next >= lines.length) break;
      i = next;
      roles[i] = "continuation";
    }
    const argsEnd = i;
    let end = i;
    i++;
    const body = logical.trimStart();
    const word = /^\S*/.exec(body)?.[0] ?? "";
    const keyword = word.toUpperCase();
    const args = argsAfterFlags(body.slice(word.length));
    if ((keyword === "RUN" || keyword === "COPY" || keyword === "ADD") && !args.startsWith("[")) {
      for (const marker of heredocMarkers(args)) {
        const opened = end;
        let closed = false;
        while (i < lines.length) {
          const l = marker.strip ? lines[i].replace(/^\t+/, "") : lines[i];
          roles[i] = l === marker.name ? "heredocEnd" : "heredoc";
          i++;
          if (l === marker.name) {
            closed = true;
            break;
          }
        }
        end = i - 1;
        if (closed || end > opened) heredocs.push({ line: opened + 1, endLine: end + 1 });
      }
    }
    instructions.push({ keyword, line: start + 1, endLine: end + 1, argsEndLine: argsEnd + 1 });
  }
  const stages: Structure["stages"] = [];
  for (const ins of instructions) {
    if (ins.keyword === "FROM") stages.push({ line: ins.line, endLine: ins.endLine });
    else if (stages.length) stages[stages.length - 1].endLine = ins.endLine;
  }
  return { roles, instructions, stages, heredocs, escape };
}

/**
 * Where lines fold: each stage from its FROM line, each heredoc from the line that opens it, and an
 * instruction of three lines or more from its first. Keyed by line, from 1, to the last line folded.
 */
export function foldsOf(s: Structure): Map<number, number> {
  const folds = new Map<number, number>();
  const add = (line: number, endLine: number) => endLine > line && folds.set(line, Math.max(endLine, folds.get(line) ?? 0));
  for (const ins of s.instructions) if (ins.argsEndLine - ins.line >= 2) add(ins.line, ins.argsEndLine);
  for (const h of s.heredocs) add(h.line, h.endLine);
  for (const stage of s.stages) add(stage.line, stage.endLine);
  return folds;
}

// ───────────── Format Document ─────────────

/** Words after an instruction's keyword that are keywords too: FROM's AS, and HEALTHCHECK's CMD or NONE. */
const UPPER_AFTER: Record<string, RegExp> = {
  FROM: /^(\s*\S+\s+(?:--\S+\s+)*\S+\s+)(as)(\s+\S)/i,
  HEALTHCHECK: /^(\s*\S+\s+(?:--\S+\s+)*)(cmd|none)(\b)/i,
};

/** Upper-cases an instruction line's keyword, ONBUILD's trigger, FROM's AS and HEALTHCHECK's CMD or NONE. */
function caseKeywords(line: string): string {
  const m = /^(\s*)([A-Za-z]+)/.exec(line);
  if (!m || !INSTRUCTIONS.includes(m[2].toUpperCase())) return line;
  const keyword = m[2].toUpperCase();
  let out = m[1] + keyword + line.slice(m[0].length);
  if (keyword === "ONBUILD") {
    const trigger = /^(\s*ONBUILD\s+)(?=[A-Za-z])/.exec(out);
    if (trigger) out = trigger[1] + caseKeywords(out.slice(trigger[1].length));
  }
  const after = UPPER_AFTER[keyword];
  if (after) out = out.replace(after, (_all, head: string, word: string, tail: string) => head + word.toUpperCase() + tail);
  return out;
}

/**
 * Format Document: instruction keywords in upper case, no trailing spaces, the lines that continue
 * an instruction indented alike (as its first continuation line is, or four spaces), and one line
 * break at the end. Heredoc bodies stay exactly as they are.
 */
export function formatDockerfile(text: string): string {
  if (text === "") return text;
  const lines = text.split("\n");
  if (lines[lines.length - 1] === "") lines.pop();
  const s = scanDockerfile(lines);
  const body = (i: number) => s.roles[i] === "heredoc" || s.roles[i] === "heredocEnd";
  const out = lines.map((line, i) => (body(i) ? line : line.trimEnd()));
  for (const ins of s.instructions) {
    out[ins.line - 1] = caseKeywords(out[ins.line - 1]);
    if (ins.argsEndLine === ins.line) continue;
    const first = out.slice(ins.line, ins.argsEndLine).find((_line, k) => s.roles[ins.line + k] === "continuation") ?? "";
    const indent = /^\s+/.exec(first)?.[0] ?? "    ";
    for (let k = ins.line; k < ins.argsEndLine; k++) {
      if (s.roles[k] === "continuation" || (s.roles[k] === "comment" && out[k] !== "")) out[k] = indent + out[k].trimStart();
    }
  }
  while (out.length && out[out.length - 1] === "" && !body(out.length - 1)) out.pop();
  return out.length ? `${out.join("\n")}\n` : "";
}

// ───────────── Skip This Check ─────────────

/**
 * Adds a BuildKit check to the file's `# check=skip=` directive, or adds the directive after the
 * file's other directives. A check that's already skipped, or `skip=all`, leaves the text as it is.
 */
export function skipCheck(text: string, check: string): string {
  const lines = text.split("\n");
  let i = 0;
  const seen = new Set<string>();
  for (; i < lines.length; i++) {
    const m = DIRECTIVE.exec(lines[i]);
    if (!m || seen.has(m[1].toLowerCase())) break;
    seen.add(m[1].toLowerCase());
    if (m[1].toLowerCase() !== "check") continue;
    const parts = m[2]
      .split(";")
      .map((p) => p.trim())
      .filter(Boolean);
    const at = parts.findIndex((p) => /^skip=/i.test(p));
    if (at >= 0) {
      const names = parts[at]
        .slice(5)
        .split(",")
        .map((n) => n.trim())
        .filter(Boolean);
      if (names.some((n) => n.toLowerCase() === check.toLowerCase() || n.toLowerCase() === "all")) return text;
      parts[at] = `skip=${[...names, check].join(",")}`;
    } else parts.unshift(`skip=${check}`);
    lines[i] = `# check=${parts.join(";")}`;
    return lines.join("\n");
  }
  lines.splice(i, 0, `# check=skip=${check}`);
  return lines.join("\n");
}
