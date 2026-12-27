// Writes the Homebrew cask, the Scoop manifest and the Chocolatey package for a Stable release from
// the templates in packaging/, with each installer's SHA-256 taken from the digest GitHub recorded
// when it was uploaded. .github/workflows/package-managers.yml installs what this writes on macOS
// and Windows, then publishes it.
//
//   node scripts/package-managers.mjs [--tag vX.Y.Z] [--out target/package-managers] [--repo IEvangelist/quayside]
//
// Without --tag it reads the release GitHub marks as Latest. Releases are read through `gh`, so it
// needs gh signed in or GH_TOKEN set.
import { execFileSync } from "node:child_process";
import { appendFileSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { parseArgs } from "node:util";

export const REPO = "IEvangelist/quayside";

const PACKAGING = join(dirname(fileURLToPath(import.meta.url)), "..", "packaging");

/** The installers the packages download, keyed by the suffix of their `{{sha256_*}}` placeholder. */
const INSTALLERS = {
  mac_arm64: (version) => `Quayside_${version}_aarch64.dmg`,
  mac_x64: (version) => `Quayside_${version}_x64.dmg`,
  setup_x64: (version) => `Quayside_${version}_x64-setup.exe`,
  setup_arm64: (version) => `Quayside_${version}_arm64-setup.exe`,
  msi_x64: (version) => `Quayside_${version}_x64_en-US.msi`,
  msi_arm64: (version) => `Quayside_${version}_arm64_en-US.msi`,
};

/** Each template in packaging/ and where it's written under --out, in the layout its channel's repository uses. */
const TEMPLATES = {
  "homebrew/quayside.rb": "homebrew/Casks/quayside.rb",
  "scoop/quayside.json": "scoop/bucket/quayside.json",
  "chocolatey/quayside.nuspec": "chocolatey/quayside.nuspec",
  "chocolatey/tools/chocolateyinstall.ps1": "chocolatey/tools/chocolateyinstall.ps1",
  "chocolatey/tools/chocolateyuninstall.ps1": "chocolatey/tools/chocolateyuninstall.ps1",
};

/** The version of a published Stable release; package managers get nothing else. */
export function stableVersion(release) {
  const tag = release.tag_name;
  if (release.draft) throw new Error(`${tag} is a draft. Package managers get published Stable releases only.`);
  if (release.prerelease) throw new Error(`${tag} is a prerelease. Package managers get Stable releases only.`);
  const match = /^v(\d+\.\d+\.\d+)$/.exec(tag);
  if (!match) throw new Error(`${tag} isn't a Stable tag like v1.2.3.`);
  return match[1];
}

/** The release's version and its six installers, each with its download URL and SHA-256. */
export function pickAssets(release) {
  const version = stableVersion(release);
  const assets = {};
  const problems = [];
  for (const [key, nameFor] of Object.entries(INSTALLERS)) {
    const name = nameFor(version);
    const asset = release.assets?.find((a) => a.name === name);
    const sha256 = /^sha256:([0-9a-f]{64})$/i.exec(asset?.digest ?? "")?.[1].toLowerCase();
    if (!asset) problems.push(`${name} isn't attached`);
    else if (asset.state && asset.state !== "uploaded") problems.push(`${name} hasn't finished uploading`);
    else if (!sha256) problems.push(`${name} has no SHA-256 digest`);
    else assets[key] = { name, url: asset.browser_download_url, sha256 };
  }
  if (problems.length) throw new Error(`${release.tag_name} can't be packaged: ${problems.join("; ")}.`);
  return { version, tag: release.tag_name, assets };
}

/** Replaces each `{{name}}` with `values[name]`, and fails if any placeholder is left. */
export function render(template, values) {
  const text = template.replace(/\{\{(\w+)\}\}/g, (token, name) => (Object.hasOwn(values, name) ? values[name] : token));
  const left = [...new Set(text.match(/\{\{.*?\}\}/g))];
  if (left.length) throw new Error(`No value for ${left.join(", ")}.`);
  return text;
}

/** The templates in packaging/, with LF line endings whatever the checkout used. */
export function readTemplates(dir = PACKAGING) {
  return Object.fromEntries(Object.keys(TEMPLATES).map((file) => [file, readFileSync(join(dir, file), "utf8").replace(/\r\n/g, "\n")]));
}

/** Every rendered file, keyed by its path under --out. */
export function renderPackages({ repo = REPO, version, assets }, templates = readTemplates()) {
  const values = { repo, version };
  for (const [key, asset] of Object.entries(assets)) values[`sha256_${key}`] = asset.sha256;
  return Object.fromEntries(Object.entries(TEMPLATES).map(([from, to]) => [to, render(templates[from], values)]));
}

function fail(message) {
  console.error(process.env.GITHUB_ACTIONS === "true" ? `::error title=Package managers::${message}` : message);
  process.exit(1);
}

function main() {
  let options;
  try {
    ({ values: options } = parseArgs({
      options: {
        tag: { type: "string", default: "" },
        out: { type: "string", default: "target/package-managers" },
        repo: { type: "string", default: REPO },
      },
    }));
  } catch (error) {
    fail(`${error.message}\nUsage: node scripts/package-managers.mjs [--tag vX.Y.Z] [--out target/package-managers] [--repo owner/name]`);
  }
  const { out, repo } = options;
  const tag = options.tag.replace(/^(?=\d)/, "v");
  if (tag && !/^v\d+\.\d+\.\d+(?:[-+][\w.-]+)?$/.test(tag)) fail(`${tag} isn't a release tag like v1.2.3.`);
  if (!/^[\w.-]+\/[\w.-]+$/.test(repo)) fail(`${repo} isn't a repository like ${REPO}.`);

  let release;
  try {
    const path = tag ? `repos/${repo}/releases/tags/${tag}` : `repos/${repo}/releases/latest`;
    release = JSON.parse(execFileSync("gh", ["api", path], { encoding: "utf8", stdio: ["ignore", "pipe", "inherit"] }));
  } catch {
    fail(`Couldn't read ${tag || "the Latest release"} from ${repo} with gh (its error is above).`);
  }

  let picked;
  let files;
  try {
    picked = pickAssets(release);
    files = renderPackages({ repo, ...picked });
  } catch (error) {
    fail(error.message);
  }
  for (const [file, text] of Object.entries(files)) {
    const path = join(out, file);
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, text);
    console.log(`Wrote ${path}`);
  }
  const summary = { version: picked.version, tag: picked.tag, repo, release: release.html_url, assets: picked.assets };
  writeFileSync(join(out, "release.json"), `${JSON.stringify(summary, null, 2)}\n`);
  for (const asset of Object.values(picked.assets)) console.log(`${asset.name}: SHA-256 ${asset.sha256}`);
  if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, `version=${picked.version}\ntag=${picked.tag}\n`);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) main();
