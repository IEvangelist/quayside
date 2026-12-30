// Fails when the JavaScript that loads before first paint grows past its budget (docs/performance.md),
// or when React Aria's languages aren't where they belong (docs/localization.md). Run after
// `pnpm build`. Also says how much of the entry only lazy pages use, and writes bundle.json, which
// CI's job summary reads.
import { existsSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join, posix } from "node:path";
import { pathToFileURL } from "node:url";
import { parseSync } from "vite";
import { LAZY_ARIA_LOCALES } from "./vite-i18n.mjs";

const BUDGET_KB = 900;

const parsed = new Map();
/** A built file's syntax tree, parsed once however many checks read it. */
function parse(dist, file) {
  const key = join(dist, file);
  if (!parsed.has(key)) {
    const code = readFileSync(key, "utf8");
    const { program, errors } = parseSync(file, code, { lang: "js", sourceType: "module" });
    if (errors.length) throw new Error(`Can't read ${file}: ${errors[0].message}`);
    parsed.set(key, { code, program });
  }
  return parsed.get(key);
}

/**
 * The files that load before first paint: the page's module scripts and anything it preloads, then
 * every file those import statically. With `build.modulePreload` off (vite.config.ts), the page
 * lists only the entry, which imports Rolldown's runtime.
 */
