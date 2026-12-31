import { foldService, HighlightStyle, LanguageSupport, StreamLanguage, syntaxHighlighting, type StreamParser, type StringStream } from "@codemirror/language";
import type { Text } from "@codemirror/state";
import { Tag, tags } from "@lezer/highlight";
import { DIRECTIVE, INSTRUCTIONS, foldsOf, scanDockerfile, type Structure } from "./structure";

/**
 * Dockerfile highlighting for the editor (docs/specs/dockerfile-editor.md, "Language"), reading
 * lines as BuildKit does: parser directives only at the top, `# escape=` and its continuations,
 * comments, instructions in any case, flags and their values, FROM's image as name, tag and digest,
 * stage names, variables, strings, exec form's JSON, and heredocs with their bodies.
 *
 * The token names are the syntax tree's node names too, so completion can ask what's at the cursor:
 * `syntaxTree(state).resolveInner(pos, -1).name` is `image`, `imageTag`, `flag`, `variableName` and so on.
 */
export const dockerfileTags = {
  instruction: Tag.define(tags.keyword),
  directive: Tag.define(tags.processingInstruction),
  directiveValue: Tag.define(tags.string),
  flag: Tag.define(tags.attributeName),
  flagValue: Tag.define(tags.attributeValue),
  image: Tag.define(tags.typeName),
  imageTag: Tag.define(tags.literal),
  digest: Tag.define(tags.literal),
  stage: Tag.define(tags.labelName),
  key: Tag.define(tags.propertyName),
  heredoc: Tag.define(tags.processingInstruction),
  heredocBody: Tag.define(tags.content),
};

const tokenTable = {
  ...dockerfileTags,
  comment: tags.comment,
  keyword: tags.keyword,
  variableName: tags.variableName,
  string: tags.string,
  operator: tags.operator,
  bracket: tags.squareBracket,
  escape: tags.escape,
  number: tags.number,
};

export type DockerfileToken = keyof typeof tokenTable;

interface Heredoc {
  name: string;
  strip: boolean;
  quoted: boolean;
}

interface DockerfileState {
  escape: string;
  /** Still at the top of the file, where parser directives can be. */
  top: boolean;
  directives: string[];
  /** The instruction being read, upper case. */
  instruction: string;
  /** The last instruction line ended with the escape character, so the instruction goes on. */
  open: boolean;
  /** Where in the line the reader is. */
  part: "keyword" | "flags" | "args" | "json" | "directive" | "body";
  /** A flag whose value comes next, lower case. */
  flag: string;
  /** FROM: the image's name, tag and digest, then AS and the stage's name. */
  from: "image" | "tag" | "digest" | "as" | "name" | "done";
  /** FROM: part of the image has been read, so whitespace ends it. */
  seen: boolean;
  /** ENV, ARG and LABEL: a name next, `=`, then its value; `legacy` is `ENV NAME value`. */
  pair: "key" | "eq" | "value" | "legacy";
  /** Arguments read so far, to know where exec form's JSON can start. */
  args: number;
  /** Heredocs the instruction opened, read after its last line. */
  heredocs: Heredoc[];
  /** The heredoc whose body this line is in. */
  body: Heredoc | null;
  /** Stage names so far, lower case. */
  stages: string[];
  /** The last line's indentation, and whether it was its instruction's first line, for Enter. */
  indent: number;
  first: boolean;
}

const FLAGGED = new Set(["FROM", "RUN", "COPY", "ADD", "HEALTHCHECK"]);
const EXEC = new Set(["RUN", "CMD", "ENTRYPOINT", "SHELL", "VOLUME", "ADD", "COPY", "HEALTHCHECK"]);
const PAIRS = new Set(["ENV", "ARG", "LABEL"]);
const HEREDOCS = new Set(["RUN", "COPY", "ADD"]);
const KNOWN = new Set(INSTRUCTIONS);
/** Matches no character, for reading to whitespace or the line's escape. */
const NEVER = /(?!)/;

/** The escape character ends the line, with only spaces after it. */
const atLineEscape = (stream: StringStream, s: DockerfileState) => stream.peek() === s.escape && /^\s*$/.test(stream.string.slice(stream.pos + 1));

/** Reads up to a stop character, whitespace or the line's escape. */
function eatUntil(stream: StringStream, s: DockerfileState, stop: RegExp) {
  const start = stream.pos;
  while (!stream.eol()) {
    const ch = stream.peek()!;
    if (/\s/.test(ch) || stop.test(ch) || atLineEscape(stream, s)) break;
    stream.next();
  }
  return stream.pos > start;
}

