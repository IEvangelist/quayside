// Writes the Flatpak's AppStream metainfo with a <release> for each version in CHANGELOG.md, newest
// first, so GNOME Software and KDE Discover show what changed in each release. build.sh runs it
// before building; the template is io.github.ievangelist.Quayside.metainfo.xml next to this file.
//
//   node packaging/flatpak/metainfo.mjs [--out packaging/flatpak/build]
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { REPO, changelogSection } from "../../scripts/release-notes.mjs";

export const APP_ID = "io.github.ievangelist.Quayside";
/** How many releases the metainfo lists. Software centers show the newest; the rest is history. */
const LIMIT = 10;
/** How many of a release's bullets go into its description. */
const MAX_ITEMS = 12;

const escape = (text) => text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");

/** Markdown in a changelog line as plain text: links keep their text, and trailing link lists go. */
export function plain(markdown) {
  return markdown
    .replace(/\s*\((?:\[[^\]]*\]\([^)]*\)(?:,\s*)?)+\)\s*$/, "")
    .replace(/\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/\*\*([^*]+)\*\*/g, "$1")
    .replace(/`([^`]+)`/g, "$1")
    .replace(/\s+/g, " ")
    .trim();
}

/** Every released version in the changelog, newest first, with its date. */
export function releases(changelog) {
  return [...changelog.matchAll(/^## \[(\d+\.\d+\.\d+(?:-[0-9A-Za-z.]+)?)\] - (\d{4}-\d{2}-\d{2})\s*$/gm)].map((m) => ({ version: m[1], date: m[2] }));
}

/** One release's notes as AppStream description markup: its lead paragraph and its bullets. */
export function description(body) {
  const blocks = body.split(/\n\s*\n/).map((b) => b.trim()).filter(Boolean);
  const lead = blocks.find((b) => !b.startsWith("#") && !b.startsWith("- "));
  const items = body
    .split(/\r?\n/)
    .filter((line) => line.startsWith("- "))
    .map((line) => plain(line.slice(2)))
    .filter(Boolean)
    .slice(0, MAX_ITEMS);
  const parts = [];
  if (lead) parts.push(`<p>${escape(plain(lead))}</p>`);
  if (items.length) parts.push(`<ul>${items.map((i) => `<li>${escape(i)}</li>`).join("")}</ul>`);
  return parts.join("");
}

/** The metainfo template with its empty <releases/> replaced by the changelog's newest releases. */
export function metainfo(template, changelog, repo = REPO) {
  if (!template.includes("<releases/>")) throw new Error("The metainfo template has no <releases/> to fill in.");
  const entries = releases(changelog)
    .slice(0, LIMIT)
    .map(({ version, date }) => {
      const notes = description(changelogSection(changelog, version) ?? "");
      const type = version.includes("-") ? ' type="development"' : "";
      return [
        `    <release version="${version}" date="${date}"${type}>`,
        `      <url type="details">https://github.com/${repo}/releases/tag/v${version}</url>`,
        notes ? `      <description>${notes}</description>` : null,
        "    </release>",
      ]
        .filter(Boolean)
        .join("\n");
    });
  if (!entries.length) throw new Error("CHANGELOG.md has no released versions.");
  return template.replace("<releases/>", `<releases>\n${entries.join("\n")}\n  </releases>`);
}

function main() {
  const here = dirname(fileURLToPath(import.meta.url));
  const root = join(here, "..", "..");
  const at = process.argv.indexOf("--out");
  const out = at > 0 ? process.argv[at + 1] : join(here, "build");
  const template = readFileSync(join(here, `${APP_ID}.metainfo.xml`), "utf8");
  const changelog = readFileSync(join(root, "CHANGELOG.md"), "utf8");
  mkdirSync(out, { recursive: true });
  const file = join(out, `${APP_ID}.metainfo.xml`);
  writeFileSync(file, metainfo(template, changelog, process.env.GITHUB_REPOSITORY || REPO));
  console.log(`Wrote ${file}`);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) main();
