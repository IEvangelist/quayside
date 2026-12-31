// Vite plugin that turns Markdown into modules at build time.
//   import doc from "./page.md"          -> { meta, headings, html }
//   import doc from "./page.md?meta"     -> { meta, headings, shots }   (navigation, sharing)
//   import doc from "./page.md?search"   -> { meta, sections }          (search index)
// Directives, each on its own line outside code fences:
//   ::shot <id> [| caption]     a theme-aware screenshot from website/src/generated/shots.json
//   ::engines <workflow text>   live engine support for a row of docs/compatibility.md
//   ::diagram <id> [| caption]  a theme-aware diagram from website/src/diagrams.mjs
//   ::palettes                  a screenshot in every palette, from website/src/palettes.mjs
// GitHub-style callouts (> [!NOTE], [!TIP], [!WARNING], [!IMPORTANT]) and fenced code highlighted
// by Shiki in both themes. A chain of bold UI names listed in website/src/app-links.mjs, such as
// **Extensions** > **Marketplace**, becomes a quayside://open link to that page in the app.
import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { Marked } from "marked";
import { createHighlighter } from "shiki";
import { linkAppChains } from "../src/app-links.mjs";
import { lampSvg, lampTone, matrixEngines } from "../src/lamps.mjs";
import { diagramHtml } from "../src/diagrams.mjs";
import { paletteShotIds, palettesHtml } from "../src/palettes.mjs";
import { htmlText } from "./html-text.mjs";

const site = join(dirname(fileURLToPath(import.meta.url)), "..");
const generated = join(site, "src", "generated");
const langs = ["powershell", "bash", "shell", "yaml", "json", "jsonc", "dockerfile", "ts", "tsx", "js", "ini", "toml", "rust", "nginx", "text"];

const generatedDocs = ["compatibility", "keyboard-shortcuts", "release-notes", "gallery"];
export function docExists(slug) {
  return generatedDocs.includes(slug) || existsSync(join(site, "content", "docs", `${slug}.md`));
}

export function slugify(html) {
  return htmlText(html)
    .toLowerCase()
    .replace(/[^\p{L}\p{N}\s-]/gu, "")
    .trim()
    .replace(/\s+/g, "-");
}

const plain = (html) => htmlText(html, { separateTags: true }).replace(/\s+/g, " ");

const escape = (s) => String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

