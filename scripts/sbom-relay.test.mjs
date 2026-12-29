import { describe, expect, it } from "vitest";
import { addRelayLinks, archiveMembers, muslVersion } from "./sbom-relay.mjs";

/** A static library as GNU ar writes one: a symbol table, a long-name table when a name needs it, then each member. */
function archive(members) {
  const header = (name, size) => Buffer.from(`${name.padEnd(16)}${"0".padEnd(12)}${"0".padEnd(6)}${"0".padEnd(6)}${"644".padEnd(8)}${String(size).padEnd(10)}\`\n`, "latin1");
  const even = (data) => (data.length % 2 ? Buffer.concat([data, Buffer.from("\n")]) : data);
  let longNames = "";
  const named = members.map(([name, data]) => {
    if (name.length < 16) return [`${name}/`, Buffer.from(data, "latin1")];
    const at = longNames.length;
    longNames += `${name}/\n`;
    return [`/${at}`, Buffer.from(data, "latin1")];
  });
  const parts = [Buffer.from("!<arch>\n"), header("/", 4), Buffer.alloc(4)];
  if (longNames) parts.push(header("//", longNames.length), even(Buffer.from(longNames, "latin1")));
  for (const [name, data] of named) parts.push(header(name, data.length), even(data));
  return Buffer.concat(parts);
}

// What musl's version.c compiles to, as far as strings go: the compiler's comment has a version too.
const VERSION_OBJECT = "\x7fELF\x02\x01\x01\0\0\0GCC: (GNU) 9.4.0\0.rodata\0.comment\x001.2.5\0__libc_get_version\0version.c\0";

describe("the musl version in a static libc.a", () => {
  it("reads it from version.lo, as Rust's musl targets ship it, or version.o", () => {
    const lib = archive([["printf.lo", "\x7fELF printf"], ["pthread_mutex_timedlock.lo", "\x7fELF\0"], ["version.lo", VERSION_OBJECT], ["versionsort.lo", "\x7fELF 2.0.1x"]]);
    expect([...archiveMembers(lib)].map((m) => m.name)).toEqual(["printf.lo", "pthread_mutex_timedlock.lo", "version.lo", "versionsort.lo"]);
    expect(muslVersion(lib)).toBe("1.2.5");
    expect(muslVersion(archive([["version.o", VERSION_OBJECT.replace("1.2.5", "1.2.3")]]))).toBe("1.2.3");
  });

  it("refuses a library it can't read one musl version from", () => {
    expect(() => muslVersion(Buffer.from("ELF, not an archive"))).toThrow(/isn't an ar archive/);
    expect(() => muslVersion(archive([["printf.lo", "x"]]))).toThrow(/no version.o or version.lo/);
    expect(() => muslVersion(archive([["version.lo", "GCC: (GNU) 9.4.0\0"]]))).toThrow(/holds no version/);
    expect(() => muslVersion(archive([["version.lo", "\x001.2.5\x001.2.4\0"]]))).toThrow(/1\.2\.5 and 1\.2\.4/);
  });
});

// Shaped like cargo cyclonedx 0.5's output: the Windows build lists the relay as a library with no
// dependencies, and libc through other crates; the relay's own SBOM for its musl target has libc.
const RELAY = "path+file:///work/src-tauri/wsl-relay#quayside-wsl-relay@0.1.0";
const LIBC = "registry+https://github.com/rust-lang/crates.io-index#libc@0.2.192";
const libc = { type: "library", "bom-ref": LIBC, name: "libc", version: "0.2.192", licenses: [{ expression: "MIT OR Apache-2.0" }], purl: "pkg:cargo/libc@0.2.192" };
const windows = (components) => ({
  bomFormat: "CycloneDX",
  specVersion: "1.6",
  components: [{ type: "library", "bom-ref": RELAY, name: "quayside-wsl-relay", version: "0.1.0", purl: "pkg:cargo/quayside-wsl-relay@0.1.0?download_url=file://wsl-relay" }, ...components],
  dependencies: [{ ref: RELAY }, ...components.map((c) => ({ ref: c["bom-ref"] }))],
});
const relayOnMusl = { metadata: { component: { "bom-ref": RELAY, name: "quayside-wsl-relay" } }, components: [libc], dependencies: [{ ref: RELAY, dependsOn: [LIBC] }, { ref: LIBC }] };
const MUSL = "pkg:generic/musl@1.2.5";

describe("what the relay links, in the release SBOM", () => {
  it("puts musl under the relay, and links the relay to the libc crate the SBOM already has", () => {
    const before = windows([libc]);
    const { sbom, nested } = addRelayLinks(before, { crates: relayOnMusl, musl: "1.2.5", target: "x86_64-unknown-linux-musl" });
    const relay = sbom.components[0];
    expect(relay.components).toEqual([
      {
        type: "library",
        "bom-ref": MUSL,
        name: "musl",
        version: "1.2.5",
        description: "The C library quayside-wsl-relay links statically, from the Rust toolchain's x86_64-unknown-linux-musl target.",
        licenses: [{ license: { id: "MIT" } }],
        purl: MUSL,
        externalReferences: [
          { type: "website", url: "https://musl.libc.org" },
          { type: "distribution", url: "https://musl.libc.org/releases/musl-1.2.5.tar.gz" },
        ],
      },
    ]);
    expect(nested).toEqual([]);
    expect(sbom.components.filter((c) => c.name === "libc")).toHaveLength(1);
    expect(sbom.dependencies.find((d) => d.ref === RELAY).dependsOn).toEqual([LIBC, MUSL]);
    expect(sbom.dependencies.filter((d) => d.ref === MUSL)).toHaveLength(1);
    expect(before.components[0].components).toBeUndefined();
  });

  it("adds the relay's crates the Windows build doesn't have under it", () => {
    const { sbom, nested } = addRelayLinks(windows([]), { crates: relayOnMusl, musl: "1.2.5", target: "aarch64-unknown-linux-musl" });
    expect(sbom.components[0].components.map((c) => c.name)).toEqual(["libc", "musl"]);
    expect(nested).toEqual(["libc 0.2.192"]);
    expect(sbom.dependencies.find((d) => d.ref === RELAY).dependsOn).toEqual([LIBC, MUSL]);
    expect(sbom.dependencies.filter((d) => d.ref === LIBC)).toHaveLength(1);
  });

  it("refuses an SBOM without the relay, a version that isn't one, and adding musl twice", () => {
    const options = { crates: relayOnMusl, musl: "1.2.5", target: "x86_64-unknown-linux-musl" };
    expect(() => addRelayLinks({ components: [libc] }, options)).toThrow(/no quayside-wsl-relay component/);
    expect(() => addRelayLinks(windows([libc]), { ...options, musl: "" })).toThrow(/isn't a musl version/);
    const { sbom } = addRelayLinks(windows([libc]), options);
    expect(() => addRelayLinks(sbom, options)).toThrow(/already lists pkg:generic\/musl@1.2.5/);
  });
});
