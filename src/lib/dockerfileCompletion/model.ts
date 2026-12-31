/**
 * A Dockerfile as completion reads it: parser directives, each instruction's lines (continuations,
 * comments inside them and heredoc bodies included), stages, and the ARG and ENV each one declares.
 * It follows `src-tauri/src/craft/dockerfile.rs` on what counts as what. Built once per document
 * (CodeMirror's `Text` is immutable), in one pass over the lines.
 */
import type { Text } from "@codemirror/state";

/** What a line is, in `DocModel.kinds`. */
export const Kind = { Blank: 0, Directive: 1, Comment: 2, Instruction: 3, Continuation: 4, Heredoc: 5 } as const;

export interface Instruction {
  /** Upper case: `FROM`, `RUN`. */
  keyword: string;
  /** 1-based, inclusive. */
  line: number;
  endLine: number;
  /** The stage it's in: -1 before the first FROM. */
  stage: number;
  /** Its text without the keyword, continuations joined with spaces and comments left out. */
  args: string;
}

export interface Stage {
  index: number;
  name: string | null;
  /** What it starts from, as written: an image, an earlier stage's name, `scratch` or a variable. */
  base: string;
  line: number;
}

export interface Decl {
  name: string;
  kind: "ARG" | "ENV";
  line: number;
  /** -1 for an ARG before the first FROM, which only FROM lines can use. */
  stage: number;
  /** The default (ARG) or the value (ENV), as written; null for an ARG without a default. */
  value: string | null;
}

export interface Directive {
  name: string;
  value: string;
  line: number;
}

export interface DocModel {
  /** `\` unless an `escape=` directive says `` ` ``. */
  escape: string;
  directives: Directive[];
  /** Each line's `Kind`, by line number - 1. */
  kinds: Uint8Array;
  /** The instruction each line belongs to (an index into `instructions`), or -1. */
  owner: Int32Array;
  instructions: Instruction[];
  stages: Stage[];
  decls: Decl[];
}