function frontmatter(raw) {
  const m = /^---\r?\n([\s\S]*?)\r?\n---\r?\n?/.exec(raw);
  if (!m) return { meta: {}, body: raw };
  const meta = {};
  for (const line of m[1].split(/\r?\n/)) {
    const kv = /^(\w[\w-]*):\s*(.*)$/.exec(line);
    if (kv) meta[kv[1]] = kv[2].replace(/^["']|["']$/g, "");
  }
  return { meta, body: raw.slice(m[0].length) };
}

function loadJson(name, fallback) {
  const file = join(generated, name);
  return existsSync(file) ? JSON.parse(readFileSync(file, "utf8")) : fallback;
}

export function shotHtml(base, shots, id, caption) {
  const shot = shots[id];
  if (!shot) {
    return `<figure class="shot shot-missing"><div class="shot-frame"><p>Screenshot <code>${escape(id)}</code> is captured from the demo build (<code>pnpm site:shots</code>).</p></div>${caption ? `<figcaption>${escape(caption)}</figcaption>` : ""}</figure>`;
  }
  const alt = escape(shot.alt || caption || id);
  const img = (theme) =>
    `<img class="shot-${theme}" src="${base}${shot[theme]}" alt="${alt}" width="${shot.width}" height="${shot.height}" loading="lazy" decoding="async">`;
  return `<figure class="shot"><div class="shot-frame"><button type="button" class="shot-zoom" aria-label="Enlarge screenshot" aria-description="${alt}">${img("light")}${img("dark")}</button></div>${caption ? `<figcaption>${escape(caption)}</figcaption>` : ""}</figure>`;
}

export function supportHtml(compat, query) {
  const row = compat.rows.find((r) => r.key.toLowerCase().includes(query.toLowerCase()));
  if (!row) throw new Error(`::engines "${query}" doesn't match a row in docs/compatibility.md`);
  const items = matrixEngines
    .map((e) => {
      const s = row.engines[e.kind];
      return `<li class="lamp" data-tone="${lampTone[s.status]}">${lampSvg(s.status, 14)}<span><span class="support-engine">${e.name}</span> <strong>${escape(s.label)}</strong>${s.note ? ` <span class="support-note">${escape(s.note)}</span>` : ""}</span></li>`;
    })
    .join("");
  return `<div class="support"><p class="support-title">Engine support: ${row.workflow}</p><ul>${items}</ul></div>`;
}

export function markdown({ base }) {
  let highlighter;
  const ready = () => (highlighter ??= createHighlighter({ themes: ["github-light", "github-dark"], langs }));

  async function render(raw) {
    const hl = await ready();
    const shots = loadJson("shots.json", {});
    const compat = loadJson("compatibility.json", { rows: [] });
    const { meta, body } = frontmatter(raw);

    let fenced = false;
    const shotIds = [];
    // Screenshots on consecutive lines (blank lines between are fine) render as one group.
    const out = [];
    let group = null;
    for (const line of body.split(/\r?\n/)) {
      if (/^\s*(```|~~~)/.test(line)) fenced = !fenced;
      const shot = !fenced && /^::shot\s+([\w-]+)(?:\s*\|\s*(.+))?\s*$/.exec(line);
      if (shot) {
        shotIds.push(shot[1]);
        const html = shotHtml(base, shots, shot[1], shot[2]);
        if (group) group.push(html);
        else out.push((group = [html]));
        continue;
      }
      if (group && !fenced && line.trim() === "") continue;
      if (group) out.push("");
      group = null;
      const eng = !fenced && /^::engines\s+(.+?)\s*$/.exec(line);
      const dia = !fenced && /^::diagram\s+([\w-]+)(?:\s*\|\s*(.+))?\s*$/.exec(line);
      if (!fenced && /^::palettes\s*$/.test(line)) {
        shotIds.push(...paletteShotIds);
        out.push(`\n${palettesHtml(base, shots)}\n`);
        continue;
      }
      out.push(eng ? `\n${supportHtml(compat, eng[1])}\n` : dia ? `\n${diagramHtml(dia[1], dia[2])}\n` : line);
    }
    const source = out
      .map((x) => (Array.isArray(x) ? (x.length > 1 ? `\n<div class="shot-group">${x.join("")}</div>\n` : `\n${x[0]}\n`) : x))
      .join("\n");

    const headings = [];
    // Repeated headings get -1, -2 suffixes, as on GitHub, so every anchor is unique on the page.
    const slugCount = new Map();
    const md = new Marked({ gfm: true });
    md.use({
      renderer: {
        heading({ tokens, depth }) {
          const html = this.parser.parseInline(tokens);
          const base = slugify(html);
          const n = slugCount.get(base) ?? 0;
          slugCount.set(base, n + 1);
          const id = n ? `${base}-${n}` : base;
          if (depth === 2 || depth === 3) headings.push({ depth, id, text: htmlText(html) });
          return `<h${depth} id="${id}"><a class="anchor" href="#${id}" aria-hidden="true" tabindex="-1">#</a>${html}</h${depth}>\n`;
        },
        code({ text, lang }) {
          const language = langs.includes(lang ?? "") ? lang : "text";
          const html = hl.codeToHtml(text, { lang: language, themes: { light: "github-light", dark: "github-dark" }, defaultColor: false });
          return `<div class="code" data-lang="${escape(language)}">${html}</div>\n`;
        },
        blockquote({ tokens }) {
          const inner = this.parser.parse(tokens);
          const m = /^<p>\[!(NOTE|TIP|WARNING|IMPORTANT|CAUTION)\]\s*/.exec(inner);
          if (!m) return `<blockquote>${inner}</blockquote>\n`;
          const kind = m[1].toLowerCase();
          const title = { note: "Note", tip: "Tip", warning: "Warning", important: "Important", caution: "Caution" }[kind];
          return `<aside class="callout" data-kind="${kind}"><p class="callout-title">${title}</p><p>${inner.slice(m[0].length)}</aside>\n`;
        },
        link({ href, title, tokens }) {
          const text = this.parser.parseInline(tokens);
          // Until a docs page is written, links to it stay plain text rather than 404.
          const target = /^\/docs\/([\w-]+)/.exec(href)?.[1];
          if (target && !docExists(target)) return text;
          const internal = href.startsWith("/") && !href.startsWith("//");
          const url = internal ? `${base}${href.slice(1)}` : href;
          const external = /^https?:/.test(href);
          return `<a href="${escape(url)}"${title ? ` title="${escape(title)}"` : ""}${external ? ' class="ext"' : ""}>${text}</a>`;
        },
        table(token) {
          // Code in a cell wraps only between words, so a path or command never splits at a hyphen.
          const cell = (c) => this.parser.parseInline(c.tokens).replace(/<code>([^<]*)<\/code>/g, (_, code) => `<code>${code.split(" ").map((w) => (w ? `<span class="nobr">${w}</span>` : w)).join(" ")}</code>`);
          const head = token.header.map((c) => `<th${c.align ? ` style="text-align:${c.align}"` : ""}>${cell(c)}</th>`).join("");
          // Each cell carries its column's header, which phones show beside it when rows stack.
          const labels = token.header.map((c) => escape(plain(this.parser.parseInline(c.tokens))));
          const rows = token.rows
            .map((r) => `<tr>${r.map((c, i) => `<td data-label="${labels[i] ?? ""}"${c.align ? ` style="text-align:${c.align}"` : ""}><div>${cell(c)}</div></td>`).join("")}</tr>`)
            .join("");
          return `<div class="table-wrap" role="region" aria-label="Table" tabindex="0"><table class="stack-table"><thead><tr>${head}</tr></thead><tbody>${rows}</tbody></table></div>\n`;
        },
      },
    });
    const html = linkAppChains(await md.parse(source));
    const text = plain(html);
    // Sections for search: the text under each h2/h3, keyed by its anchor.
    const sections = [];
    const parts = html.split(/(?=<h[23] id=")/);
    for (const part of parts) {
      const h = /^<h[23] id="([^"]+)">([\s\S]*?)<\/h[23]>/.exec(part);
      const body = plain(h ? part.slice(h[0].length) : part);
      if (!h && !body) continue;
      sections.push({ id: h ? h[1] : "", heading: h ? plain(h[2]) : "", text: body });
    }
    return { meta, headings, html, text, sections, shots: shotIds };
  }

  return {
    name: "quayside-markdown",
    enforce: "pre",
    async load(id) {
      const [file, query = ""] = id.split("?");
      if (!file.endsWith(".md") || /(^|&)raw\b/.test(query)) return null;
      this.addWatchFile(join(generated, "shots.json"));
      this.addWatchFile(join(generated, "compatibility.json"));
      const doc = await render(readFileSync(file, "utf8"));
      const params = new URLSearchParams(query);
      const out = params.has("meta")
        ? { meta: doc.meta, headings: doc.headings, shots: doc.shots, words: doc.text.split(/\s+/).filter(Boolean).length }
        : params.has("search")
          ? { meta: doc.meta, sections: doc.sections }
          : { meta: doc.meta, headings: doc.headings, html: doc.html };
      return `export default ${JSON.stringify(out)};`;
    },
  };
}
