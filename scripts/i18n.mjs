// Quayside's message catalog (docs/localization.md).
//
//   node scripts/i18n.mjs extract           writes src/locales/strings.en.json from the messages in src/
//   node scripts/i18n.mjs check             fails when strings.en.json is out of date or a catalog is broken
//   node scripts/i18n.mjs ratchet           counts each file's untranslated text against the baseline
//   node scripts/i18n.mjs ratchet --update  writes the baseline, src/locales/untranslated.json
//   node scripts/i18n.mjs ratchet --list <file>  lists a file's untranslated text with line numbers
//   node scripts/i18n.mjs pending <code>    prints the messages strings.<code>.json lacks, { id: English }
//   node scripts/i18n.mjs fill <code> <file>  puts the translations in <file>, { id: text }, into strings.<code>.json
//
// A message is t(id, message, values) or <T id message values />, with an id and an English message
// written as literals. The ratchet counts text people read that doesn't go through either: JSX
// text, text attributes (title, aria-label, placeholder, anything ending in Label or Text) and
// string literals that read as words. Literals in code attributes (className, value and the like)
// don't count, though JSX inside one does, as with the button an action prop shows. A comment with
// `i18n-ignore` exempts its own line and the next, `i18n-ignore-start` and `i18n-ignore-end` exempt
// the lines between them, and `i18n-ignore-file` exempts the file.
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { parseSync } from "vite";

export const repo = fileURLToPath(new URL("..", import.meta.url));
export const localesDir = join(repo, "src", "locales");
export const englishFile = join(localesDir, "strings.en.json");
export const baselineFile = join(localesDir, "untranslated.json");

const slash = (path) => path.replaceAll("\\", "/");

/** Every source file the catalog and the ratchet read: src/**\/*.ts(x), without tests and type declarations. */
export function sourceFiles(root = join(repo, "src")) {
  const out = [];
  const walk = (dir) => {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      const path = join(dir, entry.name);
      if (entry.isDirectory()) {
        if (entry.name !== "test" && entry.name !== "locales") walk(path);
      } else if (/\.tsx?$/.test(entry.name) && !entry.name.endsWith(".d.ts")) out.push(path);
    }
  };
  walk(root);
  return out.sort();
}

// ───────────── Reading a file ─────────────

