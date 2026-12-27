// Sets Quayside's version everywhere it's written, so a release tag always matches the build.
// Usage: node scripts/version.mjs 0.2.0   (or 0.2.0-preview.1 for the Preview channel)
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

// The MCP Registry listing names the version it describes, and so does each package it lists.
// Keeps the file's line endings: a Windows checkout has CRLF.
export function withServerVersion(text, version) {
  const server = JSON.parse(text);
  server.version = version;
  for (const pkg of server.packages ?? []) if ("version" in pkg) pkg.version = version;
  const eol = text.includes("\r\n") ? "\r\n" : "\n";
  return `${JSON.stringify(server, null, 2)}\n`.replace(/\n/g, eol);
}

function main() {
  const version = process.argv[2]?.replace(/^v/, "");
  if (!version || !/^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/.test(version)) {
    console.error("Usage: node scripts/version.mjs <major.minor.patch[-prerelease]>");
    process.exit(1);
  }

  const edit = (file, change) => writeFileSync(file, change(readFileSync(file, "utf8")));
  edit("package.json", (s) => s.replace(/"version":\s*"[^"]*"/, `"version": "${version}"`));
  edit("src-tauri/tauri.conf.json", (s) => s.replace(/"version":\s*"[^"]*"/, `"version": "${version}"`));
  edit("src-tauri/Cargo.toml", (s) => s.replace(/^version = "[^"]*"/m, `version = "${version}"`));
  edit("server.json", (s) => withServerVersion(s, version));
  // Cargo.lock records the crate's own version too.
  execFileSync("cargo", ["update", "--workspace", "--offline", "--quiet"], { cwd: "src-tauri", stdio: "inherit" });

  const changelog = readFileSync("CHANGELOG.md", "utf8");
  if (!changelog.includes(`## [${version}]`)) console.warn(`Add a "## [${version}]" section to CHANGELOG.md; it becomes the release notes.`);
  console.log(`Quayside is now ${version}. Commit, then tag v${version} and push the tag to release.`);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) main();
