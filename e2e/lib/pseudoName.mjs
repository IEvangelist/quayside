// In the pseudo-locale each message is accented, in brackets, with filler words after it
// (src/lib/pseudo.ts). A step that names a control in English finds it through a name that matches
// either form, so the same steps run in every mode.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const source = readFileSync(fileURLToPath(new URL("../../src/lib/pseudo.ts", import.meta.url)), "utf8");
const table = source.slice(source.indexOf("const ACCENTED"), source.indexOf("};", source.indexOf("const ACCENTED")));
const ACCENTED = Object.fromEntries([...table.matchAll(/\b([A-Za-z]): "([^"]+)"/g)].map((m) => [m[1], m[2]]));
// Only the filler starts with this letter, so a name ends where it starts. A message inside another
// opens with more than one bracket, so any number of them may lead or close a name, and a space
// may follow them where the message starts in an element that isn't inline.
const FILLER_START = source.match(/const FILLER = "([^"]*)"/)[1].trimStart()[0];
const PAD = `(?:\\s${FILLER_START}[^\\]]*)?\\]*$`;
const ACCENTS = [...new Set(Object.values(ACCENTED))].join("") + FILLER_START;
const WORD = `\\w${ACCENTS}`;

const escape = (text) => text.replace(/[.*+?^${}()|[\]\\/]/g, "\\$&");

function letter(c, anyCase) {
  const forms = anyCase ? [c.toLowerCase(), c.toUpperCase()] : [c];
  return `[${[...new Set(forms.flatMap((f) => [f, ACCENTED[f]]).filter(Boolean))].join("")}]`;
}

/** A class's own text, with the accented forms of its letters, its ranges' letters and \w added. */
function classBody(body, anyCase) {
  let extra = "";
  for (let i = 0; i < body.length; i++) {
    if (body[i] === "\\") {
      if (body[i + 1] === "w") extra += ACCENTS;
      i++;
      continue;
    }
    if (!/[A-Za-z]/.test(body[i])) continue;
    const to = body[i + 1] === "-" && /[A-Za-z]/.test(body[i + 2] ?? "") ? body[i + 2] : body[i];
    for (let code = body.charCodeAt(i); code <= to.charCodeAt(0); code++) {
      const c = String.fromCharCode(code);
      for (const f of anyCase ? [c.toLowerCase(), c.toUpperCase()] : [c]) extra += ACCENTED[f] ?? "";
    }
    if (to !== body[i]) i += 2;
  }
  return body + [...new Set(extra)].join("");
}

/** A RegExp whose letters, classes, \w and \b match accented text too; group names stay as they are. */
function pseudoRegExp(re) {
  const src = re.source;
  const anyCase = re.flags.includes("i");
  let out = "";
  for (let i = 0; i < src.length; i++) {
    const c = src[i];
    if (c === "\\") {
      const next = src[i + 1] ?? "";
      let end = i + 2;
      if (next === "w") out += `[${WORD}]`;
      else if (next === "W") out += `[^${WORD}]`;
      else if (next === "b") out += `(?:(?<![${WORD}])(?=[${WORD}])|(?<=[${WORD}])(?![${WORD}]))`;
      else {
        if ("pPuk".includes(next) && (src[end] === "{" || src[end] === "<")) end = src.indexOf(src[end] === "{" ? "}" : ">", end) + 1;
        else if (next === "u") end = i + 6;
        else if (next === "x") end = i + 4;
        else if (next === "c") end = i + 3;
        out += src.slice(i, end);
      }
      i = end - 1;
    } else if (c === "[") {
      let start = i + 1;
      if (src[start] === "^") start++;
      let end = start;
      if (src[end] === "]") end++;
      while (end < src.length && src[end] !== "]") end += src[end] === "\\" ? 2 : 1;
      out += src.slice(i, start) + classBody(src.slice(start, end), anyCase) + "]";
      i = end;
    } else if (c === "(" && src.startsWith("?<", i + 1) && /[A-Za-z]/.test(src[i + 3] ?? "")) {
      const end = src.indexOf(">", i) + 1;
      out += src.slice(i, end);
      i = end - 1;
    } else if (c === "^") out += "^\\[*\\s*";
    else if (c === "$") out += PAD;
    else if (/[A-Za-z]/.test(c)) out += letter(c, anyCase);
    else out += c;
  }
  return new RegExp(out, re.flags);
}

/**
 * A CSS selector ending in `:has-text("…")`, split into the selector before it and its text, so the
 * text can be matched in the pseudo-locale too. Null for any other selector.
 */
export function hasTextParts(selector) {
  const m = selector.match(/^(.+?):has-text\("((?:[^"\\]|\\.)*)"\)$/);
  return m ? [m[1], JSON.parse(`"${m[2]}"`)] : null;
}

/**
 * The name to find a control by in the pseudo-locale, for a step's English `name`: a string with
 * `exact` is the whole name, otherwise any part of it in any case, as Playwright matches strings.
 */
export function pseudoName(name, exact = false) {
  if (name instanceof RegExp) return pseudoRegExp(name);
  const body = name
    .trim()
    .split(/\s+/)
    .map((word) => [...word].map((c) => (/[A-Za-z]/.test(c) ? letter(c, !exact) : escape(c))).join(""))
    .join("\\s+");
  return exact ? new RegExp(`^\\[*\\s*${body}${PAD}`) : new RegExp(body);
}