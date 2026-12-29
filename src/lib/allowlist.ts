/**
 * The registries an organization's policy lets Quayside use: the window's copy of
 * `Allowlist::check` in src-tauri/src/org/allow.rs. It imports only `t` at runtime, so the demo's
 * fixtures can use it without loading the rest of the app's modules.
 */
import type { EngineKind } from "./api";
import { t } from "./i18n";

/** One list of registries and where it's set. */
export interface AllowRule {
  /** `registries.allow`, or `WSLContainerRegistryAllowlist` for Windows' list for WSL Containers. */
  key: string;
  source: string;
  patterns: string[];
  /** The engines it limits; every engine when empty. */
  engines: EngineKind[];
  /** Entries that aren't registries, which match nothing. */
  invalid: string[];
}

export interface Allowlist {
  rules: AllowRule[];
}

export interface Refusal {
  key: string;
  /** The registry, or the registry and repository when the list allows part of the registry. */
  registry: string;
  message: string;
}

export const POLICY_KEY = "registries.allow";
export const INTUNE_NAME = "WSLContainerRegistryAllowlist";

const DOCKER_HUB_NAMES = new Set(["index.docker.io", "registry-1.docker.io", "registry.hub.docker.com"]);
const canonicalHost = (host: string) => {
  const lower = host.toLowerCase();
  return DOCKER_HUB_NAMES.has(lower) ? "docker.io" : lower;
};

/** An image ID, with or without `sha256:`, names an image already on the engine. */
export function isImageId(reference: string): boolean {
  const r = reference.trim();
  return /^[0-9a-f]{64}$/.test(r.startsWith("sha256:") ? r.slice(7) : r);
}

/** Where an image pulls from, as Docker reads it: `redis` is docker.io and library/redis. */
export function origin(reference: string): { registry: string; repository: string } | null {
  const s = reference.trim();
  if (!s || s.length > 1024 || /[\s$\{\}]/.test(s) || /\p{Cc}/u.test(s)) return null;
  let name = s.split("@")[0];
  const slash = name.lastIndexOf("/") + 1;
  const colon = name.slice(slash).lastIndexOf(":");
  if (colon >= 0) name = name.slice(0, slash + colon);
  const first = name.indexOf("/");
  let registry = "docker.io";
  let path = name.toLowerCase();
  if (first > 0) {
    const head = name.slice(0, first);
    if (/[.:]/.test(head) || head.toLowerCase() === "localhost") {
      registry = canonicalHost(head);
      path = name.slice(first + 1).toLowerCase();
    }
  }
  if (!path || !registry || path.split("/").some((p) => !p)) return null;
  const repository = registry === "docker.io" && !path.includes("/") ? `library/${path}` : path;
  return { registry, repository };
}

/** `host:5000` → [`host`, `5000`]. */
function splitPort(host: string): [string, string | null] {
  const at = host.lastIndexOf(":");
  if (at > 0 && /^\d+$/.test(host.slice(at + 1))) return [host.slice(0, at), host.slice(at + 1)];
  return [host, null];
}

interface Pattern {
  wildcard: boolean;
  host: string;
  port: string | null;
  path: string;
}

const PATTERN = /^(\*\.)?[a-z0-9-]+(\.[a-z0-9-]+)*(:\d{1,5})?(\/[a-z0-9._\/-]*)?$/;

function parsePattern(text: string): Pattern | null {
  const t = text.trim().toLowerCase();
  if (!PATTERN.test(t) || t.split("/").some((seg) => seg === "..") || /(^|\.)-/.test(t.split("/")[0])) return null;
  const slash = t.indexOf("/");
  let host = slash >= 0 ? t.slice(0, slash) : t;
  const path = slash >= 0 ? t.slice(slash + 1).replace(/\/+$/, "") : "";
  const wildcard = host.startsWith("*.");
  if (wildcard) host = host.slice(2);
  const [name, port] = splitPort(host);
  return { wildcard, host: wildcard ? name : canonicalHost(name), port, path };
}

function coversHost(p: Pattern, registry: string): boolean {
  const [name, port] = splitPort(registry);
  const named = p.wildcard ? name.length > p.host.length + 1 && name.endsWith(`.${p.host}`) : name === p.host;
  return named && (p.port === null || p.port === port);
}

function covers(p: Pattern, o: { registry: string; repository: string }): boolean {
  if (!coversHost(p, o.registry)) return false;
  const under = (prefix: string) => o.repository === prefix || o.repository.startsWith(`${prefix}/`);
  return !p.path || under(p.path) || (o.registry === "docker.io" && !p.path.includes("/") && under(`library/${p.path}`));
}

function refusalText(key: string, name: string): string {
  return key === POLICY_KEY
    ? t("allowlist.refusal.policy", "Your organization doesn't allow images from {{registry}} ({{key}}).", { registry: name, key: POLICY_KEY })
    : t("allowlist.refusal.wslContainers", "Windows doesn't allow WSL Containers to use images from {{registry}} ({{key}}).", { registry: name, key: INTUNE_NAME });
}

const applies = (rule: AllowRule, engine: EngineKind | null) => rule.engines.length === 0 || (engine !== null && rule.engines.includes(engine));

/**
 * Why the lists refuse `reference` on `engine`, or null: the window's copy of
 * `Allowlist::check` in src-tauri/src/org/allow.rs, held to the same cases (src/test/org.test.ts).
 */
export function checkReference(list: Allowlist | null | undefined, engine: EngineKind | null, reference: string): Refusal | null {
  if (!list || list.rules.length === 0 || isImageId(reference)) return null;
  for (const rule of list.rules.filter((r) => applies(r, engine))) {
    const o = origin(reference);
    if (!o) {
      const shown = reference.trim().slice(0, 120);
      return { key: rule.key, registry: shown, message: t("allowlist.refusal.unknownRegistry", "Quayside can't tell which registry {{reference}} comes from, and your organization limits the registries it uses ({{key}}).", { reference: shown, key: rule.key }) };
    }
    const patterns = rule.patterns.map(parsePattern).filter((p): p is Pattern => p !== null);
    if (patterns.some((p) => covers(p, o))) continue;
    const name = patterns.some((p) => coversHost(p, o.registry)) ? `${o.registry}/${o.repository}` : o.registry;
    return { key: rule.key, registry: name, message: refusalText(rule.key, name) };
  }
  return null;
}

/** Why a whole registry is out of reach: no pattern covers its host at all. Null when any part of it is allowed. */
export function registryRefusal(list: Allowlist | null | undefined, engine: EngineKind | null, host: string): Refusal | null {
  if (!list) return null;
  const registry = canonicalHost(host);
  for (const rule of list.rules.filter((r) => applies(r, engine))) {
    const patterns = rule.patterns.map(parsePattern).filter((p): p is Pattern => p !== null);
    if (!patterns.some((p) => coversHost(p, registry))) return { key: rule.key, registry, message: refusalText(rule.key, registry) };
  }
  return null;
}
