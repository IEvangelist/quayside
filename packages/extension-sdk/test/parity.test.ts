/**
 * The SDK against Quayside: its method table against the bridge's (src-tauri/src/extensions/
 * quayside/bridge.rs), and its JSON schema against the manifests Quayside's own validator accepts
 * and refuses (src-tauri/tests/fixtures/quayside-extensions/) and the sample's.
 */
import Ajv2020 from "ajv/dist/2020";
import { describe, expect, it } from "vitest";
import bridgeRs from "../../../src-tauri/src/extensions/quayside/bridge.rs?raw";
import manifestRs from "../../../src-tauri/src/extensions/quayside/manifest.rs?raw";
import sample from "../../../samples/extension-hello/quayside-extension.json?raw";
import schemaText from "../schema/quayside-extension.schema.json?raw";
import { METHOD_PERMISSIONS, PERMISSIONS } from "../src/index";

const fixtures = import.meta.glob<string>("../../../src-tauri/tests/fixtures/quayside-extensions/*/*.json", { query: "?raw", import: "default", eager: true });
const consts = Object.fromEntries([...manifestRs.matchAll(/pub const ([A-Z_]+): &str = "([^"]+)";/g)].map((m) => [m[1], m[2]]));

/** The bridge's methods and the permission each needs, read from its source. */
function bridge(): Record<string, string | null> {
  const table = bridgeRs.split("pub const METHODS")[1].split("];")[0];
  return Object.fromEntries(
    [...table.matchAll(/method\("([^"]+)", (None|Some\(([A-Z_]+|"[^"]+")\))/g)].map((m) => [m[1], m[2] === "None" ? null : m[3].startsWith('"') ? m[3].slice(1, -1) : consts[m[3]]]),
  );
}

describe("the SDK and Quayside agree", () => {
  it("on every method and the permission it needs", () => {
    expect(bridge()).toEqual(METHOD_PERMISSIONS);
  });

  it("on every permission", () => {
    const listed = manifestRs.match(/pub const PERMISSIONS: \[&str; \d+\] = \[([^\]]+)\]/)![1];
    expect(listed.split(",").map((c) => consts[c.trim()])).toEqual([...PERMISSIONS]);
  });
});

describe("the manifest schema", () => {
  const validate = new Ajv2020({ allErrors: true, strict: false }).compile(JSON.parse(schemaText));
  const of = (kind: string) => Object.entries(fixtures).filter(([path]) => path.includes(`/${kind}/`));

  it("accepts what Quayside accepts, the sample's manifest among them", () => {
    expect(of("valid").length).toBeGreaterThanOrEqual(2);
    for (const [name, text] of [...of("valid"), ["sample", sample] as const]) {
      expect(validate(JSON.parse(text)), `${name}: ${JSON.stringify(validate.errors)}`).toBe(true);
    }
  });

  it("refuses what Quayside refuses", () => {
    expect(of("invalid").length).toBeGreaterThanOrEqual(8);
    for (const [name, text] of of("invalid")) {
      const { _expect, ...manifest } = JSON.parse(text);
      void _expect;
      expect(validate(manifest), name).toBe(false);
    }
  });
});
