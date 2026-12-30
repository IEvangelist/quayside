// Pulls everything the site shows that lives elsewhere in the repo (or on GitHub) into
// website/src/generated, so the site is rebuilt from the source of truth on every deploy:
// the engine compatibility matrix, the latest release and its downloads, the changelog, the
// contributors and the screenshot manifest. Run by `pnpm site:dev` and `pnpm site:build`.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { copyFileSync, cpSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { marked } from "marked";
import { mergeNotes, readFragments } from "../../scripts/changelog.mjs";
import { previousVersion } from "../../scripts/release-notes.mjs";
import { fetchContributors } from "./contributors.mjs";
import { evidenceBlocks, toGitHub } from "./evidence.mjs";
import { htmlText } from "./html-text.mjs";
import { loadShots } from "./shot-manifest.mjs";
import { REPO, summarize } from "../src/release-summary.mjs";

const site = join(dirname(fileURLToPath(import.meta.url)), "..");
const repo = join(site, "..");
const out = join(site, "src", "generated");
const pub = join(site, "public");

mkdirSync(out, { recursive: true });
const write = (name, data) => writeFileSync(join(out, name), typeof data === "string" ? data : `${JSON.stringify(data, null, 2)}\n`);
const read = (...parts) => readFileSync(join(repo, ...parts), "utf8");

// --- Static assets shared with the app --------------------------------------------------------
cpSync(join(repo, "public", "brands"), join(pub, "brands"), { recursive: true });
copyFileSync(join(repo, "public", "logo.svg"), join(pub, "logo.svg"));
copyFileSync(join(repo, "docs", "images", "social-preview.png"), join(pub, "social-preview.png"));
// The schema a Quayside extension's manifest names in `$schema` (docs/extension-api.md).
mkdirSync(join(pub, "schemas"), { recursive: true });
copyFileSync(join(repo, "packages", "extension-sdk", "schema", "quayside-extension.schema.json"), join(pub, "schemas", "quayside-extension.json"));

// --- Engine compatibility (docs/compatibility.md) ---------------------------------------------
export function classify(text) {
  const t = text.trim().replace(/`/g, "");
  const m = /^([^(]+?)\s*(?:\((.*)\))?$/.exec(t);
  const word = (m?.[1] ?? t).trim();
  const note = m?.[2]?.trim() ?? "";
  const w = word.toLowerCase();
  const status =
    w.startsWith("yes") || w.startsWith("not needed") || w.startsWith("polled")
      ? "yes"
      : w.startsWith("built")
        ? "built"
        : w.startsWith("unverified") || w.startsWith("not run")
          ? "unverified"
          : w.startsWith("not yet")
            ? "planned"
            : w.startsWith("no")
              ? "no"
              : "built";
  const label = status === "yes" && /^yes$/i.test(word) ? "Verified" : /^no$/i.test(word) ? "Not supported" : /^not yet$/i.test(word) ? "Planned" : word;
  return { word, label, note, status };
}

// The site page shows only the matrix, so in-page links point at the full document on GitHub.



function compatibility() {
  const md = read("docs", "compatibility.md");
  const lines = md.split(/\r?\n/);
  const start = lines.findIndex((l) => l.startsWith("| Workflow |"));
  if (start < 0) throw new Error("docs/compatibility.md: couldn't find the matrix (a table starting '| Workflow |').");
  // Evidence names the live tests that cover a row; the drawer shows each one's summary (its ///
  // comment), the engines it runs on and the command that runs it.
  const liveLines = read("src-tauri", "src", "live.rs").split(/\r?\n/);
  const everyStart = liveLines.findIndex((l) => l.startsWith("on_every_engine!("));
  const every = new Set();
  for (const l of liveLines.slice(everyStart + 1)) {
    if (l.startsWith(")")) break;
    const name = /^\s*([a-z0-9_]+),?\s*$/.exec(l)?.[1];
    if (name) every.add(name);
  }
  const live = new Map();
  liveLines.forEach((l, i) => {
    const fn = /^\s*(?:pub(?:\(crate\))?\s+)?(?:async\s+)?fn\s+([a-z0-9_]+)/.exec(l)?.[1];
    if (!fn || ["wslc", "docker", "podman", "apple"].includes(fn) || live.has(fn)) return;
    const doc = [];
    let needs = "";
    for (let k = i - 1; k >= 0 && /^\s*(\/\/\/|#\[)/.test(liveLines[k]); k--) {
      const line = liveLines[k].trim();
      if (line.startsWith("///")) doc.unshift(line.slice(3).trim());
      needs ||= /#\[ignore = "live: needs (.+)"\]/.exec(line)?.[1] ?? "";
    }
    const engines = every.has(fn) ? ["wslc", "docker", "podman"] : ["wslc", "docker", "podman", "apple"].filter((k) => needs.includes({ wslc: "WSL Containers", docker: "Docker Engine", podman: "Podman", apple: "Apple" }[k]));
    live.set(fn, {
      name: fn,
      line: i + 1,
      summary: doc.length ? marked.parseInline(doc.join(" ")) : "",
      engines,
      command: `cargo test --lib -- --ignored live::${fn}${every.has(fn) ? "::" : ""} --test-threads=1`,
    });
  });
  const rows = [];
  for (const [i, line] of lines.slice(start + 2).entries()) {
    if (!line.startsWith("|")) break;
    const cells = line.split(/(?<!\\)\|/).slice(1, -1).map((c) => c.trim());
    const [workflow, wslc, docker, podman, apple, windows, evidence = ""] = cells;
    const workflowHtml = marked.parseInline(workflow);
    const evidenceHtml = marked.parseInline(toGitHub(evidence));
    const tests = [...new Set([...evidence.matchAll(/`([a-z0-9_]+)`/g)].map((m) => m[1]))].filter((t) => live.has(t)).map((name) => live.get(name));
    rows.push({
      workflow: workflowHtml,
      workflowText: htmlText(workflowHtml),
      key: workflow.replace(/`/g, ""),
      engines: { wslc: classify(wslc), docker: classify(docker), podman: classify(podman), apple: classify(apple), windows: classify(windows) },
      evidence: evidenceHtml,
      evidenceText: htmlText(evidenceHtml),
      tests,
      blocks: evidenceBlocks(evidence, (t) => live.has(t)),
      line: start + 3 + i,
    });
  }
  const intro = lines.slice(1, start).join("\n").trim();
  return { intro: marked.parse(toGitHub(intro)), rows };
}

