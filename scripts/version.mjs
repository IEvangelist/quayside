// Sets Quayside's version everywhere it's written, so a release tag always matches the build.
// Usage: node scripts/version.mjs 0.2.0   (or 0.2.0-preview.1 for the Preview channel)
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

// The MCP Registry listing names the version it describes, and so does each package it lists.
// Keeps the file's line endings: a Windows checkout has CRLF.
export function withServerVersion(text, version) {
  const server = JSON.parse(text);
  server.version = version;
  for (const pkg of server.packages ?? []) if ("version" in pkg) pkg.version = version;
  const eol = text.includes("\r\n") ? "\r\n" : "\n";
  return `${JSON.stringify(server, null, 2)}\n`.replace(/\n/g, eol);
}

// Cargo.lock records the crate's own version too: the one line `cargo update --workspace` would
// change. Setting it here needs neither cargo on PATH nor the crates downloaded.
export function withLockVersion(text, version, crate = "quayside") {
  const entry = new RegExp(`(\\[\\[package\\]\\]\\r?\\nname = "${crate}"\\r?\\nversion = ")[^"]*(")`, "g");
  const found = text.match(entry)?.length ?? 0;
  if (found !== 1) throw new Error(`src-tauri/Cargo.lock has ${found || "no"} [[package]] entries named "${crate}", so its version can't be set.`);
  return text.replace(entry, (_, before, after) => `${before}${version}${after}`);
}

/** Writes `version` into every file under `root` that records it, or into none when one can't take it. */
export function setVersion(root, version) {
  const changes = {
    "package.json": (s) => s.replace(/"version":\s*"[^"]*"/, `"version": "${version}"`),
    "src-tauri/tauri.conf.json": (s) => s.replace(/"version":\s*"[^"]*"/, `"version": "${version}"`),
    "src-tauri/Cargo.toml": (s) => s.replace(/^version = "[^"]*"/m, `version = "${version}"`),
    "server.json": (s) => withServerVersion(s, version),
    "src-tauri/Cargo.lock": (s) => withLockVersion(s, version),
  };
  const written = Object.entries(changes).map(([file, change]) => [join(root, file), change(readFileSync(join(root, file), "utf8"))]);
  for (const [path, text] of written) writeFileSync(path, text);
}

function main() {
  const version = process.argv[2]?.replace(/^v/, "");
  if (!version || !/^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/.test(version)) {
    console.error("Usage: node scripts/version.mjs <major.minor.patch[-prerelease]>");
    process.exit(1);
  }
  const root = join(dirname(fileURLToPath(import.meta.url)), "..");
  try {
    setVersion(root, version);
  } catch (error) {
    console.error(`${error.message} Nothing was changed.`);
    process.exit(1);
  }

  const changelog = readFileSync(join(root, "CHANGELOG.md"), "utf8");
  if (!changelog.includes(`## [${version}]`)) {
    console.warn(`CHANGELOG.md has no "## [${version}]" section yet; it becomes the release notes. node scripts/changelog.mjs release ${version} writes it from ## [Unreleased] and changes/.`);
  }
  console.log(`Quayside is now ${version}. Commit, then tag v${version} and push the tag to release.`);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) main();
