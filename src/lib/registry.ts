import { readJson, writeJson } from "./storage";

/** Fired to open the sign-in dialog from places outside the UI provider, such as a failed pull. */
export const SIGN_IN_EVENT = "quayside:sign-in";

export function requestSignIn(server?: string) {
  window.dispatchEvent(new CustomEvent(SIGN_IN_EVENT, { detail: server ?? "" }));
}

/** The registry host in an image reference, or Docker Hub when there isn't one. */
export function registryOf(reference: string): string {
  const first = reference.split("/")[0];
  return reference.includes("/") && (first.includes(".") || first.includes(":") || first === "localhost") ? first : "docker.io";
}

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

/** Engine errors that mean "sign in first" rather than "this image doesn't exist". */
export function isAuthError(message: string) {
  return /unauthori[sz]ed|authentication required|denied|requested access to the resource is denied|without a sign-in|401|403/i.test(message);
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
