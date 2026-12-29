// What the WSL relay links on Linux, for the release SBOMs (docs/releasing.md, "SBOM").
//
// Each SBOM lists the Rust crates compiled into a Windows build, where quayside-wsl-relay is a
// library. The installers also carry the relay built for Linux with musl, which links crates only
// Linux builds use (the `libc` crate) and musl itself, statically. This puts them under the relay.
//
//   node scripts/sbom-relay.mjs musl <libc.a>
//       Prints the musl version in a static libc.a, such as the one the Rust toolchain links into
//       the relay: $(rustc --print sysroot)/lib/rustlib/<target>/lib/self-contained/libc.a
//   node scripts/sbom-relay.mjs add <sbom.json> --crates <relay.json> --musl <version> --target <triple>
//       Adds them to an SBOM in place. <relay.json> is cargo cyclonedx's SBOM of the relay for
//       <triple>.
import { readFileSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

export const RELAY = "quayside-wsl-relay";
const VERSION = /^\d+\.\d+\.\d+$/;

/** The members of an `ar` archive, the format of a static library: each one's name and bytes. */
export function* archiveMembers(bytes) {
  if (bytes.toString("latin1", 0, 8) !== "!<arch>\n") throw new Error("This isn't an ar archive (a static library starts with !<arch>).");
  let longNames = "";
  for (let at = 8; at + 60 <= bytes.length; ) {
    const header = bytes.toString("latin1", at, at + 60);
    const size = Number(header.slice(48, 58).trim());
    if (header.slice(58) !== "`\n" || !Number.isInteger(size) || size < 0 || at + 60 + size > bytes.length) throw new Error(`The archive has a damaged member at byte ${at}.`);
    const data = bytes.subarray(at + 60, at + 60 + size);
    const raw = header.slice(0, 16).trimEnd();
    if (raw === "//") longNames = data.toString("latin1");
    else if (raw !== "/" && raw !== "/SYM64/") {
      // GNU ar ends names with a slash and keeps long ones in the // member, named by offset.
      const name = /^\/\d+$/.test(raw) ? longNames.slice(Number(raw.slice(1))).split("/\n")[0] : raw.replace(/\/$/, "");
      yield { name, data };
    }
    at += 60 + size + (size % 2);
  }
}

/**
 * The musl version a static libc.a was built from: the string musl's src/internal/version.c holds
 * for __libc_get_version, in its version.o (version.lo in the Rust toolchain's build).
 */
export function muslVersion(bytes) {
  for (const { name, data } of archiveMembers(bytes)) {
    if (!/^version\.l?o$/.test(name)) continue;
    const found = [...new Set(data.toString("latin1").split("\0").filter((text) => VERSION.test(text)))];
    if (found.length !== 1) throw new Error(`${name} in libc.a holds ${found.length ? found.join(" and ") : "no version"}, not one musl version.`);
    return found[0];
  }
  throw new Error("libc.a has no version.o or version.lo, so it isn't musl's.");
}

/** Every component in a CycloneDX list, with the ones nested inside them. */
function everyComponent(list, out = []) {
  for (const component of list ?? []) {
    out.push(component);
    everyComponent(component.components, out);
  }
  return out;
}

/**
 * `sbom` with what the relay links on `target` added under the relay's component: the crates from
 * `crates` (cargo cyclonedx's SBOM of the relay for that target) the SBOM doesn't list yet, then
 * musl, with the relay depending on its own crates and on musl.
 */
export function addRelayLinks(sbom, { crates, musl, target }) {
  if (!VERSION.test(String(musl))) throw new Error(`"${musl}" isn't a musl version, such as 1.2.5.`);
  const out = structuredClone(sbom);
  const listed = everyComponent(out.components);
  const relay = listed.find((c) => c.name === RELAY);
  if (!relay) throw new Error(`The SBOM has no ${RELAY} component.`);
  const muslRef = `pkg:generic/musl@${musl}`;
  if (listed.some((c) => c["bom-ref"] === muslRef)) throw new Error(`The SBOM already lists ${muslRef}.`);

  // A crate the Windows build has too keeps its one component; the relay gets an edge to it.
  const known = new Map(listed.flatMap((c) => [[c["bom-ref"], c["bom-ref"]], ...(c.purl ? [[c.purl, c["bom-ref"]]] : [])]));
  const refOf = new Map();
  const nested = [];
  for (const crate of crates.components ?? []) {
    const have = known.get(crate.purl) ?? known.get(crate["bom-ref"]);
    refOf.set(crate["bom-ref"], have ?? crate["bom-ref"]);
    if (!have) nested.push(crate);
  }
  const self = crates.metadata?.component?.["bom-ref"];
  const direct = (crates.dependencies ?? []).find((d) => d.ref === self)?.dependsOn ?? [];
  const component = {
    type: "library",
    "bom-ref": muslRef,
    name: "musl",
    version: musl,
    description: `The C library ${RELAY} links statically, from the Rust toolchain's ${target} target.`,
    licenses: [{ license: { id: "MIT" } }],
    purl: muslRef,
    externalReferences: [
      { type: "website", url: "https://musl.libc.org" },
      { type: "distribution", url: `https://musl.libc.org/releases/musl-${musl}.tar.gz` },
    ],
  };
  relay.components = [...(relay.components ?? []), ...nested, component];

  out.dependencies ??= [];
  let edges = out.dependencies.find((d) => d.ref === relay["bom-ref"]);
  if (!edges) out.dependencies.push((edges = { ref: relay["bom-ref"] }));
  edges.dependsOn = [...new Set([...(edges.dependsOn ?? []), ...direct.map((ref) => refOf.get(ref) ?? ref), muslRef])];
  const added = new Set(nested.map((c) => c["bom-ref"]));
  for (const entry of crates.dependencies ?? []) {
    if (added.has(entry.ref)) out.dependencies.push({ ref: entry.ref, ...(entry.dependsOn ? { dependsOn: entry.dependsOn.map((ref) => refOf.get(ref) ?? ref) } : {}) });
  }
  out.dependencies.push({ ref: muslRef });
  return { sbom: out, nested: nested.map((c) => `${c.name} ${c.version}`) };
}

function option(args, name) {
  const at = args.indexOf(`--${name}`);
  if (at < 0 || at + 1 >= args.length) throw new Error(`Pass --${name}.`);
  return args[at + 1];
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  const [command, file, ...args] = process.argv.slice(2);
  try {
    if (command === "musl" && file) {
      console.log(muslVersion(readFileSync(file)));
    } else if (command === "add" && file) {
      const musl = option(args, "musl");
      const { sbom, nested } = addRelayLinks(JSON.parse(readFileSync(file, "utf8")), { crates: JSON.parse(readFileSync(option(args, "crates"), "utf8")), musl, target: option(args, "target") });
      writeFileSync(file, `${JSON.stringify(sbom, null, 2)}\n`);
      console.log(`${file}: musl ${musl}${nested.length ? ` and ${nested.join(", ")}` : ""} under ${RELAY}`);
    } else {
      console.error("Usage: node scripts/sbom-relay.mjs musl <libc.a> | add <sbom.json> --crates <relay.json> --musl <version> --target <triple>");
      process.exit(2);
    }
  } catch (e) {
    console.error(`sbom-relay: ${e.message}`);
    process.exit(1);
  }
}