// --- Latest release (GitHub API, falls back to the version in tauri.conf.json) ----------------
function token() {
  if (process.env.GITHUB_TOKEN || process.env.GH_TOKEN) return process.env.GITHUB_TOKEN || process.env.GH_TOKEN;
  try {
    return execFileSync("gh", ["auth", "token"], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"], windowsHide: true }).trim();
  } catch {
    return "";
  }
}

async function release() {
  const version = JSON.parse(read("src-tauri", "tauri.conf.json")).version;
  const fallback = {
    source: "fallback",
    version,
    tag: `v${version}`,
    url: `https://github.com/${REPO}/releases/latest`,
    publishedAt: null,
    assets: { x64: null, arm64: null, x64Msi: null, arm64Msi: null, mac: null, macIntel: null, appImage: null, deb: null, rpm: null, appImageArm: null, debArm: null, rpmArm: null, flatpak: null, flatpakArm: null },
    preview: null,
  };
  try {
    const t = token();
    const res = await fetch(`https://api.github.com/repos/${REPO}/releases?per_page=30`, {
      headers: { accept: "application/vnd.github+json", "user-agent": "quayside-site", ...(t ? { authorization: `Bearer ${t}` } : {}) },
    });
    if (!res.ok) throw new Error(`GitHub API ${res.status}`);
    const list = (await res.json()).filter((r) => !r.draft && /^v\d/.test(r.tag_name));
    const stable = list.find((r) => !r.prerelease);
    const preview = list.find((r) => r.prerelease);
    if (!stable) return fallback;
    const newerPreview = preview && new Date(preview.published_at) > new Date(stable.published_at) ? summarize(preview) : null;
    return { source: "github", ...summarize(stable), preview: newerPreview };
  } catch (error) {
    console.warn(`site:sync: using the local version for downloads (${error.message}).`);
    return fallback;
  }
}

// --- Release notes (CHANGELOG.md) ------------------------------------------------------------
function releaseNotes() {
  const md = read("CHANGELOG.md");
  const sections = md.split(/^## /m).slice(1);
  const versions = sections.map((s) => /^\[([^\]]+)\]/.exec(s)?.[1]).filter((v) => v && v.toLowerCase() !== "unreleased");
  const parts = sections.map((s) => {
    const [head, ...body] = s.split(/\r?\n/);
    const m = /^\[([^\]]+)\](?:\s*-\s*(\S+))?/.exec(head);
    const name = m?.[1] ?? head;
    const date = m?.[2];
    const text = body.join("\n").trim();
    if (name.toLowerCase() === "unreleased") {
      // The release merges the fragments in changes/ into these notes, so they're listed here too.
      const next = mergeNotes(text, readFragments(join(repo, "changes")));
      return next ? `## Coming in the next release\n\nThese changes are on \`main\` and ship in the next release.\n\n${next}` : "";
    }
    const when = date ? new Date(`${date}T12:00:00Z`).toLocaleDateString("en-US", { year: "numeric", month: "long", day: "numeric", timeZone: "UTC" }) : "";
    const previous = previousVersion(versions, name);
    const compare = previous ? ` · [Changes since ${previous}](https://github.com/${REPO}/compare/v${previous}...v${name})` : "";
    return `## ${name}\n\n${when ? `Released ${when} · ` : ""}[Release on GitHub](https://github.com/${REPO}/releases/tag/v${name})${compare}\n\n${text}`;
  });
  return `---\ntitle: Release notes\ndescription: Every Quayside release, newest first, with what changed for people using the app and the date it shipped.\nshare: What's new in Quayside\n---\n\nEvery release's notes, newest first. Quayside shows the same text in its update dialog.\n\n${parts.filter(Boolean).join("\n\n")}\n`;
}

