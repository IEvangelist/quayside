// Keeps pnpm-lock.yaml free of private mirror URLs. A machine whose registry is a mirror can get
// tarball URLs from it written into the lockfile, and Dependabot and CI can't sign in to those.
// Without them pnpm fetches each package from whatever registry is configured and checks it
// against the integrity hash, so the lockfile works everywhere. Run with --fix to remove them.
import { readFileSync, writeFileSync } from "node:fs";

const file = new URL("../pnpm-lock.yaml", import.meta.url);
const text = readFileSync(file, "utf8");
// Only registry-shaped tarballs (<name>/-/<file>.tgz); git and file dependencies keep theirs.
const tarball = /, tarball: (https?:\/\/[^\s}]+?\/)(?:@[^/\s]+\/)?[^/\s]+\/-\/[^/\s}]+\.tgz(?=\})/g;

const foreign = new Set();
const fixed = text.replace(tarball, (_, host) => {
  foreign.add(new URL(host).origin);
  return "";
});

if (foreign.size === 0) process.exit(0);
if (process.argv.includes("--fix")) {
  writeFileSync(file, fixed);
  console.log(`pnpm-lock.yaml no longer pins tarballs to ${[...foreign].join(", ")}.`);
} else {
  console.error(`pnpm-lock.yaml pins tarballs to ${[...foreign].join(", ")}. Run pnpm lockfile:fix.`);
  process.exit(1);
}