const DIRECTIVE = /^#\s*([A-Za-z]+)\s*=\s*(.*?)\s*$/;
const KNOWN_DIRECTIVES = new Set(["syntax", "escape", "check"]);
const HEREDOC = /<<(-?)(["']?)([A-Za-z_][A-Za-z0-9_]*)\2/g;
const NAME = /^[A-Za-z_][A-Za-z0-9_]*$/;

/** Splits on spaces, keeping quoted parts together; quotes stay in the words. */
export function words(text: string): string[] {
  const out: string[] = [];
  let word = "";
  let quote = "";
  for (const ch of text) {
    if (quote) {
      word += ch;
      if (ch === quote) quote = "";
    } else if (ch === '"' || ch === "'") {
      quote = ch;
      word += ch;
    } else if (ch === " " || ch === "\t") {
      if (word) out.push(word);
      word = "";
    } else word += ch;
  }
  if (word) out.push(word);
  return out;
}

const unquote = (s: string) => (s.length >= 2 && (s[0] === '"' || s[0] === "'") && s.at(-1) === s[0] ? s.slice(1, -1) : s);

/** FROM's image and stage name, flags skipped. */
export function parseFrom(args: string): { base: string; name: string | null } {
  const parts = words(args).filter((w) => !w.startsWith("--"));
  const name = parts[1]?.toUpperCase() === "AS" ? (parts[2] ?? null) : null;
  return { base: parts[0] ?? "", name };
}

/** ARG names with their defaults: `ARG A=1 B`. */
function parseArg(args: string): { name: string; value: string | null }[] {
  return words(args).flatMap((w) => {
    const eq = w.indexOf("=");
    const name = eq < 0 ? w : w.slice(0, eq);
    return NAME.test(name) ? [{ name, value: eq < 0 ? null : unquote(w.slice(eq + 1)) }] : [];
  });
}

/** ENV pairs: `ENV A=1 B="two words"`, or the old `ENV A one value`. */
function parseEnv(args: string): { name: string; value: string }[] {
  const parts = words(args);
  if (parts.length && !parts[0].includes("=")) return NAME.test(parts[0]) ? [{ name: parts[0], value: parts.slice(1).join(" ") }] : [];
  return parts.flatMap((w) => {
    const eq = w.indexOf("=");
    const name = w.slice(0, eq);
    return eq > 0 && NAME.test(name) ? [{ name, value: unquote(w.slice(eq + 1)) }] : [];
  });
}

/** Whether `text` ends with the escape character, after trailing spaces: the instruction goes on. */
export function continues(text: string, escape: string): boolean {
  let end = text.length;
  while (end > 0 && (text[end - 1] === " " || text[end - 1] === "\t")) end--;
  return end > 0 && text[end - 1] === escape;
}

const models = new WeakMap<Text, DocModel>();

/** The model of `doc`, built on first use and kept while the document is. */
export function modelOf(doc: Text): DocModel {
  let model = models.get(doc);
  if (!model) {
    model = build(doc);
    models.set(doc, model);
  }
  return model;
}

function build(doc: Text): DocModel {
  const lines = doc.lines;
  const kinds = new Uint8Array(lines);
  const owner = new Int32Array(lines).fill(-1);
  const instructions: Instruction[] = [];
  const stages: Stage[] = [];
  const decls: Decl[] = [];
  const directives: Directive[] = [];
  let escape = "\\";
  let inDirectives = true;
  let current = -1;
  let continuing = false;
  let parts: string[] = [];
  const heredocs: { word: string; tabs: boolean }[] = [];

  const finish = (endLine: number) => {
    const instr = instructions[current];
    instr.endLine = endLine;
    instr.args = parts.join(" ").trim();
    if (instr.keyword === "FROM") {
      const { base, name } = parseFrom(instr.args);
      stages.push({ index: stages.length, name, base, line: instr.line });
      instr.stage = stages.length - 1;
    } else if (instr.keyword === "ARG") {
      for (const a of parseArg(instr.args)) decls.push({ name: a.name, kind: "ARG", line: instr.line, stage: instr.stage, value: a.value });
    } else if (instr.keyword === "ENV") {
      for (const e of parseEnv(instr.args)) decls.push({ name: e.name, kind: "ENV", line: instr.line, stage: instr.stage, value: e.value });
    }
    parts = [];
    continuing = false;
  };

  const scanHeredocs = (text: string, keyword: string) => {
    if (keyword !== "RUN" && keyword !== "COPY" && keyword !== "ADD") return;
    HEREDOC.lastIndex = 0;
    for (let m = HEREDOC.exec(text); m; m = HEREDOC.exec(text)) heredocs.push({ word: m[3], tabs: m[1] === "-" });
  };

  const iter = doc.iterLines();
  for (let n = 1; n <= lines; n++) {
    const text = iter.next().value as string;
    const i = n - 1;
    if (heredocs.length) {
      kinds[i] = Kind.Heredoc;
      owner[i] = current;
      if ((heredocs[0].tabs ? text.replace(/^\t+/, "") : text) === heredocs[0].word) {
        heredocs.shift();
        if (!heredocs.length && !continuing) finish(n);
      }
      continue;
    }
    const trimmed = text.trim();
    if (inDirectives) {
      const m = DIRECTIVE.exec(text);
      const name = m?.[1].toLowerCase();
      if (m && name && KNOWN_DIRECTIVES.has(name) && !directives.some((d) => d.name === name)) {
        directives.push({ name, value: m[2], line: n });
        if (name === "escape" && (m[2] === "`" || m[2] === "\\")) escape = m[2];
        kinds[i] = Kind.Directive;
        continue;
      }
      inDirectives = false;
    }
    if (continuing) {
      owner[i] = current;
      if (!trimmed) {
        kinds[i] = Kind.Blank;
        continue;
      }
      if (trimmed.startsWith("#")) {
        kinds[i] = Kind.Comment;
        continue;
      }
      kinds[i] = Kind.Continuation;
      const goesOn = continues(text, escape);
      parts.push(goesOn ? text.trimEnd().slice(0, -1) : text);
      scanHeredocs(text, instructions[current].keyword);
      if (!goesOn) {
        continuing = false;
        if (!heredocs.length) finish(n);
      }
      continue;
    }
    if (!trimmed) {
      kinds[i] = Kind.Blank;
      continue;
    }
    if (trimmed.startsWith("#")) {
      kinds[i] = Kind.Comment;
      continue;
    }
    const lead = text.length - text.trimStart().length;
    const space = trimmed.search(/\s/);
    const keyword = (space < 0 ? trimmed : trimmed.slice(0, space)).toUpperCase();
    const rest = space < 0 ? "" : text.slice(lead + space);
    current = instructions.length;
    instructions.push({ keyword, line: n, endLine: n, stage: stages.length - 1, args: "" });
    kinds[i] = Kind.Instruction;
    owner[i] = current;
    continuing = continues(text, escape);
    parts.push(continuing ? rest.trimEnd().slice(0, -1) : rest);
    scanHeredocs(text, keyword);
    if (!continuing && !heredocs.length) finish(n);
  }
  if (current >= 0 && (continuing || heredocs.length)) finish(lines);
  return { escape, directives, kinds, owner, instructions, stages, decls };
}

/** The stage a line is in: -1 before the first FROM. A FROM line belongs to the stage it starts. */
export function stageAt(model: DocModel, line: number): number {
  let stage = -1;
  for (const s of model.stages) {
    if (s.line > line) break;
    stage = s.index;
  }
  return stage;
}

/** The stage a stage starts from, when its base names an earlier one. */
function parentOf(model: DocModel, stage: Stage): Stage | undefined {
  const named = stage.base.toLowerCase();
  return model.stages.find((p) => p.index < stage.index && p.name?.toLowerCase() === named);
}

/** The image a stage ends up on, following stages that start from earlier stages. */
export function baseImageOf(model: DocModel, stage: number): string | null {
  let s: Stage | undefined = model.stages[stage];
  for (let hops = 0; s && hops <= model.stages.length; hops++) {
    const parent = parentOf(model, s);
    if (!parent) return s.base || null;
    s = parent;
  }
  return null;
}

/** The ARG and ENV a line can use, nearest declaration first. */
export function declsInScope(model: DocModel, line: number): Decl[] {
  const stage = stageAt(model, line);
  const owner = model.owner[line - 1] ?? -1;
  const instr = owner >= 0 ? model.instructions[owner] : null;
  const before = instr?.line ?? line;
  const seen = new Set<string>();
  const out: Decl[] = [];
  const add = (d: Decl) => {
    if (seen.has(d.name)) return;
    seen.add(d.name);
    out.push(d);
  };
  if (instr?.keyword === "FROM" || stage < 0) {
    for (let i = model.decls.length - 1; i >= 0; i--) {
      const d = model.decls[i];
      if (d.line < before && d.stage === -1) add(d);
    }
    return out;
  }
  // ENV carries into stages built on this one; an ARG stays in its own stage.
  const chain = new Set<number>([stage]);
  for (let s = parentOf(model, model.stages[stage]); s && !chain.has(s.index); s = parentOf(model, s)) chain.add(s.index);
  for (let i = model.decls.length - 1; i >= 0; i--) {
    const d = model.decls[i];
    if (d.line < before && (d.stage === stage || (d.kind === "ENV" && chain.has(d.stage)))) add(d);
  }
  return out;
}
