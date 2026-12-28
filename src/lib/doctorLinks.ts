import { registryOf } from "./registry";

/**
 * Where Run Network Doctor appears (failed pulls and pushes, Explore errors): small enough for the
 * startup bundle, so the Activity panel and toasts can offer it without loading Network Doctor.
 */

/** What Network Doctor checks when nothing else is named: the registry nearly every pull starts at. */
export const DEFAULT_TARGET = "registry-1.docker.io";

/**
 * Failures the way out can explain: timeouts, names that don't resolve, refused or reset
 * connections, proxies and certificates. A registry's own answers (not found, denied) aren't.
 */
export function isNetworkError(message: string | null | undefined): boolean {
  if (!message) return false;
  if (/manifest unknown|not found|unauthori[sz]ed|denied|authentication required|toomanyrequests|rate limit/i.test(message)) return false;
  return /time(d)? ?out|deadline exceeded|no such host|lookup |resolv|getaddrinfo|dns|connection (refused|reset|closed)|actively refused|forcibly closed|unreachable|no route|eof|x509|certificate|tls|handshake|proxy|network/i.test(message);
}

/** The host to check for a registry server: Docker Hub's registry for docker.io; none on this computer. */
export function registryTarget(server: string): string | null {
  const host = server === "docker.io" || server === "index.docker.io" ? DEFAULT_TARGET : server;
  return /^(localhost|127\.|\[?::1\]?)/i.test(host) ? null : host;
}

/** The host to check for an image reference, such as nginx:1.27 or ghcr.io/owner/app. */
export function imageTarget(reference: string): string | null {
  return registryTarget(registryOf(reference));
}

/** A pull's or push's image, from its job title ("Pull nginx:1.27", maybe "· asked by …"). */
export function transferReference(title: string): string | null {
  return title.match(/^(?:Pull|Push) (\S+)/)?.[1] ?? null;
}

/** Diagnostics > Network Doctor with the target filled in; `run` starts at once when the helper is there. */
export function doctorHref({ target, from, run }: { target?: string | null; from?: string | null; run?: boolean } = {}): string {
  const params = new URLSearchParams({ tab: "network" });
  if (target) params.set("target", target);
  if (from) params.set("from", from);
  if (run) params.set("run", "1");
  return `/diagnostics?${params.toString()}`;
}
