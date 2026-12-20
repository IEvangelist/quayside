// Keeps package-lock.json pointing at the public npm registry. A machine whose npm uses a private
// mirror writes the mirror's URLs into the lockfile, and Dependabot can't sign in to those.
// npm swaps registry.npmjs.org for whatever registry is configured, so these URLs work everywhere.
// Run with --fix to rewrite them.
import { readFileSync, writeFileSync } from "node:fs";

const file = new URL("../package-lock.json", import.meta.url);
const text = readFileSync(file, "utf8");
const registry = "https://registry.npmjs.org/";
const tarball = /"resolved": "(https?:\/\/[^"]+?\/)((?:@[^/"]+\/)?[^/"]+\/-\/[^/"]+\.tgz)"/g;

const foreign = new Set();
const fixed = text.replace(tarball, (match, host, path) => {
  if (host === registry) return match;
  foreign.add(host);
  return `"resolved": "${registry}${path}"`;
});

if (foreign.size === 0) process.exit(0);
if (process.argv.includes("--fix")) {
  writeFileSync(file, fixed);
  console.log(`package-lock.json now resolves from ${registry} (was ${[...foreign].join(", ")}).`);
} else {
  console.error(`package-lock.json resolves packages from ${[...foreign].join(", ")}. Run npm run lockfile:fix.`);
  process.exit(1);
}
