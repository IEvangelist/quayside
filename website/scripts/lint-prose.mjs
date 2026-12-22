// Fails the site build on the mechanical AI-writing tropes from .github/skills/writing-whip/SKILL.md.
// The judgment calls (tricolons, fragments, promotional tone) are on the writer.
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const site = join(dirname(fileURLToPath(import.meta.url)), "..");
const repo = join(site, "..");
const docs = join(site, "content", "docs");
const blog = join(site, "content", "blog");
const copy = ["src/features.ts", "src/pages/Landing.tsx", "src/pages/NotFound.tsx", "src/components/ui.tsx", "src/components/DocsLayout.tsx", "src/pages/Doc.tsx", "src/pages/Blog.tsx", "src/blog.ts"].map((f) => join(site, f));

const words = [
  "delve", "tapestry", "landscape", "paradigm", "synergy", "ecosystem", "seamless", "seamlessly", "robust", "leverage", "leverages", "utilize", "utilizes",
  "harness", "streamline", "quietly", "deeply", "fundamentally", "remarkably", "arguably", "certainly", "load-bearing", "game-changer", "unlock", "unlocks",
  "elevate", "empower", "effortless", "effortlessly", "supercharge", "blazing",
];
const phrases = [
  "it's worth noting", "it bears mentioning", "importantly,", "interestingly,", "notably,", "in conclusion", "to sum up", "in summary", "let's ", "think of it",
  "imagine a", "serves as", "stands as", "here's the", "here's what", "despite these challenges", "as we all know", "famously", "notoriously",
];

const problems = [];
const report = (file, line, message) => problems.push(`${relative(repo, file)}:${line}: ${message}`);

function check(file, { markdown }) {
  let fenced = false;
  readFileSync(file, "utf8")
    .split(/\r?\n/)
    .forEach((raw, i) => {
      const n = i + 1;
      if (/^\s*```/.test(raw)) fenced = !fenced;
      if (fenced) return;
      const line = raw.replace(/`[^`]*`/g, "``").replace(/<kbd>[^<]*<\/kbd>/g, "");
      if (/[—–]|\s--\s/.test(line)) report(file, n, "dash used as a pause or aside; use a comma, colon, parentheses or a new sentence");
      if (/[“”‘’]/.test(line)) report(file, n, "smart quote; type straight quotes");
      const lower = line.toLowerCase();
      for (const w of words) if (new RegExp(`\\b${w}\\b`).test(lower)) report(file, n, `"${w}"`);
      for (const p of phrases) if (lower.includes(p)) report(file, n, `"${p.trim()}"`);
      if (/\b(?:isn't|is not|aren't|it's not)\b[^.]{0,60}[.;:,]\s+(?:it's|it is|they're)\b/i.test(line)) report(file, n, `"not X, it's Y" framing`);
      if (!markdown) return;
      if (/^\s*[-*]\s+\*\*/.test(raw)) report(file, n, "bold-first bullet");
      const h = /^#{1,6}\s+(.*)$/.exec(raw);
      if (h) {
        const text = h[1].trim();
        if (/^(where|what|why|how|when|who)\b/i.test(text)) report(file, n, `heading starts with a Wh-word: "${text}"`);
        const caps = text.split(/\s+/).slice(1).filter((w) => /^[a-z]/i.test(w) && w.length > 3);
        if (caps.length >= 2 && caps.every((w) => /^[A-Z]/.test(w))) report(file, n, `title case heading: "${text}"`);
      }
    });
}

for (const dir of [docs, blog]) for (const f of readdirSync(dir).filter((f) => f.endsWith(".md"))) check(join(dir, f), { markdown: true });
for (const f of copy) check(f, { markdown: false });

if (problems.length) {
  console.error(`Prose check failed (see .github/skills/writing-whip/SKILL.md):\n${problems.map((p) => `  ${p}`).join("\n")}`);
  process.exit(1);
}
console.log("Prose check passed.");
