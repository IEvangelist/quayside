// Release notes in pieces. A change people using Quayside would notice gets a file of its own in
// changes/ (changes/README.md has the format), so changes that land together never edit the same
// lines of CHANGELOG.md. A release merges the files, and anything still under ## [Unreleased], into
// its section. docs/releasing.md has the steps.
//
//   node scripts/changelog.mjs check [--release <version>]
//       Fails on a malformed fragment, or a released section of CHANGELOG.md that differs from the
//       copy in its tag. With --release, also fails unless that version has a section and every
//       fragment has been merged into it. Needs the release tags (git fetch --tags).
//   node scripts/changelog.mjs preview
//       Prints the next release's notes: ## [Unreleased] and every fragment, grouped by section.
//   node scripts/changelog.mjs release <version> [--date <yyyy-mm-dd>]
//       Writes those notes into CHANGELOG.md as ## [<version>] - <date> and deletes the fragments.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
export const FRAGMENTS_DIR = join(ROOT, "changes");
/** Released sections changed on purpose after their tag, pinned to the text they have now. */
export const REWRITES_FILE = join(ROOT, "scripts", "changelog-rewrites.json");
/** The sections a release's notes end with, in this order. Themes come before them. */
export const LAST_SECTIONS = ["Other changes", "Other fixes"];
const VERSION = /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/;

const sectionKey = (heading) => heading.trim().replace(/\s+/g, " ").toLowerCase();
const isList = (block) => /^\s*[-*] /.test(block);
export const sha256 = (text) => createHash("sha256").update(text).digest("hex");

