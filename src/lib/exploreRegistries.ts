import { readJson, writeJson } from "./storage";

/** Explore's registry tabs and the owners it finds on GitHub, loaded with Explore and Settings. Apart from registry.ts, which startup loads. */

/**
 * The GitHub user or organization in what someone typed or pasted: `dotnet`, `@dotnet`,
 * `ghcr.io/dotnet/sdk` or `https://github.com/orgs/dotnet/packages`. Null when it isn't one.
 */
export function githubOwner(text: string): string | null {
  const path = text
    .trim()
    .replace(/^https?:\/\//i, "")
    .replace(/^(www\.)?(ghcr\.io|github\.com)\/((orgs|users)\/)?/i, "")
    .replace(/^@/, "");
  const owner = path.split(/[/?#]/)[0];
  return /^[a-z\d][a-z\d-]{0,38}$/i.test(owner) ? owner.toLowerCase() : null;
}

/** Explore's built-in tabs by host; any other registry gets a tab named after its host. */
export const EXPLORE_TABS: Record<string, string> = { "docker.io": "hub", "quay.io": "quay", "mcr.microsoft.com": "mcr", "ghcr.io": "ghcr" };

export function exploreHref(server: string) {
  return `/explore?registry=${encodeURIComponent(EXPLORE_TABS[server] ?? server)}`;
}

/** Registries added to Explore with its + button, as hosts. */
export const EXPLORE_REGISTRIES_KEY = "quayside.explore.registries.v1";

export function savedExploreRegistries(): string[] {
  return readJson<string[]>(EXPLORE_REGISTRIES_KEY, [], (v) => Array.isArray(v) && v.every((s) => typeof s === "string"));
}

export function saveExploreRegistries(hosts: string[]) {
  writeJson(EXPLORE_REGISTRIES_KEY, hosts);
}
