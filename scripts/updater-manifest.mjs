// Updater signatures and latest.json entries for Windows installers that were signed after Tauri
// built them. Signing an installer changes its bytes, so the updater signature Tauri made during
// the build no longer matches. When SignPath signs the installers (docs/releasing.md, "Windows"),
// release.yml builds them without updater files, signs the signed installers with `tauri signer
// sign`, and then runs this script:
//
//   node scripts/updater-manifest.mjs verify --version 0.12.0 <installer>...
//     Checks each <installer>.sig against the updater public key in src-tauri/tauri.conf.json, so a
//     release never ships a signature the updater would refuse.
//   node scripts/updater-manifest.mjs windows --version 0.12.0 --manifest latest.json --assets assets.json <installer>...
//     Adds the installers to latest.json the way tauri-action does, pointing at the release assets
//     listed in assets.json (`gh release view <tag> --json assets`).
import { createHash, createPublicKey, verify as verifyEd25519 } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { basename, dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { parseArgs } from "node:util";

const CONFIG = join(dirname(fileURLToPath(import.meta.url)), "..", "src-tauri", "tauri.conf.json");
// DER prefix that turns a raw 32-byte Ed25519 public key into SubjectPublicKeyInfo.
const ED25519_SPKI = Buffer.from("302a300506032b6570032100", "hex");
const ARCH = { x64: "x86_64", arm64: "aarch64" };

// minisign prints key IDs with the bytes reversed, as in "minisign public key: F250294C262D1977".
const keyIdText = (bytes) => Buffer.from(bytes).reverse().toString("hex").toUpperCase();

/** Tauri's updater key: a base64-encoded minisign public key file. */
export function parsePublicKey(text) {
  const lines = Buffer.from(String(text).trim(), "base64").toString("utf8").split(/\r?\n/);
  const raw = Buffer.from(lines[1] ?? "", "base64");
  if (raw.length !== 42 || raw.toString("latin1", 0, 2) !== "Ed") {
    throw new Error("The updater public key isn't a minisign Ed25519 key.");
  }
  return {
    keyId: raw.subarray(2, 10),
    key: createPublicKey({ key: Buffer.concat([ED25519_SPKI, raw.subarray(10)]), format: "der", type: "spki" }),
  };
}

/** A .sig file Tauri writes: a base64-encoded minisign signature file. */
export function parseSignature(text) {
  const lines = Buffer.from(String(text).trim(), "base64").toString("utf8").split(/\r?\n/);
  const raw = Buffer.from(lines[1] ?? "", "base64");
  const algorithm = raw.toString("latin1", 0, 2);
  if (raw.length !== 74 || (algorithm !== "ED" && algorithm !== "Ed")) {
    throw new Error("The signature isn't a minisign Ed25519 signature.");
  }
  const prefix = "trusted comment: ";
  const comment = lines[2] ?? "";
  const global = Buffer.from(lines[3] ?? "", "base64");
  if (!comment.startsWith(prefix) || global.length !== 64) throw new Error("The signature has no signed comment.");
  const trusted = comment.slice(prefix.length);
  const fields = Object.fromEntries(
    trusted.split("\t").map((field) => {
      const colon = field.indexOf(":");
      return colon < 0 ? [field, ""] : [field.slice(0, colon), field.slice(colon + 1)];
    }),
  );
  return { algorithm, keyId: raw.subarray(2, 10), signature: raw.subarray(10), trusted, fields, global };
}

/**
 * Checks `signature` (the text of a .sig file) for `data` with `publicKey` (tauri.conf.json's
 * `plugins.updater.pubkey`) the way Tauri's updater does, and returns the fields of its signed
 * comment (`timestamp`, `file` and, from Tauri 2.13, `version`). Throws when the updater would
 * refuse it.
 */
export function verify(data, signature, publicKey) {
  const key = parsePublicKey(publicKey);
  const sig = parseSignature(signature);
  if (!sig.keyId.equals(key.keyId)) {
    throw new Error(`It's signed with key ${keyIdText(sig.keyId)}, but the updater trusts key ${keyIdText(key.keyId)}.`);
  }
  // "ED" signs the file's BLAKE2b-512 hash; the older "Ed" signs the file itself.
  const message = sig.algorithm === "ED" ? createHash("blake2b512").update(data).digest() : data;
  if (!verifyEd25519(null, message, key.key, sig.signature)) throw new Error("The signature doesn't match the file.");
  if (!verifyEd25519(null, Buffer.concat([sig.signature, Buffer.from(sig.trusted, "utf8")]), key.key, sig.global)) {
    throw new Error("The signature's signed comment was changed.");
  }
  return sig.fields;
}

/** The architecture and bundle of a Windows installer Tauri names, or null for anything else. */
export function windowsInstaller(name) {
  const nsis = /_(x64|arm64)-setup\.exe$/.exec(name);
  if (nsis) return { arch: ARCH[nsis[1]], bundle: "nsis" };
  const msi = /_(x64|arm64)_[A-Za-z]{2,3}(?:-[A-Za-z0-9]+)*\.msi$/.exec(name);
  if (msi) return { arch: ARCH[msi[1]], bundle: "msi" };
  return null;
}

/**
 * Returns `manifest` (latest.json) with an entry for each installer (`{ name, signature }`),
 * pointing at the release asset of the same name in `assets`. As tauri-action writes them with
 * `updaterJsonPreferNsis`, `windows-<arch>` is the NSIS installer, and `windows-<arch>-nsis` and
 * `windows-<arch>-msi` name each kind. Every other platform is kept as it is.
 */
export function addWindows(manifest, installers, assets) {
  const list = Array.isArray(assets) ? assets : (assets?.assets ?? []);
  const platforms = { ...manifest.platforms };
  const byArch = {};
  for (const { name, signature } of installers) {
    const kind = windowsInstaller(name);
    if (!kind) throw new Error(`${name} isn't a Windows installer Tauri makes.`);
    const asset = list.find((a) => a.name === name);
    if (!asset?.apiUrl || (asset.state && asset.state !== "uploaded")) {
      throw new Error(`The release has no uploaded ${name}. Upload it before adding it to latest.json.`);
    }
    const entry = { signature, url: asset.apiUrl };
    platforms[`windows-${kind.arch}-${kind.bundle}`] = entry;
    (byArch[kind.arch] ??= {})[kind.bundle] = entry;
  }
  for (const [arch, kinds] of Object.entries(byArch)) platforms[`windows-${arch}`] = kinds.nsis ?? kinds.msi;
  return { ...manifest, platforms };
}

function fail(message) {
  console.error(process.env.GITHUB_ACTIONS === "true" ? `::error title=Updater signatures::${message}` : message);
  process.exit(1);
}

const USAGE = `Usage:
  node scripts/updater-manifest.mjs verify --version <x.y.z> <installer>...
  node scripts/updater-manifest.mjs windows --version <x.y.z> --manifest latest.json --assets assets.json <installer>...`;

function main() {
  let parsed;
  try {
    parsed = parseArgs({
      allowPositionals: true,
      options: {
        version: { type: "string", default: "" },
        manifest: { type: "string", default: "" },
        assets: { type: "string", default: "" },
      },
    });
  } catch (error) {
    fail(`${error.message}\n${USAGE}`);
  }
  const [command, ...files] = parsed.positionals;
  const { version, manifest, assets } = parsed.values;
  if (!version || !files.length || !["verify", "windows"].includes(command)) fail(USAGE);
  const signatureOf = (file) => {
    try {
      return readFileSync(`${file}.sig`, "utf8").trim();
    } catch {
      return fail(`${basename(file)} has no ${basename(file)}.sig next to it.`);
    }
  };

  if (command === "verify") {
    const publicKey = JSON.parse(readFileSync(CONFIG, "utf8")).plugins.updater.pubkey;
    for (const file of files) {
      const name = basename(file);
      let fields;
      try {
        fields = verify(readFileSync(file), signatureOf(file), publicKey);
      } catch (error) {
        fail(`${name}: ${error.message}`);
      }
      if (fields.file !== name) fail(`${name}: the signature names ${fields.file || "no file"}.`);
      if (fields.version !== version) fail(`${name}: the signature is for version ${fields.version || "(none)"}, not ${version}.`);
      console.log(`${name}: the updater accepts its signature (key in tauri.conf.json, version ${version}).`);
    }
    return;
  }

  if (!manifest || !assets) fail(USAGE);
  let current;
  try {
    current = JSON.parse(readFileSync(manifest, "utf8"));
  } catch (error) {
    fail(`Couldn't read ${manifest}: ${error.message}`);
  }
  if (current.version !== version) fail(`${manifest} is for version ${current.version}, not ${version}.`);
  let updated;
  try {
    const installers = files.map((file) => ({ name: basename(file), signature: signatureOf(file) }));
    updated = addWindows(current, installers, JSON.parse(readFileSync(assets, "utf8")));
  } catch (error) {
    fail(error.message);
  }
  writeFileSync(manifest, `${JSON.stringify(updated, null, 2)}\n`);
  for (const [platform, { url }] of Object.entries(updated.platforms)) {
    if (platform.startsWith("windows-")) console.log(`${platform}: ${url}`);
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) main();