/** A fragment's section and notes: front matter between `---` lines, then Markdown. */
export function parseFragment(text, file = "fragment") {
  const lines = text.replace(/^\uFEFF/, "").split(/\r?\n/);
  const fail = (why) => {
    throw new Error(`${file}: ${why}`);
  };
  if (lines[0].trim() !== "---") fail("starts with front matter: a line of ---, then section: <heading>, then ---");
  const end = lines.findIndex((line, i) => i > 0 && line.trim() === "---");
  if (end < 0) fail("has no --- line closing its front matter");
  const meta = {};
  for (const line of lines.slice(1, end)) {
    if (!line.trim()) continue;
    const field = /^([A-Za-z][\w-]*):\s*(.*?)\s*$/.exec(line);
    if (!field) fail(`front matter line "${line}" isn't key: value`);
    meta[field[1]] = field[2].replace(/^(["'])(.*)\1$/, "$2");
  }
  const unknown = Object.keys(meta).filter((key) => key !== "section");
  if (unknown.length) fail(`front matter has ${unknown.join(", ")}; section is the only key`);
  const section = meta.section?.trim();
  if (!section) fail("names no section, such as section: Other fixes");
  if (section.startsWith("#")) fail(`section is the heading's text, without the ###: section: ${section.replace(/^#+\s*/, "")}`);
  if (sectionKey(section) === "unreleased") fail("section names a ### heading inside the release, such as Other fixes");
  const body = lines.slice(end + 1).join("\n").trim();
  if (!body) fail("has no notes after its front matter");
  const heading = body.split("\n").find((line) => /^#{1,3}\s/.test(line));
  if (heading) fail(`has the heading "${heading}"; the section in its front matter is its heading`);
  return { file, section, body };
}

/** Every fragment in a folder, in file name order. README.md explains them and isn't one. */
export function readFragments(dir = FRAGMENTS_DIR) {
  if (!existsSync(dir)) return [];
  return readdirSync(dir)
    .filter((name) => name.endsWith(".md") && name.toLowerCase() !== "readme.md")
    .sort()
    .map((name) => parseFragment(readFileSync(join(dir, name), "utf8"), `changes/${name}`));
}

/** CHANGELOG.md as what comes before ## [Unreleased], the notes under it, and the released sections after. */
export function splitChangelog(changelog) {
  const lines = changelog.split(/\r?\n/);
  const start = lines.findIndex((line) => /^## \[Unreleased\]/i.test(line));
  if (start < 0) throw new Error("CHANGELOG.md has no ## [Unreleased] section");
  const next = lines.findIndex((line, i) => i > start && line.startsWith("## "));
  const end = next < 0 ? lines.length : next;
  return {
    head: lines.slice(0, start).join("\n").trimEnd(),
    unreleased: lines.slice(start + 1, end).join("\n").trim(),
    released: lines.slice(end).join("\n").trim(),
  };
}

/** Markdown cut at its ### headings: the text before the first one, then each heading and its notes. */
export function bySection(markdown) {
  const lead = [];
  const sections = [];
  for (const line of markdown.split(/\r?\n/)) {
    const heading = /^###\s+(.+?)\s*$/.exec(line);
    if (heading) sections.push({ heading: heading[1], lines: [] });
    else (sections.at(-1)?.lines ?? lead).push(line);
  }
  return { lead: lead.join("\n").trim(), sections: sections.map(({ heading, lines }) => ({ heading, body: lines.join("\n").trim() })) };
}

/** Notes one after another under one heading: a list after a list continues it, anything else starts a paragraph. */
function joinNotes(bodies) {
  return bodies.reduce((out, body) => (out ? `${out}${isList(out.split(/\n\s*\n/).at(-1)) && isList(body) ? "\n" : "\n\n"}${body}` : body), "");
}

/**
 * The next release's notes: what's under ## [Unreleased], then each fragment under its section.
 * Sections keep the order they first appear in, Unreleased's first, and Other changes and Other
 * fixes come last.
 */
export function mergeNotes(unreleased, fragments) {
  const { lead, sections } = bySection(unreleased);
  const groups = [];
  const add = (heading, body) => {
    if (!body) return;
    let group = groups.find((g) => sectionKey(g.heading) === sectionKey(heading));
    if (!group) groups.push((group = { heading, bodies: [] }));
    group.bodies.push(body);
  };
  for (const { heading, body } of sections) add(heading, body);
  for (const { section, body } of [...fragments].sort((a, b) => (a.file < b.file ? -1 : a.file > b.file ? 1 : 0))) add(section, body);
  const last = LAST_SECTIONS.map(sectionKey);
  const ordered = [
    ...groups.filter((g) => !last.includes(sectionKey(g.heading))),
    ...last.flatMap((key) => groups.filter((g) => sectionKey(g.heading) === key)),
  ];
  return [lead, ...ordered.map((g) => `### ${g.heading}\n\n${joinNotes(g.bodies)}`)].filter(Boolean).join("\n\n");
}

/** CHANGELOG.md with the next release's notes under `## [version] - date`, below an empty ## [Unreleased]. */
export function releaseChangelog(changelog, fragments, version, date) {
  if (!VERSION.test(version)) throw new Error(`"${version}" isn't a version like 0.14.0 or 0.14.0-preview.1`);
  if (!/^\d{4}-\d{2}-\d{2}$/.test(date)) throw new Error(`"${date}" isn't a date like 2027-01-05`);
  if (changelog.split(/\r?\n/).some((line) => line.startsWith(`## [${version}]`))) throw new Error(`CHANGELOG.md already has a ## [${version}] section`);
  const { head, unreleased, released } = splitChangelog(changelog);
  const notes = mergeNotes(unreleased, fragments);
  if (!notes) throw new Error("There's nothing to release: ## [Unreleased] is empty and changes/ has no fragments");
  const text = [head, "## [Unreleased]", `## [${version}] - ${date}`, notes, released].filter(Boolean).join("\n\n");
  return `${text}\n`.replace(/\n/g, changelog.includes("\r\n") ? "\r\n" : "\n");
}

/** A section with its heading, or null, with line endings and the blank lines around it evened out. */
export function sectionText(changelog, version) {
  const lines = changelog.split(/\r?\n/);
  const start = lines.findIndex((line) => line.startsWith(`## [${version}]`));
  if (start < 0) return null;
  const end = lines.findIndex((line, i) => i > start && line.startsWith("## "));
  return lines
    .slice(start, end < 0 ? undefined : end)
    .join("\n")
    .trim();
}

function firstDifference(before, after) {
  const [a, b] = [before.split("\n"), after.split("\n")];
  const i = a.findIndex((line, n) => line !== b[n]);
  const at = i < 0 ? a.length : i;
  const cut = (line) => (line === undefined ? "(nothing)" : JSON.stringify(line.length > 120 ? `${line.slice(0, 117)}...` : line));
  return `line ${at + 1} of the section was ${cut(a[at])} and is now ${cut(b[at])}`;
}

/**
 * Released sections that no longer match the copy in their release's tag. `tagged` maps each
 * tagged version to CHANGELOG.md as it was at the tag. `rewrites` pins sections changed on purpose:
 * the hash of the text each has now, or `removed`.
 */
export function releasedEdits(changelog, tagged, rewrites = {}) {
  const problems = [];
  for (const [version, then] of tagged) {
    const before = sectionText(then, version);
    if (before === null) continue;
    const now = sectionText(changelog, version);
    const pinned = rewrites[version];
    if (now === before || (now === null && pinned?.removed) || (now !== null && pinned?.sha256 === sha256(now))) continue;
    problems.push({ version, sha256: now === null ? null : sha256(now), detail: now === null ? "the section was removed" : firstDifference(before, now) });
  }
  return problems;
}

const git = (...args) => execFileSync("git", args, { cwd: ROOT, encoding: "utf8", maxBuffer: 64 << 20, stdio: ["ignore", "pipe", "pipe"] });

/** CHANGELOG.md as each release tag has it, by version. Tags from before the changelog are left out. */
function taggedChangelogs() {
  const tagged = new Map();
  for (const tag of git("tag", "--list", "v*").split(/\r?\n/).filter(Boolean)) {
    const version = tag.slice(1);
    if (!VERSION.test(version)) continue;
    try {
      tagged.set(version, git("show", `${tag}:CHANGELOG.md`));
    } catch {
      // A tag from before CHANGELOG.md existed.
    }
  }
  return tagged;
}

function check(release) {
  const changelog = readFileSync(join(ROOT, "CHANGELOG.md"), "utf8");
  const problems = [];
  const fragments = [];
  try {
    splitChangelog(changelog);
  } catch (error) {
    problems.push(error.message);
  }
  for (const name of existsSync(FRAGMENTS_DIR) ? readdirSync(FRAGMENTS_DIR).filter((n) => n.endsWith(".md") && n.toLowerCase() !== "readme.md").sort() : []) {
    try {
      fragments.push(parseFragment(readFileSync(join(FRAGMENTS_DIR, name), "utf8"), `changes/${name}`));
    } catch (error) {
      problems.push(error.message);
    }
  }
  const tagged = taggedChangelogs();
  if (!tagged.size) problems.push("Found no release tags to compare CHANGELOG.md with. Fetch them with git fetch --tags (in CI, check out with fetch-depth: 0).");
  const rewrites = existsSync(REWRITES_FILE) ? JSON.parse(readFileSync(REWRITES_FILE, "utf8")) : {};
  for (const edit of releasedEdits(changelog, tagged, rewrites)) {
    const pin = edit.sha256 ? `"${edit.version}": { "sha256": "${edit.sha256}", "why": "<reason>" }` : `"${edit.version}": { "removed": true, "why": "<reason>" }`;
    problems.push(
      `## [${edit.version}] differs from its copy in v${edit.version}: ${edit.detail}. Released notes stay as they shipped: put the section back ` +
        `(git show v${edit.version}:CHANGELOG.md) and add the change to a fragment in changes/. To keep a change made on purpose to every ` +
        `release, such as a product's new name, add ${pin} to scripts/changelog-rewrites.json.`,
    );
  }
  if (release) {
    if (sectionText(changelog, release) === null) problems.push(`CHANGELOG.md has no ## [${release}] section. Run node scripts/changelog.mjs release ${release}.`);
    if (fragments.length) problems.push(`changes/ still has ${fragments.map((f) => f.file).join(", ")}, which aren't in ${release}'s notes. Run node scripts/changelog.mjs release ${release} before tagging.`);
  }
  if (problems.length) {
    console.error(`Changelog check failed:\n${problems.map((p) => `  - ${p}`).join("\n")}`);
    process.exit(1);
  }
  const pinned = Object.keys(rewrites).filter((key) => VERSION.test(key)).length;
  console.log(
    `Changelog check passed: ${tagged.size} release tags, each released section as its tag has it (${pinned} rewritten on purpose, pinned in scripts/changelog-rewrites.json); ` +
      `${fragments.length} ${fragments.length === 1 ? "fragment" : "fragments"} waiting in changes/.`,
  );
}

function today() {
  const d = new Date();
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

function main() {
  const [command, ...args] = process.argv.slice(2);
  const option = (name) => {
    const i = args.indexOf(`--${name}`);
    return i < 0 ? undefined : args[i + 1];
  };
  const changelogPath = join(ROOT, "CHANGELOG.md");
  try {
    if (command === "check") return check(option("release")?.replace(/^v/, ""));
    if (command === "preview") {
      const notes = mergeNotes(splitChangelog(readFileSync(changelogPath, "utf8")).unreleased, readFragments());
      return process.stdout.write(notes ? `${notes}\n` : "Nothing for the next release yet.\n");
    }
    if (command === "release") {
      const version = args[0]?.replace(/^v/, "");
      if (!version || version.startsWith("--")) throw new Error("Name the version: node scripts/changelog.mjs release 0.14.0");
      const fragments = readFragments();
      writeFileSync(changelogPath, releaseChangelog(readFileSync(changelogPath, "utf8"), fragments, version, option("date") ?? today()));
      for (const { file } of fragments) rmSync(join(ROOT, file));
      console.log(
        `CHANGELOG.md has ## [${version}] with the Unreleased notes and ${fragments.length} ${fragments.length === 1 ? "fragment" : "fragments"}, which are deleted. ` +
          "Now give it a lead paragraph and order its themes (docs/releasing.md).",
      );
      return;
    }
  } catch (error) {
    console.error(error.message);
    process.exit(1);
  }
  console.error("Usage: node scripts/changelog.mjs check [--release <version>] | preview | release <version> [--date <yyyy-mm-dd>]");
  process.exit(2);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) main();
