import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { parseSync } from "vite";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { byModule, lazyOnly, rolldownOf, startupFiles } from "./check-bundle.mjs";

const dirs = [];
afterAll(() => dirs.forEach((dir) => rmSync(dir, { recursive: true, force: true })));
function folder(files) {
  const dir = mkdtempSync(join(tmpdir(), "quayside-bundle-"));
  dirs.push(dir);
  for (const [file, text] of Object.entries(files)) {
    mkdirSync(join(dir, file, ".."), { recursive: true });
    writeFileSync(join(dir, file), text);
  }
  return dir;
}

describe("startupFiles", () => {
  it("follows the entry's static imports, since the page lists only the entry, and leaves lazy chunks out", () => {
    const dist = folder({
      "index.html": `<script src="/boot.js"></script><script type="module" crossorigin src="/assets/index.js"></script>`,
      "assets/index.js": `import{t as e}from"./runtime.js";export*from"./shared.js";e(),import("./page.js");`,
      "assets/runtime.js": `import"./helpers.js";export const t=()=>1;`,
      "assets/helpers.js": `export const h=1;`,
      "assets/shared.js": `import{t}from"./runtime.js";export const s=t;`,
      "assets/page.js": `import"./later.js";`,
      "assets/later.js": ``,
    });
    expect(startupFiles(dist)).toEqual(["assets/index.js", "assets/runtime.js", "assets/helpers.js", "assets/shared.js"]);
  });
});

describe("lazyOnly and byModule", () => {
  let rolldown;
  let built;
  beforeAll(async () => {
    rolldown = await rolldownOf();
    // An app whose entry and lazy page share a module: Rolldown puts the module in the entry whole,
    // so the page's helper loads at startup and the page imports it from the entry.
    const src = folder({
      "main.js": `import { greet } from "./shared.js";\ndocument.title = greet("there");\ndocument.addEventListener("click", () => import("./page.js"));\n`,
      "page.js": `import { greet, pageOnly } from "./shared.js";\nconsole.log(pageOnly([3, 1, 2]), greet("page"));\n`,
      "shared.js": `export function greet(name) {\n  return "Hello, " + name;\n}\nexport function pageOnly(values) {\n  return values.toSorted().map((v) => v * 2).join(" and ");\n}\n`,
    });
    const bundle = await rolldown({ input: join(src, "main.js"), logLevel: "silent" });
    const { output } = await bundle.generate({ format: "esm", minify: true, sourcemap: true, entryFileNames: "index.js", chunkFileNames: "[name].js" });
    await bundle.close();
    built = output.find((o) => o.type === "chunk" && o.isEntry);
  });

  it("finds what the entry keeps only because a lazy chunk imports it, and the list of names it exports", async () => {
    const { program } = parseSync("index.js", built.code, { lang: "js", sourceType: "module" });
    const lazy = await lazyOnly(built.code, program, rolldown);
    expect(lazy.declarations).toHaveLength(1);
    expect(built.code.slice(lazy.declarations[0].start, lazy.declarations[0].end)).toContain("toSorted");
    expect(lazy.bytes).toBe(Buffer.byteLength(built.code.slice(lazy.declarations[0].start, lazy.declarations[0].end)));
    expect(lazy.exportList.names).toBe(2);
  });

  it("names the module and declaration each came from, through the entry's source map", async () => {
    const { program } = parseSync("index.js", built.code, { lang: "js", sourceType: "module" });
    const lazy = await lazyOnly(built.code, program, rolldown);
    const modules = byModule(built.code, lazy.declarations, built.map);
    expect(modules).toEqual([{ module: expect.stringMatching(/shared\.js$/), bytes: lazy.bytes, names: ["pageOnly"] }]);
  });

  it("counts a declarator that shares its statement with startup code, and none that startup runs", async () => {
    const code = `import{r as e}from"./runtime.js";function a(){return 1}function b(){return a()+e()}function c(){return 2}function d(){return c()}var f=1,g=function(){return d()},h=b();console.log(h,f);export{a as x,g as y};`;
    const { program } = parseSync("index.js", code, { lang: "js", sourceType: "module" });
    const lazy = await lazyOnly(code, program, rolldown);
    const texts = lazy.declarations.map((d) => code.slice(d.start, d.end));
    expect(texts).toEqual(["function c(){return 2}", "function d(){return c()}", "g=function(){return d()}"]);
    expect(lazy.bytes).toBe(texts.join("").length + 1);
  });
});
