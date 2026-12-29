// Builds Quayside's languages (docs/localization.md) into the app and the demo:
//
// - React Aria's strings for the Preview languages become chunks of their own, one per language,
//   loaded when someone picks it (src/lib/ariaStrings.ts). Each of React Aria's string tables
//   imports every locale's file; for the Preview languages' locales this plugin hands back a slot
//   that holds English until its language loads. It runs before @react-aria/optimize-locales-plugin,
//   which still leaves every other language out of the build.
// - `virtual:quayside/i18n-meta` says how much of the English catalog each language's file has, for
//   the Language setting.
// - In a production build, each message's id becomes a short key, in the code and in the Preview
//   languages' catalogs alike, so a message costs a few bytes rather than its dotted id. The dev
//   server and the tests keep the ids.
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseSync } from "vite";

const repo = fileURLToPath(new URL("..", import.meta.url));
const locales = join(repo, "src", "locales");
/** React Aria's locales for the Preview languages, in the order of LANGUAGES in src/lib/i18n.tsx. */
export const LAZY_ARIA_LOCALES = ["de-DE", "es-ES", "fr-FR", "ja-JP", "pt-BR", "zh-CN"];

const STRINGS = "virtual:quayside/react-aria-strings/";
const META = "virtual:quayside/i18n-meta";
const SLOT = "\0quayside-aria-slot:";
const LOCALE_FILE = /(?:^|[\\/])([a-z]{2}-[A-Z]{2})\.mjs$/;
/** The packages @react-aria/optimize-locales-plugin trims, as they sit in node_modules. */
const FAMILY = /[\\/]node_modules[\\/](@react-aria[\\/][^\\/]+|@react-stately[\\/][^\\/]+|@react-spectrum[\\/][^\\/]+|react-aria-components|react-aria|react-stately)[\\/]/;

const slash = (path) => path.replaceAll("\\", "/");

/** Every directory of React Aria string tables: those holding an en-US.mjs. */
function tableDirs() {
  const require = createRequire(join(repo, "package.json"));
  const components = dirname(require.resolve("react-aria-components/package.json"));
  const roots = [components];
  try {
    roots.push(dirname(createRequire(join(components, "package.json")).resolve("react-aria/package.json")));
  } catch {
    // An older React Aria keeps every table inside react-aria-components.
  }
  const found = new Set();
  const walk = (dir, depth) => {
    if (depth > 6) return;
    let entries;
    try {
      entries = readdirSync(dir, { withFileTypes: true });
    } catch {
      return;
    }
    if (entries.some((e) => e.isFile() && e.name === "en-US.mjs")) found.add(dir);
    for (const e of entries) if (e.isDirectory() && e.name !== "node_modules") walk(join(dir, e.name), depth + 1);
  };
  for (const root of roots) walk(join(root, "dist"), 0);
  return [...found].sort();
}

/** Messages in a catalog file by id, counting plural and select forms as one. */
function messageIds(tree, prefix = "", out = new Set()) {
  if (!tree || typeof tree !== "object" || Array.isArray(tree)) return out;
  for (const [key, value] of Object.entries(tree)) {
    const id = prefix ? `${prefix}.${key}` : key;
    if (typeof value === "string" || (value && typeof value === "object" && typeof value.other === "string")) out.add(id);
    else messageIds(value, id, out);
  }
  return out;
}

function readCatalog(file) {
  try {
    return JSON.parse(readFileSync(file, "utf8"));
  } catch {
    return {};
  }
}

// ───────────── Short ids in a build ─────────────

/**
 * A short key for each of the English catalog's ids, in the ids' sorted order: A, B, … Z, 10, 11, …
 * An id starts with a lowercase letter, so no key can be mistaken for one.
 */
export function idKeys(english) {
  const keys = new Map();
  [...messageIds(english)].sort().forEach((id, i) => keys.set(id, (i + 10).toString(36).toUpperCase()));
  return keys;
}

/** A catalog's messages by id, nested objects read as scripts/i18n.mjs reads them. */
function messagesOf(tree, prefix = "", out = new Map()) {
  if (!tree || typeof tree !== "object" || Array.isArray(tree)) return out;
  for (const [key, value] of Object.entries(tree)) {
    const id = prefix ? `${prefix}.${key}` : key;
    if (typeof value === "string" || (value && typeof value === "object" && typeof value.other === "string")) out.set(id, value);
    else messagesOf(value, id, out);
  }
  return out;
}

/** A Preview language's catalog by key. A message whose id English no longer has is left out. */
export function rewriteCatalog(tree, keys) {
  const out = {};
  for (const [id, message] of messagesOf(tree)) {
    const key = keys.get(id);
    if (key) out[key] = message;
  }
  return out;
}

const isText = (node) => node?.type === "Literal" && typeof node.value === "string";

/**
 * `code` with each message id the catalog knows replaced by its key: the first argument of
 * `t(id, message, …)` and the `id` of `<T>`, found as scripts/i18n.mjs finds them. Null when
 * nothing changes. Ids never span lines, so line numbers stay as they were.
 */
