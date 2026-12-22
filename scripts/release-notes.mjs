// Prints a version's release notes: its CHANGELOG.md section, then a generated footer with the
// compare link from the previous release, the contributors and the pull requests merged since.
// The release workflow uses the output for the GitHub release and the update dialog.
//
//   node scripts/release-notes.mjs 0.3.0
//
// Contributors come from GitHub's compare API through `gh`; without it the footer leaves them out.
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

export const REPO = "IEvangelist/quayside";
const repoUrl = (repo) => `https://github.com/${repo}`;

/** The body of a `## [version]` section, without its heading. */
export function changelogSection(changelog, version) {
  const lines = changelog.split(/\r?\n/);
  const start = lines.findIndex((l) => l.startsWith(`## [${version}]`));
  if (start < 0) return null;
  const end = lines.findIndex((l, i) => i > start && l.startsWith("## "));
  return lines
    .slice(start + 1, end < 0 ? undefined : end)
    .join("\n")
    .trim();
}

function parse(version) {
  const m = /^v?(\d+)\.(\d+)\.(\d+)(?:-(.+))?$/.exec(version);
  return m && { core: [+m[1], +m[2], +m[3]], pre: m[4]?.split(".") ?? [] };
}

/** Semantic version order; a prerelease sorts before its release. */
export function compareVersions(a, b) {
  const x = parse(a);
  const y = parse(b);
  for (let i = 0; i < 3; i++) if (x.core[i] !== y.core[i]) return x.core[i] - y.core[i];
  if (!x.pre.length || !y.pre.length) return y.pre.length - x.pre.length;
  for (let i = 0; i < Math.max(x.pre.length, y.pre.length); i++) {
    const [p, q] = [x.pre[i], y.pre[i]];
    if (p === undefined || q === undefined) return p === undefined ? -1 : 1;
    if (p === q) continue;
    const [n, m] = [Number(p), Number(q)];
    if (!Number.isNaN(n) && !Number.isNaN(m)) return n - m;
    return p < q ? -1 : 1;
  }
  return 0;
}

/**
 * The release to compare against: the newest older version. A Stable release skips previews, so
 * its compare link covers everything Stable users haven't had yet.
 */
export function previousVersion(versions, version) {
  const stable = !parse(version).pre.length;
  return versions
    .filter((v) => parse(v) && compareVersions(v, version) < 0 && (!stable || !parse(v).pre.length))
    .sort(compareVersions)
    .at(-1) ?? null;
}

/** Pull request numbers from squash-merge ("Title (#12)") and merge-commit subjects. */
export function pullRequests(subjects) {
  const found = [];
  for (const s of subjects) {
    const m = /\(#(\d+)\)$/.exec(s) ?? /^Merge pull request #(\d+)/.exec(s);
    if (m && !found.some((p) => p.number === +m[1])) found.push({ number: +m[1], title: s.replace(/\s*\(#\d+\)$/, "") });
  }
  return found;
}

/** The generated part of the notes. Every argument but `version` is optional. */
export function footer({ repo = REPO, version, previous, contributors = [], firstTimers = [], pulls = [] }) {
  const url = repoUrl(repo);
  const lines = [];
  const link = (c) => `[@${c}](https://github.com/${c})`;
  if (previous) lines.push(`- Compare: [v${previous}...v${version}](${url}/compare/v${previous}...v${version})`);
  if (contributors.length) lines.push(`- Contributors: ${contributors.map(link).join(", ")}`);
  const first = firstTimers.filter((c) => contributors.includes(c));
  if (first.length) lines.push(`- First contributions: ${first.map(link).join(", ")}`);
  if (pulls.length) lines.push(`- Pull requests: ${pulls.map((p) => `[#${p.number}](${url}/pull/${p.number}) ${p.title}`).join("; ")}`);
  return lines.length ? `---\n\n${lines.join("\n")}` : "";
}

function git(...args) {
  return execFileSync("git", args, { encoding: "utf8" }).trim();
}

function main() {
  const version = process.argv[2]?.replace(/^v/, "");
  if (!version || !parse(version)) {
    console.error("Usage: node scripts/release-notes.mjs <version>");
    process.exit(1);
  }
  const root = join(dirname(fileURLToPath(import.meta.url)), "..");
  const body = changelogSection(readFileSync(join(root, "CHANGELOG.md"), "utf8"), version);
  if (body === null) {
    console.error(`CHANGELOG.md has no ## [${version}] section.`);
    process.exit(1);
  }
  const repo = process.env.GITHUB_REPOSITORY || REPO;
  const tags = git("tag", "--list", "v*").split(/\r?\n/).filter(Boolean).map((t) => t.slice(1));
  const previous = previousVersion(tags, version);
  let contributors = [];
  let firstTimers = [];
  let pulls = [];
  if (previous) {
    const range = `v${previous}..v${version}`;
    pulls = pullRequests(git("log", "--format=%s", range).split(/\r?\n/).filter(Boolean)).reverse();
    try {
      const logins = execFileSync("gh", ["api", `repos/${repo}/compare/v${previous}...v${version}`, "--jq", ".commits[].author.login // empty"], { encoding: "utf8" });
      contributors = [...new Set(logins.split(/\r?\n/).filter((l) => l && !l.endsWith("[bot]")))].sort();
      // A first-timer has no commit in the history of the previous release.
      firstTimers = contributors.filter(
        (login) => execFileSync("gh", ["api", `repos/${repo}/commits?sha=v${previous}&author=${login}&per_page=1`, "--jq", "length"], { encoding: "utf8" }).trim() === "0",
      );
    } catch (error) {
      console.warn(`release-notes: leaving out contributors (${String(error.message).split("\n")[0]}).`);
    }
  }
  const tail = footer({ repo, version, previous, contributors, firstTimers, pulls });
  process.stdout.write(`${body}\n${tail ? `\n${tail}\n` : ""}`);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) main();