export function startupFiles(dist) {
  const html = readFileSync(join(dist, "index.html"), "utf8");
  const listed = [...html.matchAll(/<script[^>]+src="\/(assets\/[^"]+\.js)"/g), ...html.matchAll(/<link[^>]+rel="modulepreload"[^>]+href="\/(assets\/[^"]+\.js)"/g)].map((m) => m[1]);
  const files = [];
  const visit = (file) => {
    if (files.includes(file)) return;
    files.push(file);
    for (const statement of parse(dist, file).program.body) {
      const from = statement.type === "ImportDeclaration" || statement.type === "ExportAllDeclaration" || statement.type === "ExportNamedDeclaration" ? statement.source?.value : null;
      if (typeof from === "string" && /^\.{1,2}\//.test(from)) visit(posix.normalize(posix.join(posix.dirname(file), from)));
    }
  };
  for (const file of listed) visit(file);
  return files;
}

function bindingNames(pattern, into = []) {
  if (!pattern) return into;
  if (pattern.type === "Identifier") into.push(pattern.name);
  else if (pattern.type === "ObjectPattern") for (const p of pattern.properties) bindingNames(p.type === "RestElement" ? p.argument : p.value, into);
  else if (pattern.type === "ArrayPattern") for (const p of pattern.elements) bindingNames(p, into);
  else if (pattern.type === "RestElement") bindingNames(pattern.argument, into);
  else if (pattern.type === "AssignmentPattern") bindingNames(pattern.left, into);
  return into;
}

/** The names a module's top-level statements declare. */
function declaredNames(program) {
  const names = new Set();
  for (const s of program.body) {
    if ((s.type === "FunctionDeclaration" || s.type === "ClassDeclaration") && s.id) names.add(s.id.name);
    else if (s.type === "VariableDeclaration") for (const d of s.declarations) for (const name of bindingNames(d.id)) names.add(name);
  }
  return names;
}

/** Rolldown as Vite runs it: Vite doesn't export it, so it's found among Vite's own dependencies. */
export async function rolldownOf() {
  const vite = createRequire(join(process.cwd(), "package.json")).resolve("vite/package.json");
  return (await import(pathToFileURL(createRequire(vite).resolve("rolldown")).href)).rolldown;
}

/** The top-level names Rolldown keeps when it tree-shakes `code` on its own, every import left out. */
async function keptNames(rolldown, code) {
  const bundle = await rolldown({
    input: "entry",
    logLevel: "silent",
    optimization: { inlineConst: false },
    plugins: [{ name: "entry", resolveId: (id) => (id === "entry" ? id : { id, external: true }), load: (id) => (id === "entry" ? code : null) }],
  });
  try {
    const { output } = await bundle.generate({ format: "esm", minify: false });
    const { program } = parseSync("kept.js", output[0].code, { lang: "js", sourceType: "module" });
    return declaredNames(program);
  } finally {
    await bundle.close();
  }
}

/**
 * What the entry carries only for lazy pages. Rolldown puts a module the entry shares with a lazy
 * chunk into the entry whole, so a page's helper sitting in a module startup imports loads before
 * first paint, and the lazy chunk imports it from the entry. These are the declarations Rolldown
 * keeps only because the entry exports them: tree-shaken again without its export list, the entry
 * drops them. `exportList` is the list itself, the names every lazy chunk imports from the entry.
 */
export async function lazyOnly(code, program, rolldown) {
  const lists = program.body.filter((s) => s.type === "ExportNamedDeclaration" && !s.declaration && !s.source);
  const exportList = { bytes: lists.reduce((sum, s) => sum + Buffer.byteLength(code.slice(s.start, s.end)), 0), names: lists.reduce((sum, s) => sum + s.specifiers.length, 0) };
  const withList = await keptNames(rolldown, code);
  const declared = declaredNames(program);
  const renamed = [...withList].filter((name) => !declared.has(name));
  if (renamed.length) throw new Error(`Rolldown renamed the entry's declarations (${renamed.slice(0, 3).join(", ")}), so they can't be matched up`);
  const withoutList = await keptNames(rolldown, lists.reduceRight((text, s) => text.slice(0, s.start) + text.slice(s.end), code));
  const onlyLazy = (names) => names.length > 0 && names.some((n) => withList.has(n)) && !names.some((n) => withoutList.has(n));

  const declarations = [];
  const add = (node, id, extra = 0) => declarations.push({ start: node.start, end: node.end, at: id.start, bytes: Buffer.byteLength(code.slice(node.start, node.end)) + extra });
  for (const s of program.body) {
    if ((s.type === "FunctionDeclaration" || s.type === "ClassDeclaration") && s.id && onlyLazy([s.id.name])) add(s, s.id);
    else if (s.type === "VariableDeclaration") {
      const gone = s.declarations.filter((d) => onlyLazy(bindingNames(d.id)));
      if (gone.length && gone.length === s.declarations.length) add(s, s.declarations[0].id);
      // One of several declarators: its text and the comma before or after it.
      else for (const d of gone) add(d, d.id, 1);
    }
  }
  return { bytes: declarations.reduce((sum, d) => sum + d.bytes, 0), declarations, exportList };
}

const BASE64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
/** A source map's mappings: for each line of the built file, its segments as [column, source, line, column, name]. */
function decodeMappings(mappings) {
  const lines = [];
  const at = [0, 0, 0, 0];
  for (const text of mappings.split(";")) {
    const segments = [];
    let column = 0;
    for (const segment of text.split(",")) {
      if (!segment) continue;
      const values = [];
      let value = 0;
      let shift = 0;
      for (const char of segment) {
        const digit = BASE64.indexOf(char);
        value += (digit & 31) << shift;
        if (digit & 32) shift += 5;
        else {
          values.push(value & 1 ? -(value >>> 1) : value >>> 1);
          value = 0;
          shift = 0;
        }
      }
      column += values[0];
      if (values.length < 4) continue;
      for (let i = 0; i < 3; i++) at[i] += values[i + 1];
      if (values.length > 4) at[3] += values[4];
      segments.push([column, at[0], at[1], at[2], values.length > 4 ? at[3] : -1]);
    }
    lines.push(segments);
  }
  return lines;
}

/**
 * The source modules the lazy-only declarations came from, with each declaration's own name, read
 * from the entry's source map. `vite build --sourcemap hidden` writes one without changing the
 * built files.
 */
export function byModule(code, declarations, map) {
  const lines = decodeMappings(map.mappings);
  const lineStarts = [0];
  for (let i = code.indexOf("\n"); i !== -1; i = code.indexOf("\n", i + 1)) lineStarts.push(i + 1);
  const origin = (offset) => {
    let line = lineStarts.length - 1;
    while (lineStarts[line] > offset) line--;
    const column = offset - lineStarts[line];
    const segment = lines[line]?.find((s) => s[0] >= column);
    if (!segment) return null;
    const name = segment[4] >= 0 ? map.names[segment[4]] : (map.sourcesContent?.[segment[1]]?.split("\n")[segment[2]]?.slice(segment[3]).match(/^[\w$]+/)?.[0] ?? null);
    return { source: map.sources[segment[1]], name };
  };
  const modules = new Map();
  for (const d of declarations) {
    const found = origin(d.at);
    const source = found ? posix.normalize(found.source.replaceAll("\\", "/")).replace(/^(\.\.\/)+/, "").replace(/^(?:.*\/)?node_modules\/\.pnpm\/[^/]+\/node_modules\//, "node_modules/") : "(unknown)";
    const entry = modules.get(source) ?? { module: source, bytes: 0, names: [] };
    entry.bytes += d.bytes;
    // A package's own names, such as React Aria's `$parcel$…`, say nothing; the module does.
    if (found?.name && /^[A-Za-z_][\w]*$/.test(found.name)) entry.names.push(found.name);
    modules.set(source, entry);
  }
  return [...modules.values()].sort((a, b) => b.bytes - a.bytes);
}

/**
 * React Aria's strings: each Preview language's in a chunk of its own and never at startup, and no
 * other language's anywhere, since @react-aria/optimize-locales-plugin leaves those out. A language
 * is found by its search field's "Clear search", which differs between them (pt-PT's is pt-BR's).
 */
async function reactAriaProblems(dist, entries) {
  const require = createRequire(join(process.cwd(), "package.json"));
  const components = dirname(require.resolve("react-aria-components/package.json"));
  const dir = join(dirname(createRequire(join(components, "package.json")).resolve("react-aria/package.json")), "dist", "private", "intl", "searchfield");
  if (!existsSync(dir)) return [`React Aria keeps its strings somewhere new, so the check of its languages can't find them; update ${dir} in scripts/check-bundle.mjs.`];
  const text = (list) => list.map((f) => readFileSync(join(dist, f), "utf8")).join("\n");
  const startup = text(entries);
  const later = text(readdirSync(join(dist, "assets")).map((f) => `assets/${f}`).filter((f) => f.endsWith(".js") && !entries.includes(f)));
  const marker = {};
  for (const name of readdirSync(dir).filter((n) => /^[a-z]{2}-[A-Z]{2}\.mjs$/.test(n))) {
    marker[name.slice(0, -".mjs".length)] = (await import(pathToFileURL(join(dir, name)).href)).default["Clear search"];
  }
  const problems = [];
  for (const locale of LAZY_ARIA_LOCALES) {
    if (startup.includes(marker[locale])) problems.push(`React Aria's ${locale} strings load at startup; scripts/vite-i18n.mjs should put them in a chunk of their own.`);
    else if (!later.includes(marker[locale])) problems.push(`React Aria's ${locale} strings aren't in the build, so its controls stay in English in that language.`);
  }
  const kept = new Set(["en-US", ...LAZY_ARIA_LOCALES].map((l) => marker[l]));
  for (const [locale, words] of Object.entries(marker)) {
    if (!kept.has(words) && (startup.includes(words) || later.includes(words))) problems.push(`React Aria's ${locale} strings are in the build; @react-aria/optimize-locales-plugin in vite.config.ts should leave them out.`);
  }
  return problems;
}

/** A production build swaps each message id for a short key (scripts/vite-i18n.mjs); any id left at startup means it didn't. */
function idsAtStartup(dist, entries) {
  const ids = new Set();
  const walk = (tree, prefix) => {
    for (const [key, value] of Object.entries(tree ?? {})) {
      const id = prefix ? `${prefix}.${key}` : key;
      if (typeof value === "string" || typeof value?.other === "string") ids.add(id);
      else if (value && typeof value === "object") walk(value, id);
    }
  };
  walk(JSON.parse(readFileSync(join("src", "locales", "strings.en.json"), "utf8")), "");
  const startup = entries.map((f) => readFileSync(join(dist, f), "utf8")).join("\n");
  return [...new Set([...startup.matchAll(/["'`]([a-z][A-Za-z0-9]*(?:\.[a-z][A-Za-z0-9]*)+)["'`]/g)].map((m) => m[1]).filter((id) => ids.has(id)))];
}

const kb = (bytes) => `${(bytes / 1024).toFixed(1)} KB`;

async function main() {
  const dist = "dist";
  const entries = startupFiles(dist);
  if (entries.length === 0) {
    console.error(`No entry scripts found in ${dist}/index.html. Files: ${readdirSync(join(dist, "assets")).join(", ")}`);
    process.exit(1);
  }
  const files = entries.map((file) => ({ file, bytes: statSync(join(dist, file)).size }));
  const total = files.reduce((sum, f) => sum + f.bytes, 0);
  const kbTotal = Math.round(total / 1024);
  console.log(`Startup JavaScript: ${kbTotal} KB, ${total.toLocaleString("en-US")} bytes (budget ${BUDGET_KB} KB) in ${entries.join(", ")}`);

  // The entry is the page's first module script; the files after it are what it imports.
  const entry = entries[0];
  const { code, program } = parse(dist, entry);
  let lazy = null;
  try {
    lazy = await lazyOnly(code, program, await rolldownOf());
  } catch (e) {
    console.warn(`Couldn't tell how much of ${entry} only lazy pages use: ${e.message}`);
  }
  if (lazy) {
    const mapFile = join(dist, `${entry}.map`);
    const modules = existsSync(mapFile) ? byModule(code, lazy.declarations, JSON.parse(readFileSync(mapFile, "utf8"))) : null;
    console.log(
      `Only lazy pages use ${kb(lazy.bytes)} of it: ${lazy.declarations.length} declarations they import from ${entry} and nothing at startup runs. ` +
        `The list of what they import from it is another ${kb(lazy.exportList.bytes)} (${lazy.exportList.names} names).`,
    );
    if (modules) for (const m of modules.slice(0, 20)) console.log(`  ${kb(m.bytes).padStart(8)}  ${m.module}${m.names.length ? `: ${m.names.join(", ")}` : ""}`);
    else if (lazy.declarations.length) console.log("  To see which modules they come from, build with `pnpm exec vite build --sourcemap hidden` and run this again.");
    lazy = {
      kb: Math.round(lazy.bytes / 102.4) / 10,
      declarations: lazy.declarations.length,
      exportList: { kb: Math.round(lazy.exportList.bytes / 102.4) / 10, names: lazy.exportList.names },
      ...(modules ? { modules: modules.map((m) => ({ module: m.module, kb: Math.round(m.bytes / 102.4) / 10, names: m.names })) } : {}),
    };
  }
  writeFileSync("bundle.json", JSON.stringify({ kb: kbTotal, bytes: total, budget: BUDGET_KB, files: files.map((f) => ({ file: f.file, kb: Math.round(f.bytes / 1024) })), ...(lazy ? { lazyOnly: lazy } : {}) }));

  const problems = await reactAriaProblems(dist, entries);
  for (const p of problems) console.error(p);
  if (problems.length === 0) console.log(`React Aria's strings: English at startup; ${LAZY_ARIA_LOCALES.join(", ")} in chunks of their own; no other language.`);

  const leftIds = idsAtStartup(dist, entries);
  if (leftIds.length) {
    const problem = `${leftIds.length} message ids are in the startup code, such as ${leftIds.slice(0, 3).join(", ")}; the build should have swapped them for short keys (scripts/vite-i18n.mjs).`;
    console.error(problem);
    problems.push(problem);
  }

  if (kbTotal > BUDGET_KB) {
    console.error(`Over budget by ${kbTotal - BUDGET_KB} KB. Load the new code on demand, or raise the budget in docs/performance.md and here with a reason.`);
    process.exit(1);
  }
  if (problems.length) process.exit(1);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) await main();
