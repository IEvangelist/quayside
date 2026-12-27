import Ajv from "ajv";
import addFormats from "ajv-formats";
import { existsSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { withServerVersion } from "./version.mjs";

const root = new URL("../", import.meta.url);
const read = (path) => readFileSync(new URL(path, root), "utf8");
const serverText = read("server.json");
const server = JSON.parse(serverText);
const SITE = "https://ievangelist.github.io/quayside/";

// The registry publishes each schema version at a dated URL and never changes it, so server.json's
// $schema picks a copy in scripts/mcp-registry/<date>/.
function schemaFor(url) {
  const date = /^https:\/\/static\.modelcontextprotocol\.io\/schemas\/(\d{4}-\d{2}-\d{2})\/server\.schema\.json$/.exec(url)?.[1];
  if (!date) throw new Error(`server.json's $schema isn't a published MCP Registry schema: ${url}`);
  const file = new URL(`scripts/mcp-registry/${date}/server.schema.json`, root);
  if (!existsSync(file)) throw new Error(`Download ${url} to scripts/mcp-registry/${date}/server.schema.json`);
  return JSON.parse(readFileSync(file, "utf8"));
}

const schema = schemaFor(server.$schema);
const ajv = new Ajv({ allErrors: true });
// The registry's schema documents fields with `example`, which JSON Schema doesn't define.
ajv.addVocabulary(["example"]);
addFormats(ajv);
const validate = ajv.compile(schema);
const problems = (listing) => (validate(listing) ? [] : validate.errors.map((e) => `${e.instancePath || "/"} ${e.message}`));

describe("server.json, Quayside's MCP Registry listing", () => {
  it("follows the registry schema it names", () => {
    expect(schema.$id).toBe(server.$schema);
    expect(problems(server)).toEqual([]);
  });

  it("would fail that schema past the registry's limits", () => {
    expect(problems({ ...server, description: `${server.description}.` }).join("\n")).toMatch(/^\/description /m);
    expect(problems({ ...server, name: "quayside" }).join("\n")).toMatch(/^\/name /m);
  });

  it("describes this version of Quayside", () => {
    const app = JSON.parse(read("src-tauri/tauri.conf.json")).version;
    expect(JSON.parse(read("package.json")).version).toBe(app);
    expect(server.version).toBe(app);
    for (const pkg of server.packages ?? []) if ("version" in pkg) expect(pkg.version, pkg.identifier).toBe(app);
  });

  // The release workflow signs in with its GitHub OIDC token, and the registry lets that token
  // publish names under io.github.<repository owner>/, matching case.
  it("is named where the release workflow can publish it", () => {
    const owner = new URL(server.repository.url).pathname.split("/")[1];
    expect(server.repository.source).toBe("github");
    expect(server.name.startsWith(`io.github.${owner}/`), server.name).toBe(true);
  });

  it("links to a docs page and files the website serves", () => {
    expect(server.websiteUrl.startsWith(`${SITE}docs/`), server.websiteUrl).toBe(true);
    const page = server.websiteUrl.slice(`${SITE}docs/`.length);
    expect(existsSync(new URL(`website/content/docs/${page}.md`, root)), server.websiteUrl).toBe(true);
    // website/scripts/sync.mjs copies the app's public/logo.svg to the site's root.
    for (const { src } of server.icons ?? []) {
      expect(src.startsWith(SITE), src).toBe(true);
      expect(existsSync(new URL(`public/${src.slice(SITE.length)}`, root)), src).toBe(true);
    }
  });
});

describe("withServerVersion", () => {
  it("sets the listing's version and every package version", () => {
    const listing = {
      name: "io.github.example/server",
      version: "1.0.0",
      packages: [
        { registryType: "mcpb", identifier: "https://github.com/example/server/releases/download/v1.0.0/server.mcpb", version: "1.0.0" },
        { registryType: "mcpb", identifier: "https://github.com/example/server/releases/download/v1.0.0/other.mcpb" },
      ],
    };
    expect(JSON.parse(withServerVersion(JSON.stringify(listing), "1.1.0"))).toEqual({
      ...listing,
      version: "1.1.0",
      packages: [{ ...listing.packages[0], version: "1.1.0" }, listing.packages[1]],
    });
  });

  // scripts/version.mjs rewrites server.json at every release; anything besides the version showing
  // up in that diff means server.json isn't formatted the way JSON.stringify writes it. Windows
  // checkouts have CRLF line endings, which the rewrite keeps.
  it("changes only the version line of server.json, in either line ending", () => {
    const lf = serverText.replace(/\r\n/g, "\n");
    for (const text of [lf, lf.replace(/\n/g, "\r\n")]) {
      expect(withServerVersion(text, "9.8.7")).toBe(text.replace(`"version": "${server.version}"`, `"version": "9.8.7"`));
    }
  });
});
