// Writes the docs as plain Markdown for people and agents: docs/<slug>.md for every page,
// llms.txt (an index, per llmstxt.org) and llms-full.txt (every page in one file). Called by
// build.mjs; the page-actions menu on each doc links to and copies these files.
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { htmlText } from "./html-text.mjs";
import { docExists } from "./markdown.mjs";
import { diagramMarkdown } from "../src/diagrams.mjs";
import { palettesMarkdown } from "../src/palettes.mjs";

const markdownText = (text) => text.replace(/[&<>]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;" })[c]);
const tableCell = (text) => markdownText(text).replace(/[\\|]/g, "\\$&");

function frontmatter(raw) {
  const m = /^---\r?\n([\s\S]*?)\r?\n---\r?\n?/.exec(raw);
  return m ? raw.slice(m[0].length) : raw;
}

/** Resolves the site-only directives and makes every link absolute, so the file reads anywhere. */
function portable(body, { site, shots, compat }) {
  let fenced = false;
  return body
    .split(/\r?\n/)
    .map((line) => {
      if (/^\s*(```|~~~)/.test(line)) fenced = !fenced;
      if (fenced) return line;
      const shot = /^::shot\s+([\w-]+)(?:\s*\|\s*(.+))?\s*$/.exec(line);
      if (shot) {
        const s = shots[shot[1]];
        return s ? `![${s.alt}](${site}${s.light})` : "";
      }
      const eng = /^::engines\s+(.+?)\s*$/.exec(line);
      if (eng) {
        const row = compat.rows.find((r) => r.key.toLowerCase().includes(eng[1].toLowerCase()));
        if (!row) return "";
        const names = { wslc: "WSL Containers", docker: "Docker Engine", podman: "Podman", apple: "Apple Containers", windows: "Windows Containers" };
        const cells = Object.entries(row.engines).map(([k, v]) => `${names[k]}: ${v.label}${v.note ? ` (${v.note})` : ""}`);
        return `> Engine support for ${markdownText(row.workflowText)}: ${cells.join("; ")}.`;
      }
      const dia = /^::diagram\s+([\w-]+)(?:\s*\|\s*(.+))?\s*$/.exec(line);
      if (dia) return diagramMarkdown(dia[1], dia[2]);
      if (/^::palettes\s*$/.test(line)) return palettesMarkdown(shots, site);
      return line.replace(/\[([^\]]+)\]\(\/docs\/([\w-]+)[^)]*\)/g, (m, text, slug) => (docExists(slug) ? m : text)).replace(/\]\(\/(?!\/)/g, `](${site}`).replace(/<kbd>([^<]*)<\/kbd>/g, "$1");
    })
    .join("\n")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
}

function compatibilityMd(compat) {
  const names = ["WSL Containers", "Docker Engine", "Podman", "Apple Containers", "Windows Containers"];
  const cell = (v) => `${v.label}${v.note ? ` (${v.note})` : ""}`;
  const rows = compat.rows.map(
    (r) =>
      `| ${tableCell(r.workflowText)} | ${tableCell(cell(r.engines.wslc))} | ${tableCell(cell(r.engines.docker))} | ${tableCell(cell(r.engines.podman))} | ${tableCell(cell(r.engines.apple))} | ${tableCell(cell(r.engines.windows))} | ${tableCell(r.evidenceText)} |`,
  );
  return [markdownText(htmlText(compat.intro)).replace(/\n(?=Legend)/, "\n\n"), "", `| Workflow | ${names.join(" | ")} | How it was checked |`, "|---|---|---|---|---|---|---|", ...rows].join("\n");
}

function shortcutsMd(shortcutList, groups) {
  const table = (items) => ["| Action | Keys |", "|---|---|", ...items.map((s) => `| ${s.label} | ${s.keys.join(" + ")} |`)].join("\n");
  return [
    "Press ? anywhere in Quayside to see the shortcuts for where you are.",
    "",
    "While you type in a terminal, shortcuts that use Ctrl or Alt go to the shell: Ctrl + K deletes to the end of the line there instead of opening the command palette. F6 moves focus out of the terminal, and the shortcuts work again. On macOS, shortcuts with Command work in a terminal too.",
    "",
    "## Everywhere",
    "",
    table(shortcutList),
    ...groups.flatMap((g) => ["", `## ${g.title}`, "", table(g.items)]),
  ].join("\n");
}

function galleryMd(sections, shots, site) {
  return sections
    .flatMap((s) => [
      `## ${s.title}`,
      "",
      ...s.shots.map((id) => `- ${markdownText(shots[id].alt)} ([light](${site}${shots[id].light}), [dark](${site}${shots[id].dark}))`),
      "",
    ])
    .join("\n")
    .trim();
}

/**
 * @param {object} o
 * @param {{ slug: string, title: string, description: string, group: string }[]} o.pages docs in nav order
 */
export function writeMarkdown({ dist, repo, site, siteUrl, pages, shortcutList, shortcutGroups, gallery, release }) {
  const gen = join(site, "src", "generated");
  const shots = JSON.parse(readFileSync(join(gen, "shots.json"), "utf8"));
  const compat = JSON.parse(readFileSync(join(gen, "compatibility.json"), "utf8"));
  const ctx = { site: siteUrl, shots, compat };

  const bodies = new Map();
  for (const p of pages) {
    let body;
    if (p.slug === "compatibility") body = compatibilityMd(compat);
    else if (p.slug === "keyboard-shortcuts") body = shortcutsMd(shortcutList, shortcutGroups);
    else if (p.slug === "gallery") body = galleryMd(gallery, shots, siteUrl);
    else if (p.slug === "release-notes") body = portable(frontmatter(readFileSync(join(gen, "release-notes.md"), "utf8")), ctx);
    else body = portable(frontmatter(readFileSync(join(site, "content", "docs", `${p.slug}.md`), "utf8")), ctx);
    const doc = `# ${p.title}\n\n> ${p.description}\n\nSource: ${siteUrl}docs/${p.slug}\n\n${body}\n`;
    bodies.set(p.slug, doc);
    writeFileSync(join(dist, "docs", `${p.slug}.md`), doc);
  }

  const groups = [...new Set(pages.map((p) => p.group))];
  const index = [
    "# Quayside",
    "",
    "> Quayside is a native Windows desktop app for running Linux containers on WSL Containers, Docker Engine, Podman or Apple's containers, without Docker Desktop, an account or telemetry. It's free and open source (MIT).",
    "",
    `The latest release is ${release.version}. Every feature says whether the active engine supports it; the engine compatibility page has the evidence for each one. Each page below is plain Markdown.`,
    "",
    ...groups.flatMap((g) => [`## ${g}`, "", ...pages.filter((p) => p.group === g).map((p) => `- [${p.title}](${siteUrl}docs/${p.slug}.md): ${p.description}`), ""]),
    "## Optional",
    "",
    `- [Every docs page in one file](${siteUrl}llms-full.txt)`,
    `- [Source code](https://github.com/IEvangelist/quayside)`,
    `- [Download the latest release](${release.url})`,
    "",
  ].join("\n");
  writeFileSync(join(dist, "llms.txt"), index);
  writeFileSync(join(dist, "llms-full.txt"), `# Quayside documentation\n\n> Every page of the Quayside docs, from ${siteUrl}\n\n${[...bodies.values()].join("\n---\n\n")}`);
  return pages.length;
}
