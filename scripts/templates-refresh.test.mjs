import Ajv from "ajv";
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { addSizes, newerTag, parseChallenge, parseReference, pinStack, platformsOf, stackImages, summary } from "./templates-refresh.mjs";

const root = new URL("../templates/", import.meta.url);
const read = (path) => readFileSync(new URL(path, root), "utf8");
const catalog = JSON.parse(read("catalog.json"));
const validate = new Ajv({ allErrors: true }).compile(JSON.parse(read("catalog.schema.json")));
const problems = (value) => (validate(value) ? [] : validate.errors.map((e) => `${e.instancePath || "/"} ${e.message}`));
const DIGEST = `sha256:${"a".repeat(64)}`;

describe("templates/catalog.json", () => {
  it("follows its schema", () => {
    expect(problems(catalog)).toEqual([]);
  });

  it("fails the schema with an image that isn't pinned", () => {
    const unpinned = structuredClone(catalog);
    unpinned.templates[0].image = unpinned.templates[0].image.split("@")[0];
    expect(problems(unpinned).join("\n")).toMatch(/^\/templates\/0\/image /m);
  });

  it("fails the schema when a stack also sets what only a single container has", () => {
    const stack = structuredClone(catalog);
    const at = stack.templates.findIndex((t) => t.stack);
    stack.templates[at].env = { A: "1" };
    expect(problems(stack).join("\n")).toMatch(new RegExp(`^/templates/${at} `, "m"));
  });

  it("pins every image in every stack", () => {
    for (const t of catalog.templates.filter((t) => t.stack)) {
      const text = read(`stacks/${t.stack}`);
      const lines = [...text.matchAll(/^\s*image:\s*(\S+)/gm)].map((m) => m[1]);
      expect(lines.length, t.stack).toBeGreaterThan(0);
      for (const image of lines) expect(image, `${t.stack}: ${image}`).toMatch(/@sha256:[0-9a-f]{64}$/);
    }
  });
});

describe("parseReference", () => {
  it("fills in Docker Hub's registry and library namespace", () => {
    expect(parseReference("postgres:18")).toMatchObject({ registry: "docker.io", host: "registry-1.docker.io", repository: "library/postgres", tag: "18", digest: null });
    expect(parseReference("docker.io/valkey/valkey:9.2.2-alpine")).toMatchObject({ repository: "valkey/valkey", tag: "9.2.2-alpine" });
  });

  it("keeps another registry's host, a port in it, and a digest", () => {
    expect(parseReference("mcr.microsoft.com/mssql/server:2025-latest")).toMatchObject({ host: "mcr.microsoft.com", repository: "mssql/server", tag: "2025-latest" });
    expect(parseReference("localhost:5000/tools/app")).toMatchObject({ host: "localhost:5000", repository: "tools/app", tag: null });
    expect(parseReference(`ghcr.io/kafbat/kafka-ui:v1.5.1@${DIGEST}`)).toMatchObject({ repository: "kafbat/kafka-ui", tag: "v1.5.1", digest: DIGEST });
  });
});

describe("parseChallenge", () => {
  it("reads a registry's bearer challenge", () => {
    const header = 'Bearer realm="https://auth.docker.io/token",service="registry.docker.io",scope="repository:library/postgres:pull"';
    expect(parseChallenge(header)).toEqual({ realm: "https://auth.docker.io/token", service: "registry.docker.io", scope: "repository:library/postgres:pull" });
    expect(parseChallenge('Basic realm="x"')).toBeNull();
    expect(parseChallenge(null)).toBeNull();
  });
});

describe("platformsOf", () => {
  it("lists the index's platforms without attestations, keeping ARM variants that matter", () => {
    const index = {
      manifests: [
        { platform: { os: "linux", architecture: "amd64" } },
        { platform: { os: "linux", architecture: "arm64", variant: "v8" } },
        { platform: { os: "linux", architecture: "arm", variant: "v7" } },
        { platform: { os: "unknown", architecture: "unknown" } },
        { platform: { os: "linux", architecture: "amd64" } },
      ],
    };
    expect(platformsOf(index)).toEqual(["linux/amd64", "linux/arm/v7", "linux/arm64"]);
  });
});

describe("pinStack", () => {
  it("pins each image and leaves the rest of the file as it was", () => {
    const text = 'services:\n  db:\n    image: docker.io/library/postgres:18.7-alpine # the database\n  ui:\n    image: "ghcr.io/kafbat/kafka-ui:v1.5.1@sha256:' + "b".repeat(64) + '"\n    environment:\n      IMAGE: nope\n';
    const resolved = new Map([
      ["docker.io/library/postgres:18.7-alpine", DIGEST],
      ["ghcr.io/kafbat/kafka-ui:v1.5.1", DIGEST],
    ]);
    expect(stackImages(text)).toEqual(["docker.io/library/postgres:18.7-alpine", "ghcr.io/kafbat/kafka-ui:v1.5.1"]);
    expect(pinStack(text, resolved)).toBe(
      `services:\n  db:\n    image: docker.io/library/postgres:18.7-alpine@${DIGEST} # the database\n  ui:\n    image: "ghcr.io/kafbat/kafka-ui:v1.5.1@${DIGEST}"\n    environment:\n      IMAGE: nope\n`,
    );
  });
});

describe("addSizes", () => {
  it("adds each architecture that every image has", () => {
    expect(addSizes([{ amd64: 10, arm64: 4 }, { amd64: 5 }])).toEqual({ amd64: 15 });
    expect(addSizes([])).toEqual({});
  });
});

describe("newerTag", () => {
  it("moves to the newest tag of the same kind, across a major version", () => {
    expect(newerTag("13.6.5", ["13", "13.6", "13.6.5", "17.0.0", "17.0.1", "17.0.1-amd64", "latest"])).toBe("17.0.1");
    expect(newerTag("18.7-alpine", ["18.8", "18.8-bookworm", "18.8-alpine", "19.0-alpine", "19beta1-alpine", "18.10-alpine"])).toBe("19.0-alpine");
    expect(newerTag("v1.35.1", ["v1.36.0", "1.40.0", "v1.4.9"])).toBe("v1.36.0");
  });

  it("compares numbers, not text", () => {
    expect(newerTag("4.4.2-management-alpine", ["4.4.10-management-alpine", "4.4.9-management-alpine"])).toBe("4.4.10-management-alpine");
  });

  it("finds nothing when the tag is the newest or has no version", () => {
    expect(newerTag("17.0.1", ["17.0.0", "13.6.5", "17.0.1"])).toBeNull();
    expect(newerTag("vnext-latest", ["vnext-latest", "latest"])).toBeNull();
  });
});

describe("summary", () => {
  it("lists each move and calls out a new major version", () => {
    const text = summary([
      { templates: ["postgres", "postgres-pgadmin"], reference: "docker.io/library/postgres:18.7-alpine", from: "18.7-alpine", to: "19.0-alpine", major: true },
      { templates: ["nats"], reference: "docker.io/library/nats:2.15.4-alpine", from: "2.15.4-alpine", to: "2.15.5-alpine", major: false },
    ]);
    expect(text).toContain("| postgres, postgres-pgadmin | `docker.io/library/postgres:18.7-alpine` | `19.0-alpine` | New major version");
    expect(text).toContain("| nats | `docker.io/library/nats:2.15.4-alpine` | `2.15.5-alpine` |  |");
    expect(summary([])).toMatch(/^Every template image is on the newest tag/);
  });
});
