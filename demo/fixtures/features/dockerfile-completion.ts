/**
 * Completion in the Dockerfile editor (docs/specs/dockerfile-editor.md, "Completion"): the files
 * COPY and ADD complete from the build folder (`craft_context_paths`), tags for the signed-in
 * private registry's repositories, and registries that can't be reached. Image search, Docker Hub's
 * tags, GitHub packages and the private registry's catalog come from the shared fixtures.
 */
import type { HubTag } from "../../../src/lib/api";
import type { ContextListing } from "../../../src/lib/dockerfileCompletion/paths";
import { demoCheck } from "../craft";
import type { Handler } from "../plumbing";
import { scenario } from "../world";

const ID = "dockerfile-completion";

export const scenarios = {
  [`${ID}-offline`]: "No registry can be reached: completion offers the engine's images, the built-in list and the file's stages, and its list says which registry didn't answer.",
};

const offline = () => scenario === `${ID}-offline`;
const DAY = 24 * 60 * 60 * 1000;
const ago = (days: number) => new Date(Date.now() - days * DAY).toISOString();

/** The workbench's sample lives here; its .dockerignore appears once the fix that writes one is applied. */
const SAMPLE_CONTEXT = "C:\\src\\storefront\\api";

/** A Node.js API's build folder, by folder inside it. */
const TREE: Record<string, [name: string, dir: boolean][]> = {
  "": [
    [".git", true],
    ["dist", true],
    ["node_modules", true],
    ["public", true],
    ["src", true],
    ["test", true],
    [".dockerignore", false],
    [".env", false],
    ["Dockerfile", false],
    ["package-lock.json", false],
    ["package.json", false],
    ["README.md", false],
    ["tsconfig.json", false],
  ],
  src: [
    ["db", true],
    ["routes", true],
    ["index.ts", false],
    ["server.ts", false],
  ],
  "src/db": [
    ["pool.ts", false],
    ["schema.sql", false],
  ],
  "src/routes": [
    ["health.ts", false],
    ["orders.ts", false],
    ["products.ts", false],
  ],
  public: [
    ["favicon.ico", false],
    ["index.html", false],
  ],
  test: [["orders.test.ts", false]],
  dist: [["index.js", false]],
};
const IGNORED = new Set([".git", "dist", "node_modules", ".env"]);

function contextPaths(context: string, dir: string): ContextListing {
  const parts = dir.replace(/\\/g, "/").split("/").filter((p) => p && p !== ".");
  if (dir.trim().startsWith("/") || /^[A-Za-z]:/.test(dir) || parts.includes("..")) throw { code: "invalidInput", message: "That folder isn't inside the build folder.", detail: null };
  const hasIgnore = context !== SAMPLE_CONTEXT || demoCheck().ignoreExists;
  const at = parts.join("/");
  // `.dockerignore` lists folders at the top, so everything inside one is left out too.
  const entries = (TREE[at] ?? [])
    .filter(([name]) => hasIgnore || name !== ".dockerignore")
    .map(([name, isDir]) => ({ name, dir: isDir, ignored: hasIgnore && IGNORED.has(at ? at.split("/")[0] : name) }));
  return { entries, truncated: false };
}

/** Tags of the signed-in private registry's repositories, as `image_tags` reads them with the engine's sign-in. */
function privateTags(): HubTag[] {
  const both = ["linux/amd64", "linux/arm64"];
  return [
    { name: "1.4.2", updated: ago(2), sizeBytes: 61_400_000, platforms: both },
    { name: "1.4", updated: ago(2), sizeBytes: 61_400_000, platforms: both },
    { name: "1.3.9", updated: ago(19), sizeBytes: 60_900_000, platforms: both },
    { name: "main", updated: ago(0.2), sizeBytes: 61_700_000, platforms: both },
    { name: "pr-482", updated: ago(1), sizeBytes: 61_650_000, platforms: ["linux/amd64"] },
  ];
}

// i18n-ignore-start: registries' own names, as the backend words these errors
const unreachable = (registry: string) => Promise.reject({ code: "command", message: `Couldn't reach ${registry}.`, detail: null });
const registryName = (reference: string) => {
  const host = /^([^/]+\.[^/]+|localhost(:\d+)?)\//.exec(reference)?.[1];
  return host === "quay.io" ? "Quay" : host === "mcr.microsoft.com" ? "Microsoft Artifact Registry" : (host ?? "Docker Hub");
};
const sourceName = (source: unknown) => (source === "quay" ? "Quay" : source === "mcr" ? "Microsoft Artifact Registry" : "Docker Hub");
// i18n-ignore-end

export const handlers: Record<string, Handler> = {
  craft_context_paths: (a) => contextPaths(String(a.context ?? ""), String(a.dir ?? "")),
};

export const wraps: Record<string, (base: Handler) => Handler> = {
  image_search: (base) => (a) => (offline() ? unreachable(sourceName(a.source)) : base(a)),
  image_tags: (base) => (a) => {
    const repository = String(a.repository ?? "");
    if (offline()) return unreachable(registryName(repository));
    return repository.startsWith("contosoregistry.azurecr.io/") ? privateTags() : base(a);
  },
  registry_tag_details: (base) => (a) => (offline() ? unreachable(registryName(String(a.reference ?? ""))) : base(a)),
  ghcr_browse: (base) => (a) => (offline() ? unreachable("GitHub") : base(a)),
  registry_catalog: (base) => (a) => (offline() ? unreachable(String(a.server ?? "")) : base(a)),
};