/** `$NAME` or `${NAME:-default}`; anything else after `$` isn't a variable. */
function variable(stream: StringStream): DockerfileToken | null {
  if (stream.match(/^\$\{[^}\s]*\}?/) || stream.match(/^\$[A-Za-z_]\w*/)) return "variableName";
  stream.next();
  return null;
}

/** A quoted string, to its closing quote or the end of the line. */
function quoted(stream: StringStream, s: DockerfileState): DockerfileToken {
  const quote = stream.next()!;
  while (!stream.eol()) {
    if (atLineEscape(stream, s)) break;
    const ch = stream.next()!;
    if (ch === quote) break;
    if (ch === "\\" && quote === '"') stream.next();
  }
  return "string";
}

function fromToken(stream: StringStream, s: DockerfileState): DockerfileToken | null {
  const ch = stream.peek()!;
  if (s.from === "image" || s.from === "tag" || s.from === "digest") {
    s.seen = true;
    if (ch === "$") return variable(stream);
    if (ch === "@" && s.from !== "digest") {
      s.from = "digest";
      stream.next();
      eatUntil(stream, s, /\$/);
      return "digest";
    }
    if (ch === ":" && s.from === "image") {
      s.from = "tag";
      stream.next();
      eatUntil(stream, s, /[@$]/);
      return "imageTag";
    }
    if (s.from === "image") {
      // A registry's port (`localhost:5000/app`) is part of the name; the tag's colon comes after the last slash.
      const word = /^\S*/.exec(stream.string.slice(stream.pos))![0];
      const str = stream.string;
      let end = stream.pos;
      while (end < str.length && !/[\s@$]/.test(str[end]) && !(str[end] === ":" && !/^:\d+\//.test(str.slice(end))) && !(str[end] === s.escape && /^\s*$/.test(str.slice(end + 1)))) end++;
      stream.pos = Math.max(end, stream.pos + 1);
      return s.stages.includes(word.toLowerCase()) ? "stage" : "image";
    }
    eatUntil(stream, s, s.from === "tag" ? /[@$]/ : /\$/);
    return s.from === "tag" ? "imageTag" : "digest";
  }
  if (s.from === "as") {
    if (stream.match(/^as(?=\s|$)/i)) {
      s.from = "name";
      return "keyword";
    }
    s.from = "done";
  }
  if (s.from === "name") {
    s.from = "done";
    const start = stream.pos;
    if (eatUntil(stream, s, NEVER)) {
      s.stages.push(stream.string.slice(start, stream.pos).toLowerCase());
      return "stage";
    }
  }
  if (!eatUntil(stream, s, NEVER)) stream.next();
  return null;
}

function pairToken(stream: StringStream, s: DockerfileState): DockerfileToken | null {
  const ch = stream.peek()!;
  if (s.pair === "key") {
    if (ch === '"' || ch === "'") {
      quoted(stream, s);
      s.pair = "eq";
      return "key";
    }
    if (eatUntil(stream, s, /[=$"']/)) {
      if (stream.peek() === "=") s.pair = "eq";
      else if (s.instruction === "ENV") s.pair = "legacy";
      return "key";
    }
  }
  if (s.pair === "eq" && stream.eat("=")) {
    s.pair = "value";
    return "operator";
  }
  if (ch === '"' || ch === "'") return quoted(stream, s);
  if (ch === "$") return variable(stream);
  if (!eatUntil(stream, s, /[$"']/)) stream.next();
  return null;
}

function argsToken(stream: StringStream, s: DockerfileState): DockerfileToken | null {
  const ch = stream.peek()!;
  if (s.instruction === "FROM") return fromToken(stream, s);
  if (PAIRS.has(s.instruction)) return pairToken(stream, s);
  if (ch === "[" && s.args === 0 && EXEC.has(s.instruction)) {
    s.part = "json";
    stream.next();
    return "bracket";
  }
  s.args++;
  if (s.instruction === "HEALTHCHECK" && s.args === 1 && stream.match(/^(cmd|none)(?=\s|$)/i)) {
    s.args = 0;
    return "keyword";
  }
  if (ch === '"' || ch === "'") return quoted(stream, s);
  if (ch === "$") return variable(stream);
  if (ch === s.escape && stream.string[stream.pos + 1] === "$") {
    stream.pos += 2;
    return null;
  }
  if (HEREDOCS.has(s.instruction)) {
    const m = stream.match(/^<<(-?)(["']?)([A-Za-z0-9_]+)\2/) as RegExpMatchArray | null;
    if (m) {
      s.heredocs.push({ name: m[3], strip: m[1] === "-", quoted: m[2] !== "" });
      return "heredoc";
    }
  }
  if (s.instruction === "EXPOSE") {
    if (stream.match(/^\d+(-\d+)?/)) return "number";
    if (stream.match(/^\/(tcp|udp|sctp)\b/i)) return "keyword";
  }
  if (stream.match(/^(&&|\|\||[|;])/)) return "operator";
  if (!eatUntil(stream, s, /["'$<|&;]/)) stream.next();
  return null;
}

function jsonToken(stream: StringStream, s: DockerfileState): DockerfileToken | null {
  const ch = stream.next()!;
  if (ch === "]") {
    s.part = "args";
    s.args = 1;
    return "bracket";
  }
  if (ch === "[" || ch === ",") return "bracket";
  if (ch === '"') {
    stream.backUp(1);
    return quoted(stream, s);
  }
  eatUntil(stream, s, /[\],"]/);
  return null;
}

function bodyToken(stream: StringStream, s: DockerfileState): DockerfileToken | null {
  if (!s.body?.quoted && stream.peek() === "$") return variable(stream);
  if (s.body?.quoted) stream.skipToEnd();
  else if (!stream.skipTo("$")) stream.skipToEnd();
  return "heredocBody";
}

/** The start of a line decides what it is: a heredoc's body, a directive, a comment, a continuation or a new instruction. */
function lineStart(stream: StringStream, s: DockerfileState): DockerfileToken | null | undefined {
  s.indent = stream.indentation();
  if (!s.body && !s.open && s.heredocs.length) s.body = s.heredocs.shift()!;
  if (s.body) {
    const line = s.body.strip ? stream.string.replace(/^\t+/, "") : stream.string;
    if (line === s.body.name) {
      stream.skipToEnd();
      s.body = null;
      return "heredoc";
    }
    s.part = "body";
    return undefined;
  }
  if (stream.string.trim() === "") {
    s.top = false;
    stream.skipToEnd();
    return null;
  }
  if (s.top) {
    const m = DIRECTIVE.exec(stream.string);
    if (m && !s.directives.includes(m[1].toLowerCase())) {
      const name = m[1].toLowerCase();
      s.directives.push(name);
      if (name === "escape" && (m[2] === "\\" || m[2] === "`")) s.escape = m[2];
      stream.match(/^\s*#\s*[A-Za-z0-9_]+\s*/);
      s.part = "directive";
      return "directive";
    }
    s.top = false;
  }
  if (stream.string.trimStart().startsWith("#")) {
    stream.skipToEnd();
    return "comment";
  }
  if (s.open) {
    s.open = false;
    s.first = false;
    s.flag = "";
    return undefined;
  }
  s.instruction = "";
  s.part = "keyword";
  s.flag = "";
  s.from = "image";
  s.seen = false;
  s.pair = "key";
  s.args = 0;
  s.first = true;
  return undefined;
}

export const dockerfileParser: StreamParser<DockerfileState> = {
  name: "dockerfile",
  startState: () => ({
    escape: "\\",
    top: true,
    directives: [],
    instruction: "",
    open: false,
    part: "keyword",
    flag: "",
    from: "image",
    seen: false,
    pair: "key",
    args: 0,
    heredocs: [],
    body: null,
    stages: [],
    indent: 0,
    first: false,
  }),
  copyState: (s) => ({ ...s, directives: [...s.directives], heredocs: [...s.heredocs], stages: [...s.stages] }),
  token(stream, s) {
    if (stream.sol()) {
      const decided = lineStart(stream, s);
      if (decided !== undefined) return decided;
    }
    if (s.part === "body") return bodyToken(stream, s);
    if (s.part === "directive") {
      if (stream.eat("=")) return "operator";
      stream.skipToEnd();
      return "directiveValue";
    }
    if (atLineEscape(stream, s)) {
      stream.skipToEnd();
      s.open = true;
      return "escape";
    }
    if (stream.eatSpace()) {
      if (s.instruction === "FROM" && s.part === "args" && s.seen && (s.from === "image" || s.from === "tag" || s.from === "digest")) s.from = "as";
      if (s.pair === "value") s.pair = "key";
      s.flag = "";
      return null;
    }
    if (s.part === "keyword") {
      const word = stream.match(/^[A-Za-z]+/) as RegExpMatchArray | null;
      if (!word) {
        s.part = "args";
        return argsToken(stream, s);
      }
      const keyword = word[0].toUpperCase();
      const trigger = s.instruction === "ONBUILD";
      s.instruction = keyword;
      s.part = keyword === "ONBUILD" && !trigger ? "keyword" : FLAGGED.has(keyword) ? "flags" : "args";
      return KNOWN.has(keyword) ? "instruction" : null;
    }
    if (s.part === "json") return jsonToken(stream, s);
    if (s.part === "flags") {
      if (s.flag) {
        if (stream.eat("=")) return "operator";
        const ch = stream.peek()!;
        if (ch === '"' || ch === "'") return quoted(stream, s);
        if (ch === "$") return variable(stream);
        const start = stream.pos;
        if (!eatUntil(stream, s, /[$"']/)) stream.next();
        const value = stream.string.slice(start, stream.pos).toLowerCase();
        return s.flag === "from" && (s.stages.includes(value) || /^\d+$/.test(value)) ? "stage" : "flagValue";
      }
      const flag = stream.match(/^--[A-Za-z][\w-]*/) as RegExpMatchArray | null;
      if (flag) {
        s.flag = stream.peek() === "=" ? flag[0].slice(2).toLowerCase() : "";
        return "flag";
      }
      s.part = "args";
    }
    return argsToken(stream, s);
  },
  blankLine(s) {
    s.top = false;
    if (!s.body && !s.open && s.heredocs.length) s.body = s.heredocs.shift()!;
  },
  indent(s, _textAfter, cx) {
    if (s.body) return null;
    if (s.open) return s.first ? s.indent + cx.unit : s.indent;
    return 0;
  },
  languageData: { commentTokens: { line: "#" } },
  tokenTable,
};

export const dockerfileLanguage = StreamLanguage.define(dockerfileParser);

/** Classes for each token, styled in app.css from the design tokens, as the read-only views color them. */
export const dockerfileHighlight = HighlightStyle.define([
  { tag: dockerfileTags.instruction, class: "cm-df-instruction" },
  { tag: tags.keyword, class: "cm-df-keyword" },
  { tag: tags.comment, class: "cm-df-comment" },
  { tag: dockerfileTags.directive, class: "cm-df-directive" },
  { tag: dockerfileTags.directiveValue, class: "cm-df-string" },
  { tag: dockerfileTags.flag, class: "cm-df-flag" },
  { tag: dockerfileTags.flagValue, class: "cm-df-flag-value" },
  { tag: dockerfileTags.image, class: "cm-df-image" },
  { tag: dockerfileTags.imageTag, class: "cm-df-image-tag" },
  { tag: dockerfileTags.digest, class: "cm-df-digest" },
  { tag: dockerfileTags.stage, class: "cm-df-stage" },
  { tag: dockerfileTags.key, class: "cm-df-key" },
  { tag: dockerfileTags.heredoc, class: "cm-df-heredoc" },
  { tag: dockerfileTags.heredocBody, class: "cm-df-heredoc-body" },
  { tag: tags.variableName, class: "cm-df-variable" },
  { tag: tags.string, class: "cm-df-string" },
  { tag: tags.operator, class: "cm-df-punctuation" },
  { tag: tags.squareBracket, class: "cm-df-punctuation" },
  { tag: tags.escape, class: "cm-df-punctuation" },
  { tag: tags.number, class: "cm-df-number" },
]);

const structures = new WeakMap<Text, Structure>();

/** The lines' structure for a document, read once per version of it. */
export function structureOf(doc: Text): Structure {
  let s = structures.get(doc);
  if (!s) {
    const lines: string[] = [];
    for (const line of doc.iterLines()) lines.push(line);
    s = scanDockerfile(lines);
    structures.set(doc, s);
  }
  return s;
}

const foldsByDoc = new WeakMap<Text, Map<number, number>>();

/** Each stage folds from its FROM line, each heredoc from the line that opens it, and a long instruction from its first line. */
export const dockerfileFolding = foldService.of((state, lineStart) => {
  let folds = foldsByDoc.get(state.doc);
  if (!folds) foldsByDoc.set(state.doc, (folds = foldsOf(structureOf(state.doc))));
  const line = state.doc.lineAt(lineStart);
  const end = folds.get(line.number);
  return end && end <= state.doc.lines ? { from: line.to, to: state.doc.line(end).to } : null;
});

/** Dockerfile highlighting, folding and comment toggling. */
export function dockerfile() {
  return new LanguageSupport(dockerfileLanguage, [syntaxHighlighting(dockerfileHighlight), dockerfileFolding]);
}