export function rewriteIds(file, code, keys) {
  if (!code.includes("t(") && !code.includes("<T")) return null;
  const parsed = parseSync(file, code, { lang: file.endsWith(".tsx") ? "tsx" : "ts", astType: "ts" });
  if (parsed.errors.length) return null;
  const edits = [];
  const swap = (node) => {
    const replacement = isText(node) ? keys.get(node.value) : undefined;
    if (replacement) edits.push([node.start, node.end, JSON.stringify(replacement)]);
  };
  const visit = (node) => {
    if (!node || typeof node !== "object") return;
    if (Array.isArray(node)) {
      for (const child of node) visit(child);
      return;
    }
    if (typeof node.type !== "string") return;
    if (node.type === "CallExpression" && node.callee.type === "Identifier" && node.callee.name === "t" && node.arguments.length >= 2) swap(node.arguments[0]);
    if (node.type === "JSXOpeningElement" && node.name.type === "JSXIdentifier" && node.name.name === "T") {
      const value = node.attributes.find((a) => a.type === "JSXAttribute" && a.name.type === "JSXIdentifier" && a.name.name === "id")?.value;
      swap(value?.type === "JSXExpressionContainer" ? value.expression : value);
    }
    for (const [key, child] of Object.entries(node)) {
      if (key !== "type" && child && typeof child === "object") visit(child);
    }
  };
  visit(parsed.program);
  if (edits.length === 0) return null;
  let out = code;
  for (const [start, end, text] of edits.sort((a, b) => b[0] - a[0])) out = out.slice(0, start) + text + out.slice(end);
  return out;
}

const SOURCE = /[\\/]src[\\/].+\.tsx?$/;
const CATALOG = /[\\/]src[\\/]locales[\\/]strings\.([\w-]+)\.json$/;

/** @param {{ ariaLocales?: string[] }} [options] */
export function quaysideI18n({ ariaLocales = LAZY_ARIA_LOCALES } = {}) {
  const lazy = new Set(ariaLocales);
  const runtime = slash(join(repo, "src", "lib", "ariaStrings.ts"));
  let dirs = null;
  /** Short keys by id, only while building for production. */
  let keys = null;
  return {
    name: "quayside-i18n",
    enforce: "pre",
    configResolved(config) {
      keys = config.command === "build" && config.mode === "production" ? idKeys(readCatalog(join(locales, "strings.en.json"))) : null;
    },
    transform(code, id) {
      if (!keys || id.includes("node_modules")) return null;
      const catalog = CATALOG.exec(id.split("?")[0]);
      if (catalog) return catalog[1] === "en" ? null : { code: JSON.stringify(rewriteCatalog(JSON.parse(code), keys)), map: null };
      if (!SOURCE.test(id.split("?")[0])) return null;
      const rewritten = rewriteIds(id.split("?")[0], code, keys);
      return rewritten == null ? null : { code: rewritten, map: null };
    },
    resolveId(source, importer) {
      if (source.startsWith(STRINGS) || source === META) return `\0${source}`;
      if (!importer || !FAMILY.test(importer)) return null;
      const locale = LOCALE_FILE.exec(source)?.[1];
      if (!locale || !lazy.has(locale)) return null;
      return `${SLOT}${locale}|${slash(dirname(resolve(dirname(importer), source)))}`;
    },
    load(id) {
      if (id.startsWith(SLOT)) {
        const [locale, dir] = id.slice(SLOT.length).split("|");
        return [
          `import english from ${JSON.stringify(`${dir}/en-US.mjs`)};`,
          `import { slot } from ${JSON.stringify(runtime)};`,
          `export default slot(${JSON.stringify(locale)}, english);`,
        ].join("\n");
      }
      if (id.startsWith(`\0${STRINGS}`)) {
        const locale = id.slice(`\0${STRINGS}`.length);
        if (!lazy.has(locale)) return "export default [];";
        dirs ??= tableDirs();
        const tables = dirs.filter((dir) => existsSync(join(dir, `${locale}.mjs`)));
        // Each table by its English strings, the object its slot was made from.
        return [
          ...tables.flatMap((dir, i) => [`import e${i} from ${JSON.stringify(`${slash(dir)}/en-US.mjs`)};`, `import t${i} from ${JSON.stringify(`${slash(dir)}/${locale}.mjs`)};`]),
          `export default [${tables.map((_, i) => `[e${i}, t${i}]`).join(", ")}];`,
        ].join("\n");
      }
      if (id === `\0${META}`) {
        const english = join(locales, "strings.en.json");
        this.addWatchFile?.(english);
        const ids = messageIds(readCatalog(english));
        const translated = {};
        for (const name of readdirSync(locales).filter((n) => /^strings\.[\w-]+\.json$/.test(n) && n !== "strings.en.json").sort()) {
          const file = join(locales, name);
          this.addWatchFile?.(file);
          translated[name.slice("strings.".length, -".json".length)] = [...messageIds(readCatalog(file))].filter((m) => ids.has(m)).length;
        }
        return `export const messages = ${ids.size};\nexport const translated = ${JSON.stringify(translated)};\n`;
      }
      return null;
    },
  };
}