// --- Screenshots -----------------------------------------------------------------------------
// Captured from the demo build by e2e/docs-shots.mjs. Until a shot exists, the hand-captured
// README images stand in where there is one.
const legacy = {
  containers: "containers",
  "app-graph": "app-graph",
  "container-logs": "logs",
  networks: "networks",
  security: "security",
  "settings-appearance": "appearance",
};

function pngSize(file) {
  const b = readFileSync(file);
  return { width: b.readUInt32BE(16), height: b.readUInt32BE(20) };
}

function shots() {
  const manifestPath = join(site, "shots.json");
  const manifest = existsSync(manifestPath) ? loadShots(manifestPath) : [];
  const indexPath = join(pub, "shots", "index.json");
  const captured = existsSync(indexPath) ? JSON.parse(readFileSync(indexPath, "utf8")) : [];
  const result = {};
  for (const shot of manifest) {
    const meta = captured.find((c) => c.id === shot.id);
    if (meta && existsSync(join(pub, "shots", `${shot.id}-light.webp`))) {
      result[shot.id] = {
        alt: shot.alt,
        light: `shots/${shot.id}-light.webp`,
        dark: existsSync(join(pub, "shots", `${shot.id}-dark.webp`)) ? `shots/${shot.id}-dark.webp` : `shots/${shot.id}-light.webp`,
        width: meta.width,
        height: meta.height,
      };
    }
  }
  mkdirSync(join(pub, "legacy"), { recursive: true });
  // Screenshots of other apps, such as the Aspire dashboard, can't come from the demo build; their
  // light and dark PNGs are committed (website/static-shots.json lists them, captured at 2x).
  const staticPath = join(site, "static-shots.json");
  for (const shot of existsSync(staticPath) ? JSON.parse(readFileSync(staticPath, "utf8")) : []) {
    const name = shot.file.split("/").pop();
    for (const theme of ["light", "dark"]) copyFileSync(join(repo, `${shot.file}-${theme}.png`), join(pub, "legacy", `${name}-${theme}.png`));
    const size = pngSize(join(repo, `${shot.file}-light.png`));
    result[shot.id] = { alt: shot.alt, light: `legacy/${name}-light.png`, dark: `legacy/${name}-dark.png`, width: size.width / 2, height: size.height / 2 };
  }
  for (const [id, file] of Object.entries(legacy)) {
    if (result[id]) continue;
    for (const theme of ["light", "dark"]) copyFileSync(join(repo, "docs", "images", `${file}-${theme}.png`), join(pub, "legacy", `${file}-${theme}.png`));
    const size = pngSize(join(repo, "docs", "images", `${file}-light.png`));
    const alt = manifest.find((s) => s.id === id)?.alt ?? "";
    result[id] = { alt, light: `legacy/${file}-light.png`, dark: `legacy/${file}-dark.png`, width: size.width / 2, height: size.height / 2 };
  }
  // GitHub Pages caches every file for 10 minutes and screenshots keep their names when they're
  // recaptured, so each URL carries a hash of its content: a new capture is a new URL.
  const versioned = (rel) => `${rel}?v=${createHash("sha256").update(readFileSync(join(pub, rel))).digest("hex").slice(0, 10)}`;
  for (const shot of Object.values(result)) {
    shot.light = versioned(shot.light);
    shot.dark = versioned(shot.dark);
  }
  return result;
}

// --- Contributors (GitHub API, falls back to the committed website/contributors.json) ---------
async function contributors() {
  try {
    return { source: "github", ...(await fetchContributors(token())) };
  } catch (error) {
    // One line, so text from the API can't be read as a workflow command.
    const message = `site:sync: using website/contributors.json for contributors (${String(error.message).replace(/[\r\n]+/g, " ")}).`;
    console.warn(process.env.GITHUB_ACTIONS ? `::warning::${message}` : message);
    return { source: "fallback", ...JSON.parse(readFileSync(join(site, "contributors.json"), "utf8")) };
  }
}

const [rel, people] = await Promise.all([release(), contributors()]);
write("compatibility.json", compatibility());
write("release.json", rel);
write("contributors.json", people);
write("release-notes.md", releaseNotes());
write("shots.json", shots());
console.log(`site:sync: v${rel.version} (${rel.source}), ${Object.keys(JSON.parse(readFileSync(join(out, "shots.json"), "utf8"))).length} screenshots, ${people.people.length} contributors (${people.source}).`);
