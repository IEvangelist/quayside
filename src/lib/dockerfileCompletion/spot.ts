/**
 * What completes at a position in a Dockerfile: an instruction, a parser directive, a flag or its
 * value, a variable, an image, tag or digest, a path in the build folder, and the few instruction
 * arguments with a known set of values. Reads the document model, so it costs one pass over the
 * file the first time and a look at the current instruction after that.
 */
import type { EditorState } from "@codemirror/state";
import { continues, Kind, modelOf, words, type DocModel } from "./model";

export type Spot =
  /** The start of an instruction. `empty` when the file has no instructions yet; `onbuild` after ONBUILD. */
  | { kind: "keyword"; from: number; typed: string; empty: boolean; onbuild: boolean }
  | { kind: "directive"; from: number; typed: string }
  | { kind: "syntax" | "escape" | "checkOption" | "checkError"; from: number; typed: string }
  | { kind: "checkName"; from: number; typed: string; used: string[] }
  | { kind: "flag"; from: number; typed: string; keyword: string; used: string[] }
  | { kind: "flagValue"; from: number; typed: string; keyword: string; flag: string }
  | { kind: "mountKey"; from: number; typed: string; used: string[]; type: string | null }
  | { kind: "mountValue"; from: number; typed: string; key: string; type: string | null }
  | { kind: "variable"; from: number; typed: string; braced: boolean; line: number }
  /** An image name. `where` says what else fits: stages on FROM and `--from=`. */
  | { kind: "image"; from: number; typed: string; where: "from" | "copyFrom" | "mountFrom"; line: number }
  | { kind: "tag"; from: number; typed: string; repository: string }
  | { kind: "digest"; from: number; typed: string; reference: string }
  | { kind: "as"; from: number; typed: string }
  | { kind: "path"; from: number; typed: string; dir: string }
  | { kind: "protocol"; from: number; typed: string }
  | { kind: "user" | "signal" | "healthcheck"; from: number; typed: string; line: number }
  | { kind: "shell"; from: number; typed: string; line: number }
  | { kind: "argName"; from: number; typed: string; line: number };

/** A tag's colon, as opposed to a registry's port: after the last `/`, or anywhere in a name that isn't a host. */
function tagColon(ref: string): number {
  const colon = ref.lastIndexOf(":");
  if (colon < 0 || colon < ref.lastIndexOf("/")) return -1;
  if (!ref.includes("/") && /^(localhost|[^:]*\.[^:]*)$/.test(ref.slice(0, colon)) && /^\d*$/.test(ref.slice(colon + 1))) return -1;
  return colon;
}

function imageSpot(typed: string, from: number, where: "from" | "copyFrom" | "mountFrom", line: number): Spot | null {
  if (typed.includes("$")) return null;
  const at = typed.indexOf("@");
  if (at >= 0) return { kind: "digest", from: from + at + 1, typed: typed.slice(at + 1), reference: typed.slice(0, at) };
  const colon = tagColon(typed);
  if (colon >= 0) return { kind: "tag", from: from + colon + 1, typed: typed.slice(colon + 1), repository: typed.slice(0, colon) };
  return { kind: "image", from, typed, where, line };
}

function directiveSpot(before: string, pos: number): Spot | null {
  let m = /^#\s*([A-Za-z]*)$/.exec(before);
  if (m) return { kind: "directive", from: pos - m[1].length, typed: m[1] };
  m = /^#\s*syntax\s*=\s*(\S*)$/i.exec(before);
  if (m) return { kind: "syntax", from: pos - m[1].length, typed: m[1] };
  m = /^#\s*escape\s*=\s*(\S*)$/i.exec(before);
  if (m) return { kind: "escape", from: pos - m[1].length, typed: m[1] };
  m = /^#\s*check\s*=(.*)$/i.exec(before);
  if (!m) return null;
  const option = m[1].split(";").at(-1)!.trimStart();
  const skip = /^skip\s*=(.*)$/i.exec(option);
  if (skip) {
    const names = skip[1].split(",");
    const typed = names.at(-1)!.trimStart();
    return { kind: "checkName", from: pos - typed.length, typed, used: names.slice(0, -1).map((n) => n.trim()) };
  }
  const error = /^error\s*=\s*(\w*)$/i.exec(option);
  if (error) return { kind: "checkError", from: pos - error[1].length, typed: error[1] };
  return /^[A-Za-z]*$/.test(option) ? { kind: "checkOption", from: pos - option.length, typed: option } : null;
}

/** The instruction's text from its first line up to `pos`, continuations joined and comments left out. */
function instructionText(state: EditorState, model: DocModel, first: number, line: number, before: string): string {
  let text = "";
  for (let n = first; n < line; n++) {
    const kind = model.kinds[n - 1];
    if (kind === Kind.Comment || kind === Kind.Blank) continue;
    const t = state.doc.line(n).text;
    text += `${continues(t, model.escape) ? t.trimEnd().slice(0, -1) : t} `;
  }
  return text + before;
}