/** Plural categories and exact numbers, which can't be a segment of an id. */
const FORM_KEY = /^(zero|one|two|few|many|other|=\d+)$/;
const ID = /^[a-z][A-Za-z0-9]*(\.[a-z][A-Za-z0-9]*)*$/;
const TOKEN = /\{\{\s*([#/]?)([^}]*?)\s*\}\}/g;
const NAME = /^[A-Za-z_]\w*$/;

/** Attributes whose values are text people read. */
const TEXT_ATTR = /^(title|alt|placeholder|label|aria-label|aria-description|aria-roledescription|aria-placeholder|aria-valuetext|aria-braillelabel|description|hint|summary|tooltip|caption|heading|subtitle|message|content|text|.*(Label|Text|Title|Hint|Description|Message|Placeholder|Caption|Heading|Summary|Tooltip))$/;
/** Attributes whose values are code, never text: their whole value is skipped. */
const CODE_ATTR = /^(className|class|style|id|key|ref|role|type|href|to|src|srcSet|rel|target|d|viewBox|xmlns|fill|stroke|transform|points|inputMode|autoComplete|enterKeyHint|method|action|htmlFor|lang|dir|slot|spellCheck|translate|placement|orientation|selectionMode|variant|size|tone|kind|icon|mode|layout|align|testId|elementType|as|accept|loading|decoding|referrerPolicy|sandbox|allow|pattern|form|name|value|defaultValue|data-.*|aria-(?!label$|description$|roledescription$|placeholder$|valuetext$|braillelabel$).*)$/;
/** TypeScript nodes that hold code; every other TS node is a type, whose strings aren't text. */
const TS_CODE = new Set(["TSAsExpression", "TSSatisfiesExpression", "TSNonNullExpression", "TSTypeAssertion", "TSInstantiationExpression", "TSEnumDeclaration", "TSEnumMember", "TSEnumBody", "TSModuleBlock", "TSExportAssignment", "TSParameterProperty"]);
const COMPARISON = new Set(["===", "!==", "==", "!="]);

/** A word of English prose: letters, maybe an apostrophe, maybe punctuation around it. */
const WORD = /^[("'“‘]*[A-Za-z][a-z]+(?:['’][a-z]+)?[.,:;!?…)"'”’]*$/;

/** Whether a string literal reads as text: two words or more, or one capitalized word on its own. Code-shaped text (selectors, templates, regexes) doesn't. */
export function readsAsText(text) {
  if (/[{}<>=[\]$\\|]/.test(text) || /^\s*[:#.@/]/.test(text)) return false;
  const tokens = text.trim().split(/\s+/).filter(Boolean);
  const words = tokens.filter((w) => WORD.test(w));
  if (words.length >= 2) return true;
  return tokens.length === 1 && words.length === 1 && /^[("'“‘]*[A-Z][a-z]/.test(words[0]);
}

const lineStarts = (code) => {
  const starts = [0];
  for (let i = 0; i < code.length; i++) if (code.charCodeAt(i) === 10) starts.push(i + 1);
  return starts;
};
const lineAt = (starts, offset) => {
  let lo = 0;
  let hi = starts.length - 1;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (starts[mid] <= offset) lo = mid;
    else hi = mid - 1;
  }
  return lo + 1;
};

/** A message literal: a string, or an object of string forms. Null when it isn't a literal. */
function messageOf(node) {
  if (!node) return null;
  if (node.type === "Literal" && typeof node.value === "string") return node.value;
  if (node.type === "TemplateLiteral" && node.expressions.length === 0) return node.quasis.map((q) => q.value.cooked).join("");
  if (node.type === "ObjectExpression") {
    const forms = {};
    for (const p of node.properties) {
      if (p.type !== "Property" || p.computed || p.kind !== "init") return null;
      const key = p.key.type === "Identifier" ? p.key.name : p.key.type === "Literal" ? String(p.key.value) : null;
      const value = messageOf(p.value);
      if (key == null || typeof value !== "string") return null;
      forms[key] = value;
    }
    return forms;
  }
  return null;
}

/** The static text of a literal, or null for anything else. */
function textOf(node) {
  if (node.type === "Literal" && typeof node.value === "string") return node.value;
  if (node.type === "TemplateLiteral") return node.quasis.map((q) => q.value.cooked ?? "").join(" ");
  if (node.type === "JSXText") return node.value;
  return null;
}

const attrName = (attr) => (attr.name.type === "JSXNamespacedName" ? `${attr.name.namespace.name}:${attr.name.name.name}` : attr.name.name);

/**
 * Reads one file: the messages it declares, problems with them, and the text that doesn't go
 * through the catalog (`untranslated`, each with its line).
 */
export function scanSource(file, code) {
  const parsed = parseSync(file, code, { lang: file.endsWith(".tsx") ? "tsx" : "ts", astType: "ts" });
  const starts = lineStarts(code);
  const messages = [];
  const problems = parsed.errors.map((e) => ({ file, line: 0, problem: `doesn't parse: ${e.message}` }));
  const untranslated = [];
  const ignoredLines = new Set();
  let ignoreFile = false;
  let rangeFrom = null;
  for (const c of parsed.comments) {
    if (!c.value.includes("i18n-ignore")) continue;
    const line = lineAt(starts, c.start);
    if (c.value.includes("i18n-ignore-file")) ignoreFile = true;
    else if (c.value.includes("i18n-ignore-start")) rangeFrom = line;
    else if (c.value.includes("i18n-ignore-end")) {
      for (let l = rangeFrom ?? line; l <= line; l++) ignoredLines.add(l);
      rangeFrom = null;
    } else {
      ignoredLines.add(line);
      ignoredLines.add(lineAt(starts, c.end) + 1);
    }
  }
  const problem = (node, text) => problems.push({ file, line: lineAt(starts, node.start), problem: text });
  const message = (node, idNode, messageNode) => {
    const id = idNode?.type === "Literal" && typeof idNode.value === "string" ? idNode.value : null;
    const value = messageOf(messageNode);
    if (id == null) return problem(node, "a message needs its id as a string literal");
    if (value == null) return problem(node, `${id}: the English message must be a string literal, or an object of string literals for plural and select forms`);
    messages.push({ id, message: value, file, line: lineAt(starts, node.start) });
  };
  // Inside a code attribute (className, action, value...) literals are code, but JSX is still
  // text people read, and messages are collected wherever they are.
  let inCode = false;
  const count = (node, text) => {
    if (inCode) return;
    const line = lineAt(starts, node.start);
    if (!ignoredLines.has(line)) untranslated.push({ line, text: text.trim().replace(/\s+/g, " ").slice(0, 80) });
  };
  const within = (code, work) => {
    const was = inCode;
    inCode = code;
    work();
    inCode = was;
  };
  const children = (node) => {
    for (const [key, child] of Object.entries(node)) {
      if (key !== "type" && child && typeof child === "object") visit(child);
    }
  };

  const visit = (node) => {
    if (!node || typeof node !== "object") return;
    if (Array.isArray(node)) {
      for (const child of node) visit(child);
      return;
    }
    if (typeof node.type !== "string") return;
    const type = node.type;
    if (type.startsWith("TS") && !TS_CODE.has(type)) return;
    switch (type) {
      case "ImportDeclaration":
      case "ExportAllDeclaration":
      case "ImportExpression":
        return;
      case "ExportNamedDeclaration":
        return visit(node.declaration);
      case "TaggedTemplateExpression":
        return visit(node.tag);
      case "ExpressionStatement":
        if (node.directive) return;
        break;
      case "CallExpression": {
        const callee = node.callee;
        // The id and the English message are the catalog's; values passed with them are still text.
        if (callee.type === "Identifier" && callee.name === "t" && node.arguments.length >= 2) {
          message(node, node.arguments[0], node.arguments[1]);
          return within(false, () => visit(node.arguments.slice(2)));
        }
        if (callee.type === "MemberExpression" && callee.object.type === "Identifier" && callee.object.name === "console") return;
        break;
      }
      case "JSXElement": {
        const opening = node.openingElement;
        if (opening.name.type === "JSXIdentifier" && opening.name.name === "T") {
          const attr = (name) => opening.attributes.find((a) => a.type === "JSXAttribute" && attrName(a) === name)?.value;
          const unwrap = (v) => (v?.type === "JSXExpressionContainer" ? v.expression : v);
          message(node, unwrap(attr("id")), unwrap(attr("message")));
          return within(false, () => {
            visit(opening.attributes.filter((a) => a.type !== "JSXAttribute" || !["id", "message"].includes(attrName(a))));
            visit(node.children);
          });
        }
        return within(false, () => children(node));
      }
      case "JSXFragment":
        return within(false, () => children(node));
      case "JSXAttribute": {
        const name = attrName(node);
        const value = node.value?.type === "JSXExpressionContainer" ? node.value.expression : node.value;
        if (CODE_ATTR.test(name)) return within(true, () => visit(value));
        const text = value && TEXT_ATTR.test(name) ? textOf(value) : null;
        if (text != null) {
          if (/[A-Za-z]/.test(text)) count(value, text);
          return;
        }
        return visit(value);
      }
      case "JSXText":
        if (/[A-Za-z]/.test(node.value)) count(node, node.value);
        return;
      case "Property":
        if (!node.computed) return visit(node.value);
        break;
      case "MemberExpression":
        visit(node.object);
        if (node.computed && node.property.type !== "Literal") visit(node.property);
        return;
      case "BinaryExpression":
        if (COMPARISON.has(node.operator) || node.operator === "in") {
          if (textOf(node.left) == null) visit(node.left);
          if (textOf(node.right) == null) visit(node.right);
          return;
        }
        break;
      case "SwitchCase":
        return visit(node.consequent);
      case "Literal":
      case "TemplateLiteral": {
        const text = textOf(node);
        if (text != null && readsAsText(text)) count(node, text);
        if (type === "TemplateLiteral") visit(node.expressions);
        return;
      }
    }
    children(node);
  };
  visit(parsed.program);
  return { messages, problems, untranslated: ignoreFile ? [] : untranslated };
}

// ───────────── The English catalog ─────────────

const placeholders = (text) => [...text.matchAll(TOKEN)].map((m) => `${m[1]}${m[2]}`);

/**
 * A message that only joins placeholders, such as "{{rest}} and {{last}}" or "{{names}} and {{count}}
 * more": code that fills it joins a list by hand, which leaves English's words and commas in every
 * language. Two placeholders with a comma alone, such as "{{name}}, {{state}}", are a pair, not a list.
 */
const JOINED = /^\{\{\w+\}\}(?:(?:, | and | or |, and |, or )\{\{\w+\}\})+(?: more)?$/;
const joinsByHand = (text) => JOINED.test(text) && (/ (?:and|or) /.test(text) || placeholders(text).length > 2);

/** Problems with one message on its own: its id, its forms and its placeholders. */
function messageProblems({ id, message }) {
  const out = [];
  if (!ID.test(id)) out.push(`${id}: an id is dotted lowerCamelCase words, such as settings.appearance.language`);
  if (id.split(".").some((s) => FORM_KEY.test(s))) out.push(`${id}: no part of an id can be a plural form (zero, one, two, few, many, other)`);
  const texts = typeof message === "string" ? [message] : Object.values(message);
  if (typeof message !== "string" && !("other" in message)) out.push(`${id}: plural and select forms need "other"`);
  if (texts.some(joinsByHand)) out.push(`${id}: joins a list by hand, so English's "and" and commas show in every language; pass the items to formatList in src/lib/lists.ts`);
  for (const text of texts) {
    const open = [];
    for (const token of placeholders(text)) {
      const name = token.replace(/^[#/]/, "");
      if (!NAME.test(name)) out.push(`${id}: {{${token}}} isn't a placeholder; use letters, digits and _`);
      else if (token.startsWith("#")) open.push(name);
      else if (token.startsWith("/") && open.pop() !== name) out.push(`${id}: {{${token}}} closes a section that isn't open`);
    }
    if (open.length) out.push(`${id}: {{#${open[0]}}} is never closed`);
  }
  return out;
}

const sameMessage = (a, b) => JSON.stringify(a) === JSON.stringify(b);

/** Reads every source file once, for `extract` and `countUntranslated` to share. */
export function scanFiles(files = sourceFiles()) {
  return new Map(files.map((file) => [file, scanSource(file, readFileSync(file, "utf8"))]));
}

/** The English catalog from every source file's messages, with the problems that keep it from being written. */
export function extract(scans = scanFiles()) {
  const found = new Map();
  const problems = [];
  for (const scan of scans.values()) {
    problems.push(...scan.problems.map((p) => ({ ...p, file: slash(relative(repo, p.file)) })));
    for (const m of scan.messages) {
      const where = `${slash(relative(repo, m.file))}:${m.line}`;
      for (const p of messageProblems(m)) problems.push({ file: where, line: 0, problem: p });
      const seen = found.get(m.id);
      if (seen && !sameMessage(seen.message, m.message)) problems.push({ file: where, line: 0, problem: `${m.id} is already ${JSON.stringify(seen.message)} at ${seen.where}; one id, one message` });
      else if (!seen) found.set(m.id, { message: m.message, where });
    }
  }
  const ids = [...found.keys()].sort();
  // Sorted, a message's ids inside it come straight after it.
  ids.forEach((id, i) => {
    const inside = ids[i + 1];
    if (inside?.startsWith(`${id}.`)) problems.push({ file: found.get(id).where, line: 0, problem: `${id} is a message and also holds ${inside}; give the message an id of its own, such as ${id}.label` });
  });
  const catalog = {};
  for (const id of ids) {
    const parts = id.split(".");
    let at = catalog;
    for (const part of parts.slice(0, -1)) at = at[part] = typeof at[part] === "object" ? at[part] : {};
    at[parts[parts.length - 1]] = found.get(id).message;
  }
  return { catalog: sortDeep(catalog), problems };
}

function sortDeep(value) {
  if (!value || typeof value !== "object" || Array.isArray(value)) return value;
  return Object.fromEntries(Object.keys(value).sort().map((k) => [k, sortDeep(value[k])]));
}

/** A catalog as the files hold it: tabs, as the translation workflow writes the other languages. */
export const catalogText = (catalog) => `${JSON.stringify(catalog, null, "\t")}\n`;

/** Messages by id, from a catalog's nested objects. */
export function flatten(tree, prefix = "", out = new Map()) {
  if (!tree || typeof tree !== "object" || Array.isArray(tree)) return out;
  for (const [key, value] of Object.entries(tree)) {
    const id = prefix ? `${prefix}.${key}` : key;
    if (typeof value === "string") out.set(id, value);
    else if (value && typeof value === "object" && typeof value.other === "string") out.set(id, value);
    else flatten(value, id, out);
  }
  return out;
}

/**
 * Problems in a language's file against English: ids English doesn't have, a message in another
 * shape, and placeholders lost or added, which a hand edit can do. Each plural or select form is
 * held to English's form of the same name, and a form English doesn't have (a language's own
 * plural category) to English's `other`.
 */
export function translationProblems(english, translated) {
  const source = flatten(english);
  const out = [];
  for (const [id, message] of flatten(translated)) out.push(...formProblems(id, source.get(id), message));
  return out;
}

function formProblems(id, original, message) {
  if (original === undefined) return [`${id} isn't in strings.en.json`];
  if (typeof message !== typeof original) return [`${id} is ${typeof original === "string" ? "a string" : "plural or select forms"} in English`];
  const out = [];
  const forms = typeof message === "string" ? [["", message]] : Object.entries(message);
  for (const [key, text] of forms) {
    const wanted = new Set(placeholders(typeof original === "string" ? original : (original[key] ?? original.other)));
    const has = new Set(placeholders(text));
    for (const name of wanted) if (!has.has(name)) out.push(`${id} lost {{${name}}}: ${JSON.stringify(text)}`);
    for (const name of has) if (!wanted.has(name)) out.push(`${id} has {{${name}}}, which English doesn't: ${JSON.stringify(text)}`);
  }
  if (typeof original !== "string") for (const key of Object.keys(original)) if (!(key in message) && !/^(zero|one|two|few|many)$/.test(key)) out.push(`${id} lost its "${key}" form`);
  return out;
}

/** Messages a language's file doesn't have yet, or has in another shape: { id: English }. */
export function pendingTranslations(english, translated) {
  const have = flatten(translated);
  const out = {};
  for (const [id, message] of flatten(english)) if (typeof have.get(id) !== typeof message) out[id] = message;
  return out;
}

/**
 * A language's file with `additions` ({ id: translation }) put in: in English's order, without ids
 * English no longer has. An addition with a problem stays out, and is listed.
 */
export function fillTranslations(english, translated, additions) {
  const source = flatten(english);
  const merged = new Map([...flatten(translated)].filter(([id]) => source.has(id)));
  const problems = [];
  let added = 0;
  for (const [id, message] of Object.entries(additions)) {
    const found = formProblems(id, source.get(id), message);
    if (found.length) problems.push(...found);
    else {
      merged.set(id, message);
      added++;
    }
  }
  const tree = {};
  for (const id of [...merged.keys()].sort()) {
    const parts = id.split(".");
    let at = tree;
    for (const part of parts.slice(0, -1)) at = at[part] = typeof at[part] === "object" ? at[part] : {};
    at[parts[parts.length - 1]] = merged.get(id);
  }
  return { tree: sortDeep(tree), problems, added };
}

/**
 * A language's file without the translations that no longer fit English: an id English dropped, or a
 * message English now has in another shape or with other placeholders. Those are pending again.
 */
export function pruneTranslations(english, translated) {
  const source = flatten(english);
  const kept = {};
  const dropped = [];
  for (const [id, message] of flatten(translated)) {
    if (formProblems(id, source.get(id), message).length) dropped.push(id);
    else kept[id] = message;
  }
  return { tree: fillTranslations(english, {}, kept).tree, dropped };
}

/** The other languages' files: { file code: parsed JSON }. A file that isn't JSON is a problem of its own. */
export function translations() {
  return Object.fromEntries(
    readdirSync(localesDir)
      .filter((n) => /^strings\.[\w-]+\.json$/.test(n) && n !== "strings.en.json")
      .sort()
      .map((n) => {
        const text = readFileSync(join(localesDir, n), "utf8");
        try {
          return [n.slice("strings.".length, -".json".length), JSON.parse(text)];
        } catch (e) {
          throw new Error(`src/locales/${n} isn't valid JSON: ${e.message}`);
        }
      }),
  );
}

// ───────────── The ratchet ─────────────

/** Each source file's untranslated text, by its path from the repo. */
export function countUntranslated(scans = scanFiles()) {
  const counts = {};
  for (const [file, scan] of scans) counts[slash(relative(repo, file))] = scan.untranslated.length;
  return counts;
}

/** How counts compare with the baseline. Only `rose` fails: a new file isn't counted until the baseline is written again. */
export function compareCounts(counts, baseline) {
  const rose = [];
  const fell = [];
  const added = [];
  for (const [file, count] of Object.entries(counts)) {
    if (!Object.hasOwn(baseline, file)) {
      if (count > 0) added.push({ file, count });
    } else if (count > baseline[file]) rose.push({ file, count, baseline: baseline[file] });
    else if (count < baseline[file]) fell.push({ file, count, baseline: baseline[file] });
  }
  const gone = Object.keys(baseline).filter((file) => !Object.hasOwn(counts, file));
  return { rose, fell, added, gone };
}

export const readBaseline = () => JSON.parse(readFileSync(baselineFile, "utf8"));
export const baselineText = (counts) => `${JSON.stringify(sortDeep(counts), null, 2)}\n`;

// ───────────── Command line ─────────────

function main(argv) {
  const [command = "check", ...rest] = argv;
  if (command === "extract" || command === "check") {
    const { catalog, problems } = extract();
    try {
      for (let [code, tree] of Object.entries(translations())) {
        const file = `src/locales/strings.${code}.json`;
        // Extracting after a message is removed or reworded leaves its old translations behind.
        if (command === "extract" && !problems.length) {
          const pruned = pruneTranslations(catalog, tree);
          if (pruned.dropped.length) {
            writeFileSync(join(localesDir, `strings.${code}.json`), catalogText(pruned.tree));
            const n = pruned.dropped.length;
            console.log(`${file}: ${n === 1 ? "1 translation no longer fits English and is" : `${n} translations no longer fit English and are`} pending again (${pruned.dropped.slice(0, 3).join(", ")}${pruned.dropped.length > 3 ? ", …" : ""}).`);
            tree = pruned.tree;
          }
        }
        for (const p of translationProblems(catalog, tree)) problems.push({ file, line: 0, problem: p });
      }
    } catch (e) {
      problems.push({ file: "src/locales", line: 0, problem: e.message });
    }
    for (const p of problems) console.error(`${p.file}${p.line ? `:${p.line}` : ""}: ${p.problem}`);
    if (problems.length) return 1;
    const text = catalogText(catalog);
    let current = "";
    try {
      // A Windows checkout may hold the file with CRLF line ends.
      current = readFileSync(englishFile, "utf8").replace(/\r\n/g, "\n");
    } catch {
      // Written below.
    }
    if (command === "extract") {
      if (text !== current) writeFileSync(englishFile, text);
      console.log(`${flatten(catalog).size} messages in src/locales/strings.en.json${text === current ? ", unchanged" : ""}.`);
      return 0;
    }
    if (text !== current) {
      console.error("src/locales/strings.en.json is out of date. Run: node scripts/i18n.mjs extract");
      return 1;
    }
    console.log(`${flatten(catalog).size} messages; every catalog checks out.`);
    return 0;
  }
  if (command === "ratchet") {
    const list = rest.indexOf("--list");
    if (list !== -1) {
      const file = join(repo, rest[list + 1] ?? "");
      for (const u of scanSource(file, readFileSync(file, "utf8")).untranslated) console.log(`${slash(relative(repo, file))}:${u.line}: ${u.text}`);
      return 0;
    }
    const counts = countUntranslated();
    const total = Object.values(counts).reduce((a, b) => a + b, 0);
    const { rose, fell, added } = compareCounts(counts, readBaseline());
    // A file the baseline doesn't have, such as a new one, starts with none: the baseline only
    // holds what was there before the catalog, and --update won't write a new file in.
    const newFile = (a) => `${a.file}: ${a.count} untranslated strings in a file the baseline doesn't have, which can't have any. Put its text through t() or <T> and run extract, or mark text people don't read with // i18n-ignore (docs/localization.md).`;
    if (rest.includes("--update")) {
      for (const a of added) console.error(newFile(a));
      if (added.length) return 1;
      writeFileSync(baselineFile, baselineText(counts));
      console.log(`${total} untranslated strings in ${Object.keys(counts).length} files, written to src/locales/untranslated.json.`);
      return 0;
    }
    for (const r of rose) console.error(`${r.file}: ${r.count} untranslated strings, up from ${r.baseline}. Put new text through t() or <T> and run extract, or mark text people don't read with // i18n-ignore (docs/localization.md).`);
    for (const a of added) console.error(newFile(a));
    for (const f of fell) console.log(`${f.file}: ${f.count}, down from ${f.baseline}`);
    console.log(`${total} untranslated strings in src/.`);
    return rose.length || added.length ? 1 : 0;
  }
  if (command === "pending" || command === "fill") {
    const files = translations();
    const code = rest[0];
    if (!code || !(code in files)) {
      console.error(`Name a language: ${Object.keys(files).join(", ")}.`);
      return 2;
    }
    const english = JSON.parse(readFileSync(englishFile, "utf8"));
    if (command === "pending") {
      console.log(JSON.stringify(pendingTranslations(english, files[code]), null, "\t"));
      return 0;
    }
    const { tree, problems, added } = fillTranslations(english, files[code], JSON.parse(readFileSync(rest[1], "utf8")));
    writeFileSync(join(localesDir, `strings.${code}.json`), catalogText(tree));
    for (const p of problems) console.error(`${rest[1]}: ${p}`);
    console.log(`${added} translations into src/locales/strings.${code}.json; ${Object.keys(pendingTranslations(english, tree)).length} messages left to translate.`);
    return problems.length ? 1 : 0;
  }
  console.error(`Unknown command "${command}". Use extract, check, ratchet, pending or fill.`);
  return 2;
}

if (process.argv[1] && slash(process.argv[1]) === slash(fileURLToPath(import.meta.url))) process.exitCode = main(process.argv.slice(2));