/** What completes at `pos`, or null when nothing does. */
export function spotAt(state: EditorState, pos: number): Spot | null {
  const model = modelOf(state.doc);
  const line = state.doc.lineAt(pos);
  const n = line.number;
  const before = line.text.slice(0, pos - line.from);
  const kind = model.kinds[n - 1];

  // `$NAME` and `${NAME}` complete wherever a value goes, heredoc bodies included; an escaped `$` is a dollar sign.
  const variable = /\$(\{?)([A-Za-z_][A-Za-z0-9_]*)?$/.exec(before);
  if (variable && before[variable.index - 1] !== model.escape && kind !== Kind.Comment && kind !== Kind.Directive) {
    const typed = variable[2] ?? "";
    return { kind: "variable", from: pos - typed.length, typed, braced: variable[1] === "{", line: n };
  }

  const trimmed = before.trimStart();
  if (trimmed.startsWith("#")) {
    // A parser directive counts only above every comment, blank line and instruction.
    for (let i = 0; i < n - 1; i++) if (model.kinds[i] !== Kind.Directive) return null;
    return directiveSpot(trimmed, pos);
  }
  if (kind === Kind.Heredoc || kind === Kind.Comment) return null;

  const owner = model.owner[n - 1];
  const first = owner >= 0 ? model.instructions[owner].line : n;
  const startsHere = owner < 0 || first === n;
  const empty = model.instructions.length - (owner >= 0 ? 1 : 0) === 0;
  if (startsHere && /^\s*[A-Za-z]*$/.test(before)) return { kind: "keyword", from: pos - trimmed.length, typed: trimmed, empty, onbuild: false };

  const text = instructionText(state, model, first, n, before);
  const all = words(text);
  const cur = /\s$/.test(text) ? "" : (all.pop() ?? "");
  if (cur.length > before.length) return null;
  const from = pos - cur.length;
  let keyword = all[0]?.toUpperCase() ?? "";
  let args = all.slice(1);
  if (keyword === "ONBUILD") {
    if (!args.length) return /^[A-Za-z]*$/.test(cur) ? { kind: "keyword", from, typed: cur, empty: false, onbuild: true } : null;
    keyword = args[0].toUpperCase();
    args = args.slice(1);
  }
  const flags = [];
  for (const a of args) {
    if (!a.startsWith("--")) break;
    flags.push(a);
  }
  const positional = args.length - flags.length;
  const flagName = (f: string) => f.slice(2).split("=")[0].toLowerCase();

  if (cur.startsWith("-") && positional === 0) {
    const eq = cur.indexOf("=");
    if (eq < 0) return { kind: "flag", from, typed: cur, keyword, used: flags.map(flagName) };
    const name = cur.slice(2, eq).toLowerCase();
    const value = cur.slice(eq + 1);
    if (name === "mount") {
      const segments = value.split(",");
      const last = segments.at(-1)!;
      const pairs = segments.slice(0, -1).map((s) => s.split("="));
      const type = pairs.find(([k]) => k === "type")?.[1] ?? null;
      const keq = last.indexOf("=");
      if (keq < 0) return { kind: "mountKey", from: pos - last.length, typed: last, used: pairs.map(([k]) => k), type };
      const key = last.slice(0, keq);
      const typed = last.slice(keq + 1);
      if (key === "from") return imageSpot(typed, pos - typed.length, "mountFrom", n);
      return { kind: "mountValue", from: pos - typed.length, typed, key, type };
    }
    if (name === "from" && (keyword === "COPY" || keyword === "ADD")) return imageSpot(value, from + eq + 1, "copyFrom", n);
    return { kind: "flagValue", from: from + eq + 1, typed: value, keyword, flag: name };
  }

  switch (keyword) {
    case "FROM":
      if (positional === 0) return imageSpot(cur, from, "from", n);
      if (positional === 1 && /^[Aa]?[Ss]?$/.test(cur)) return { kind: "as", from, typed: cur };
      return null;
    case "COPY":
    case "ADD": {
      if (flags.some((f) => flagName(f) === "from")) return null;
      if (/^(\/|\$|\[|["']?(https?|git)[:@])/i.test(cur) || cur.includes("://")) return null;
      const slash = cur.lastIndexOf("/");
      return { kind: "path", from: from + slash + 1, typed: cur.slice(slash + 1), dir: slash < 0 ? "" : cur.slice(0, slash) };
    }
    case "USER":
    case "STOPSIGNAL":
      return positional === 0 ? { kind: keyword === "USER" ? "user" : "signal", from, typed: cur, line: n } : null;
    case "HEALTHCHECK":
      return positional === 0 && /^[A-Za-z]*$/.test(cur) ? { kind: "healthcheck", from, typed: cur, line: n } : null;
    case "SHELL": {
      // The JSON array has spaces in it, so everything after SHELL is what's typed.
      const typed = text.replace(/^\s*\S+\s*/, "");
      return typed.length <= before.length && !typed.includes("]") ? { kind: "shell", from: pos - typed.length, typed, line: n } : null;
    }
    case "EXPOSE": {
      const m = /^\d+(?:-\d+)?\/([A-Za-z]*)$/.exec(cur);
      return m ? { kind: "protocol", from: pos - m[1].length, typed: m[1] } : null;
    }
    case "ARG":
      return !cur.includes("=") && /^[A-Za-z_0-9]*$/.test(cur) ? { kind: "argName", from, typed: cur, line: n } : null;
    default:
      return null;
  }
}
