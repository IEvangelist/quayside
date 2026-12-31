/**
 * Image suggestions for the Dockerfile editor's completion and hovers (docs/specs/dockerfile-editor.md,
 * "Images"). Names come from the engine's images, a built-in list of official and widely used bases,
 * and registries: Docker Hub, Quay and Microsoft Artifact Registry search, GitHub packages and the
 * repositories of registries the engine signed in to. Tags and digests come from the registry that
 * holds the image.
 *
 * Built-in sources answer at once. Registries answer through `lookup`: an answer is kept for 10
 * minutes by source and text, each source asks one thing at a time, and a request still waiting its
 * turn when its signal aborts never goes out. Only the name being typed reaches a registry, and only
 * the registry the name is on (Docker Hub for names without one). Nothing here imports CodeMirror.
 */
import { api, type EngineKind, type GhcrListing, type HubTag, type Image, type Registry, type ScanReport, type SearchHit, type TagDetails } from "./api";
import { t } from "./i18n";
import { platform } from "./platform";
import { queryClient } from "./queryClient";

/** Where a suggestion came from, which sets its label and its rank among equally good matches. */
export type SuggestSource = "stage" | "local" | "builtin" | "hub" | "quay" | "mcr" | "ghcr" | "registry" | "host";

export interface ImageSuggestion {
  /** What a FROM line names: `node`, `bitnami/redis`, `mcr.microsoft.com/dotnet/sdk`, `contoso.azurecr.io/api`. */
  name: string;
  source: SuggestSource;
  /** A line about it, when there's one. */
  about: string;
  official: boolean;
  pulls: number | null;
  /** The signed-in registry it's on, for `registry` and `host`. */
  registry?: string;
}

export interface TagSuggestion {
  name: string;
  /** `local` for a tag the engine has. */
  source: "local" | "registry";
  /** When the tag was pushed (or, for a local one, built), as ISO time. */
  updated: string | null;
  sizeBytes: number | null;
  platforms: string[];
  /** Runs on this computer: its platforms include this computer's, or the registry doesn't say. */
  native: boolean;
}

/** The most items one answer holds. */
export const MAX_ITEMS = 50;
/** How long a registry's answer is kept. */
export const CACHE_MS = 10 * 60_000;
/** How long a failure is kept before the registry is asked again. */
export const FAILURE_MS = 60_000;
/** How long after the last keystroke a registry is asked. */
export const QUIET_MS = 150;

// ───────────── References ─────────────

export interface ImageRef {
  /** The registry's host (`mcr.microsoft.com`, `localhost:5000`), or null for Docker Hub. */
  host: string | null;
  /** The repository without the host: `dotnet/sdk`, `node`. */
  path: string;
  tag: string | null;
  digest: string | null;
}

/** A first segment is a registry's host when it has a dot or a port, or is localhost. */
export function isHost(segment: string): boolean {
  return segment.includes(".") || segment.includes(":") || segment === "localhost";
}

/** Splits an image reference into its host, repository, tag and digest. */
export function parseReference(text: string): ImageRef {
  let rest = text.trim();
  let digest: string | null = null;
  const at = rest.indexOf("@");
  if (at >= 0) {
    digest = rest.slice(at + 1);
    rest = rest.slice(0, at);
  }
  let tag: string | null = null;
  const colon = rest.lastIndexOf(":");
  if (colon > rest.lastIndexOf("/") && !(rest.indexOf("/") < 0 && isHost(rest.slice(0, colon)) && /^\d*$/.test(rest.slice(colon + 1)))) {
    tag = rest.slice(colon + 1);
    rest = rest.slice(0, colon);
  }
  const slash = rest.indexOf("/");
  if (slash > 0 && isHost(rest.slice(0, slash))) return { host: rest.slice(0, slash), path: rest.slice(slash + 1), tag, digest };
  return { host: null, path: rest, tag, digest };
}

/** An image name as a FROM line writes it: Docker Hub's own prefixes dropped, so `docker.io/library/node` is `node`. */
export function shortName(name: string): string {
  return name.replace(/^(?:docker\.io|index\.docker\.io|registry-1\.docker\.io)\//, "").replace(/^library\//, "");
}

/** `node:22` and `docker.io/library/node:22` are the same image; `node` means `node:latest`. */
export function sameImage(a: string, b: string): boolean {
  const key = (ref: string) => {
    const r = parseReference(ref);
    return `${shortName(r.host ? `${r.host}/${r.path}` : r.path)}:${r.tag || "latest"}`.toLowerCase();
  };
  return key(a) === key(b);
}

// ───────────── Built-in images ─────────────

interface BuiltIn {
  name: string;
  about: () => string;
}

/** Official and widely used bases, most used first, so completion works offline and names the usual choices first. */
const BUILT_IN: BuiltIn[] = [
  { name: "alpine", about: () => t("imageSuggest.builtin.alpine", "Alpine Linux, about 5 MB, with apk") },
  { name: "debian", about: () => t("imageSuggest.builtin.debian", "Debian Linux, with apt") },
  { name: "ubuntu", about: () => t("imageSuggest.builtin.ubuntu", "Ubuntu Linux, with apt") },
  { name: "node", about: () => t("imageSuggest.builtin.node", "Node.js, on Debian or Alpine") },
  { name: "python", about: () => t("imageSuggest.builtin.python", "Python, on Debian or Alpine") },
  { name: "golang", about: () => t("imageSuggest.builtin.golang", "Go's compiler and tools") },
  { name: "eclipse-temurin", about: () => t("imageSuggest.builtin.temurin", "Java from Eclipse Temurin, as a JDK or a JRE") },
  { name: "mcr.microsoft.com/dotnet/sdk", about: () => t("imageSuggest.builtin.dotnetSdk", "The .NET SDK, to build .NET apps") },
  { name: "mcr.microsoft.com/dotnet/aspnet", about: () => t("imageSuggest.builtin.dotnetAspnet", "The ASP.NET Core runtime, to run web apps") },
  { name: "mcr.microsoft.com/dotnet/runtime", about: () => t("imageSuggest.builtin.dotnetRuntime", "The .NET runtime, to run console apps") },
  { name: "nginx", about: () => t("imageSuggest.builtin.nginx", "nginx, to serve files or pass requests on") },
  { name: "rust", about: () => t("imageSuggest.builtin.rust", "Rust's compiler and Cargo") },
  { name: "ruby", about: () => t("imageSuggest.builtin.ruby", "Ruby, with Bundler") },
  { name: "php", about: () => t("imageSuggest.builtin.php", "PHP, with FPM and Apache variants") },
  { name: "scratch", about: () => t("imageSuggest.builtin.scratch", "An empty image, for a static binary and nothing else") },
  { name: "busybox", about: () => t("imageSuggest.builtin.busybox", "BusyBox's Unix tools in a few MB") },
  { name: "gcr.io/distroless/static-debian12", about: () => t("imageSuggest.builtin.distrolessStatic", "Distroless: only what a static binary needs") },
  { name: "gcr.io/distroless/base-debian12", about: () => t("imageSuggest.builtin.distrolessBase", "Distroless with glibc and OpenSSL") },
  { name: "gcr.io/distroless/cc-debian12", about: () => t("imageSuggest.builtin.distrolessCc", "Distroless with the C++ runtime, for Rust and C++") },
  { name: "gcr.io/distroless/nodejs22-debian12", about: () => t("imageSuggest.builtin.distrolessNode", "Distroless with Node.js 22") },
  { name: "gcr.io/distroless/python3-debian12", about: () => t("imageSuggest.builtin.distrolessPython", "Distroless with Python 3") },
  { name: "gcr.io/distroless/java21-debian12", about: () => t("imageSuggest.builtin.distrolessJava", "Distroless with Java 21") },
  { name: "cgr.dev/chainguard/static", about: () => t("imageSuggest.builtin.chainguardStatic", "Chainguard's minimal base for static binaries") },
  { name: "cgr.dev/chainguard/wolfi-base", about: () => t("imageSuggest.builtin.wolfi", "Wolfi, Chainguard's minimal Linux, with apk") },
  { name: "mcr.microsoft.com/dotnet/runtime-deps", about: () => t("imageSuggest.builtin.dotnetRuntimeDeps", "What a self-contained .NET app needs, without .NET") },
  { name: "maven", about: () => t("imageSuggest.builtin.maven", "Apache Maven with a JDK") },
  { name: "gradle", about: () => t("imageSuggest.builtin.gradle", "Gradle with a JDK") },
  { name: "amazoncorretto", about: () => t("imageSuggest.builtin.corretto", "Java from Amazon Corretto") },
  { name: "httpd", about: () => t("imageSuggest.builtin.httpd", "Apache HTTP Server") },
  { name: "caddy", about: () => t("imageSuggest.builtin.caddy", "Caddy, a web server that gets its own certificates") },
  { name: "redis", about: () => t("imageSuggest.builtin.redis", "Redis, an in-memory data store") },
  { name: "postgres", about: () => t("imageSuggest.builtin.postgres", "PostgreSQL") },
  { name: "mysql", about: () => t("imageSuggest.builtin.mysql", "MySQL") },
  { name: "mariadb", about: () => t("imageSuggest.builtin.mariadb", "MariaDB") },
  { name: "mongo", about: () => t("imageSuggest.builtin.mongo", "MongoDB") },
  { name: "rabbitmq", about: () => t("imageSuggest.builtin.rabbitmq", "RabbitMQ, a message broker") },
  { name: "fedora", about: () => t("imageSuggest.builtin.fedora", "Fedora Linux, with dnf") },
  { name: "almalinux", about: () => t("imageSuggest.builtin.almalinux", "AlmaLinux, built from Red Hat Enterprise Linux's sources") },
  { name: "amazonlinux", about: () => t("imageSuggest.builtin.amazonlinux", "Amazon Linux, as AWS runs it") },
  { name: "mcr.microsoft.com/windows/servercore", about: () => t("imageSuggest.builtin.servercore", "Windows Server Core, for Windows containers") },
  { name: "mcr.microsoft.com/windows/nanoserver", about: () => t("imageSuggest.builtin.nanoserver", "Nano Server, the smallest Windows base") },
  { name: "mcr.microsoft.com/powershell", about: () => t("imageSuggest.builtin.powershell", "PowerShell, on Linux or Windows") },
  { name: "mcr.microsoft.com/azurelinux/base/core", about: () => t("imageSuggest.builtin.azurelinux", "Azure Linux, Microsoft's Linux distribution") },
  { name: "mcr.microsoft.com/openjdk/jdk", about: () => t("imageSuggest.builtin.msOpenjdk", "The Microsoft Build of OpenJDK") },
  { name: "composer", about: () => t("imageSuggest.builtin.composer", "Composer, PHP's package manager") },
  { name: "elixir", about: () => t("imageSuggest.builtin.elixir", "Elixir on Erlang/OTP") },
  { name: "erlang", about: () => t("imageSuggest.builtin.erlang", "Erlang/OTP") },
  { name: "perl", about: () => t("imageSuggest.builtin.perl", "Perl, with cpanm") },
  { name: "swift", about: () => t("imageSuggest.builtin.swift", "Swift's compiler and tools") },
  { name: "gcc", about: () => t("imageSuggest.builtin.gcc", "The GNU C and C++ compilers") },
  { name: "buildpack-deps", about: () => t("imageSuggest.builtin.buildpackDeps", "Debian with the usual build tools") },
  { name: "traefik", about: () => t("imageSuggest.builtin.traefik", "Traefik, a reverse proxy") },
  { name: "haproxy", about: () => t("imageSuggest.builtin.haproxy", "HAProxy, a load balancer") },
  { name: "tomcat", about: () => t("imageSuggest.builtin.tomcat", "Apache Tomcat, for Java web apps") },
  { name: "memcached", about: () => t("imageSuggest.builtin.memcached", "Memcached") },
  { name: "docker", about: () => t("imageSuggest.builtin.docker", "Docker in Docker, to build images inside a container") },
  { name: "bash", about: () => t("imageSuggest.builtin.bash", "Bash on Alpine") },
  { name: "mcr.microsoft.com/devcontainers/base", about: () => t("imageSuggest.builtin.devcontainers", "Dev container bases, with common tools") },
  { name: "mcr.microsoft.com/mssql/server", about: () => t("imageSuggest.builtin.mssql", "SQL Server on Linux") },
  { name: "cgr.dev/chainguard/node", about: () => t("imageSuggest.builtin.chainguardNode", "Chainguard's minimal Node.js") },
  { name: "cgr.dev/chainguard/python", about: () => t("imageSuggest.builtin.chainguardPython", "Chainguard's minimal Python") },
  { name: "cgr.dev/chainguard/go", about: () => t("imageSuggest.builtin.chainguardGo", "Chainguard's minimal Go toolchain") },
];

/** Public registries whose hosts complete on their own, so `mcr` offers `mcr.microsoft.com/`. */
const PUBLIC_HOSTS = ["mcr.microsoft.com", "quay.io", "ghcr.io", "gcr.io", "cgr.dev", "public.ecr.aws", "registry.k8s.io"];

export function builtInImages(): ImageSuggestion[] {
  return BUILT_IN.map((b) => ({ name: b.name, source: "builtin", about: b.about(), official: true, pulls: null }));
}

/** What the built-in list says about an image, for hovers. */
export function builtInAbout(name: string): string | null {
  const short = shortName(name);
  return BUILT_IN.find((b) => b.name === short)?.about() ?? null;
}

// ───────────── Matching and ranking ─────────────

/** How well `name` matches what's typed: higher is better, below 0 is no match. Case doesn't count. */
export function nameScore(name: string, typed: string): number {
  if (!typed) return 1;
  const n = name.toLowerCase();
  const q = typed.toLowerCase();
  if (n === q) return 100;
  if (n.startsWith(q)) return 90;
  const bare = n.slice(n.indexOf("/") + 1);
  if (bare.startsWith(q)) return 80;
  if (n.split(/[/._-]/).some((part) => part.startsWith(q))) return 60;
  if (n.includes(q)) return 40;
  let i = 0;
  for (const ch of n) if (ch === q[i]) i++;
  return i === q.length ? 10 : -1;
}

/** Among equally good matches: the file's stages, then what's on this engine, then official and signed-in images, then the rest. */
export function tierOf(s: ImageSuggestion): number {
  if (s.source === "stage") return 4;
  if (s.source === "local") return 3;
  if (s.official || s.source === "builtin" || s.source === "registry" || s.source === "ghcr") return 2;
  if (s.source === "host") return 1;
  return 0;
}

/** The best `MAX_ITEMS` suggestions for what's typed, best first, each name once (the first source to name it keeps it). Ties keep the order they came in: the built-in list's is most used first, a registry's is its own ranking. */
export function rankImages(list: ImageSuggestion[], typed: string, limit = MAX_ITEMS): ImageSuggestion[] {
  const seen = new Set<string>();
  const scored: { s: ImageSuggestion; score: number; tier: number }[] = [];
  for (const s of list) {
    const key = s.name.toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);
    const score = nameScore(s.name, typed);
    if (score < 0) continue;
    scored.push({ s, score, tier: tierOf(s) });
  }
  scored.sort((a, b) => b.score - a.score || b.tier - a.tier || (b.s.pulls ?? 0) - (a.s.pulls ?? 0));
  // Letters scattered through a name only count when nothing matches better.
  const best = scored.length ? scored[0].score : 0;
  return scored
    .filter((x) => best < 40 || x.score >= 40)
    .slice(0, limit)
    .map((x) => x.s);
}

// ───────────── Tags ─────────────

/** This computer's platform, as registries write it, for the engine in use. */
export function nativePlatform(engine: EngineKind | null): string {
  if (engine === "windows") return "windows/amd64";
  return platform === "macos" || engine === "apple" ? "linux/arm64" : "linux/amd64";
}

/** Whether a tag's platforms include `native`; a registry that doesn't say counts as yes. */
export function runsOn(platforms: string[], native: string): boolean {
  return platforms.length === 0 || platforms.some((p) => p === native || p.startsWith(`${native}/`));
}

/** Floating tags that move with each release, listed first in their group. */
const CHANNELS = new Set(["latest", "lts", "current", "stable", "mainline", "edge", "nightly", "rolling"]);

interface TagParts {
  version: number[] | null;
  /** The variant the tag is for, without its own version: `alpine` for `22-alpine3.20`, `` for `22`. */
  group: string;
  /** A tag without a version (`latest`, `lts`, `alpine`), which moves with each release. */
  channel: boolean;
}

export function tagParts(tag: string): TagParts {
  const m = /^v?(\d+(?:\.\d+)*)(.*)$/.exec(tag);
  const normalize = (rest: string) =>
    rest
      .replace(/^[-_.]+/, "")
      .split(/[-_]/)
      .map((w) => w.replace(/\d+(?:\.\d+)*$/, ""))
      .filter(Boolean)
      .join("-")
      .toLowerCase();
  if (m) return { version: m[1].split(".").map(Number), group: normalize(m[2]), channel: false };
  const [first, ...rest] = tag.toLowerCase().split("-");
  return { version: null, group: normalize(CHANNELS.has(first) ? rest.join("-") : tag), channel: true };
}

/** Newer versions first; a shorter tag before a longer one it's the start of (`22` before `22.11`). */
function compareVersions(a: number[], b: number[]): number {
  for (let i = 0; i < Math.min(a.length, b.length); i++) if (a[i] !== b[i]) return b[i] - a[i];
  return a.length - b.length;
}

/**
 * Tags in the order completion lists them: those for this computer's platform first, then by
 * variant (plain tags first, then each variant together, the most recently pushed variant first),
 * and within a variant the floating tags (`latest`, `lts`, `alpine`) newest first, then versions
 * from newest to oldest.
 */
export function sortTags<T extends { name: string; updated: string | null; native?: boolean }>(tags: T[]): T[] {
  const parts = new Map(tags.map((tag) => [tag, tagParts(tag.name)]));
  const newest = new Map<string, number>();
  for (const tag of tags) {
    const group = parts.get(tag)!.group;
    const at = tag.updated ? Date.parse(tag.updated) || 0 : 0;
    newest.set(group, Math.max(newest.get(group) ?? 0, at));
  }
  const time = (tag: T) => (tag.updated ? Date.parse(tag.updated) || 0 : 0);
  return [...tags].sort((a, b) => {
    const pa = parts.get(a)!;
    const pb = parts.get(b)!;
    return (
      Number(b.native !== false) - Number(a.native !== false) ||
      Number(pb.group === "") - Number(pa.group === "") ||
      (newest.get(pb.group) ?? 0) - (newest.get(pa.group) ?? 0) ||
      pa.group.localeCompare(pb.group) ||
      Number(pb.channel) - Number(pa.channel) ||
      (pa.channel && pb.channel ? time(b) - time(a) : 0) ||
      (pa.version && pb.version ? compareVersions(pa.version, pb.version) : 0) ||
      a.name.localeCompare(b.name)
    );
  });
}

/** Tags that start with what's typed (or contain it), ordered by `sortTags`, at most `MAX_ITEMS`. */
export function matchTags<T extends { name: string; updated: string | null; native?: boolean }>(tags: T[], typed: string): T[] {
  const q = typed.toLowerCase();
  const sorted = sortTags(tags.filter((tag) => tag.name.toLowerCase().includes(q)));
  const starts = sorted.filter((tag) => tag.name.toLowerCase().startsWith(q));
  const inside = sorted.filter((tag) => !tag.name.toLowerCase().startsWith(q));
  return [...starts, ...inside].slice(0, MAX_ITEMS);
}

// ───────────── The cache ─────────────

type Entry = { at: number; ok: true; value: unknown } | { at: number; ok: false; error: string };

/** A source's answer: its value, why it failed, or null when the request was cancelled before it went out. */
export type Fetched<T> = { ok: true; value: T } | { ok: false; error: string } | null;

const cache = new Map<string, Entry>();
const queues = new Map<string, Promise<unknown>>();
/** Registries that failed lately, by host, so one that can't be reached isn't asked on every pause in typing. */
const down = new Map<string, { at: number; error: string }>();

const cacheKey = (source: string, key: string) => `${source}\u0000${key.toLowerCase()}`;

/** The cached answer for `source` and `key`, if it's still fresh. */
export function peek<T>(source: string, key: string, now = Date.now()): Fetched<T> | undefined {
  const entry = cache.get(cacheKey(source, key));
  if (!entry || now - entry.at > (entry.ok ? CACHE_MS : FAILURE_MS)) return undefined;
  return entry.ok ? { ok: true, value: entry.value as T } : { ok: false, error: entry.error };
}

function isDown(host: string, now = Date.now()): { ok: false; error: string } | undefined {
  const failed = down.get(host);
  return failed && now - failed.at <= FAILURE_MS ? { ok: false, error: failed.error } : undefined;
}

/** Forgets every answer, for tests and for a change of sign-ins. */
export function clearSuggestCache() {
  cache.clear();
  queues.clear();
  down.clear();
  unreadable.clear();
}

function errorText(error: unknown): string {
  if (error && typeof error === "object" && "message" in error) return String((error as { message: unknown }).message);
  return String(error);
}

/**
 * `source`'s answer for `key`: from the cache while it's fresh, otherwise asked, one request at a
 * time per source. A request that's still waiting its turn when `signal` aborts never goes out and
 * settles as null; one already sent is cached when it lands, for the next keystroke. When `host`
 * failed in the last minute, it isn't asked again until then.
 */
export function lookup<T>(source: string, key: string, ask: () => Promise<T>, signal?: AbortSignal, host = source): Promise<Fetched<T>> {
  const hit = peek<T>(source, key) ?? isDown(host);
  if (hit) return Promise.resolve(hit);
  const turn = (queues.get(source) ?? Promise.resolve()).then(async (): Promise<Fetched<T>> => {
    if (signal?.aborted) return null;
    const again = peek<T>(source, key) ?? isDown(host);
    if (again) return again;
    try {
      const value = await ask();
      cache.set(cacheKey(source, key), { at: Date.now(), ok: true, value });
      down.delete(host);
      return { ok: true, value };
    } catch (error) {
      const text = errorText(error);
      cache.set(cacheKey(source, key), { at: Date.now(), ok: false, error: text });
      down.set(host, { at: Date.now(), error: text });
      return { ok: false, error: text };
    }
  });
  queues.set(
    source,
    turn.catch(() => undefined),
  );
  return turn;
}

/** Waits until `QUIET_MS` after `lastEdit`. False when `signal` aborts first. */
export function quiet(lastEdit: number, signal?: AbortSignal): Promise<boolean> {
  const wait = lastEdit + QUIET_MS - Date.now();
  if (signal?.aborted) return Promise.resolve(false);
  if (wait <= 0) return Promise.resolve(true);
  return new Promise((resolve) => {
    const timer = setTimeout(() => {
      signal?.removeEventListener("abort", onAbort);
      resolve(true);
    }, wait);
    const onAbort = () => {
      clearTimeout(timer);
      resolve(false);
    };
    signal?.addEventListener("abort", onAbort, { once: true });
  });
}

// ───────────── What the app already holds ─────────────

/** Engines whose images couldn't be read in the last minute, so completion doesn't ask on every keystroke. */
const unreadable = new Map<EngineKind, number>();

/** The engine's images, from the list the app holds; read once if it hasn't been. */
export function engineImages(engine: EngineKind): Promise<Image[]> {
  return queryClient.ensureQueryData({ queryKey: [engine, "images"], queryFn: () => api.images(engine) }).then(
    (list) => list ?? [],
    () => {
      unreadable.set(engine, Date.now());
      return [];
    },
  );
}

/** The engine's images if the app holds them now, without asking; none after a read that failed in the last minute. */
export function engineImagesNow(engine: EngineKind): Image[] | undefined {
  const held = queryClient.getQueryData<Image[]>([engine, "images"]);
  if (held) return held;
  const failed = unreadable.get(engine);
  return failed !== undefined && Date.now() - failed <= FAILURE_MS ? [] : undefined;
}

/** The registries the engine signed in to, from the list the app holds; read once if it hasn't been. */
export function signedIn(engine: EngineKind): Promise<Registry[]> {
  return queryClient.ensureQueryData({ queryKey: [engine, "registries"], queryFn: () => api.registries(engine) }).then((list) => list ?? [], () => []);
}

/** The registries the engine signed in to, if the app holds the list now. */
export function signedInNow(engine: EngineKind): Registry[] | undefined {
  return queryClient.getQueryData<Registry[]>([engine, "registries"]);
}

/** The latest scan of each image Quayside scanned, from the list the Security page reads. */
export function scanReports(engine: EngineKind): Promise<ScanReport[]> {
  return queryClient.ensureQueryData({ queryKey: [engine, "security"], queryFn: () => api.securityReports(engine) }).then((list) => list ?? [], () => []);
}

/** Repository names on the engine, each once, as FROM writes them; one in the built-in list keeps its line. */
export function localImages(images: Image[]): ImageSuggestion[] {
  const seen = new Map<string, ImageSuggestion>();
  for (const image of images) {
    if (!image.repository || image.repository === "<none>") continue;
    const name = shortName(image.repository);
    if (seen.has(name)) continue;
    const about = builtInAbout(name);
    seen.set(name, { name, source: "local", about: about ?? "", official: about !== null, pulls: null });
  }
  return [...seen.values()];
}

/** The engine's tags of `repository`, newest first. */
export function localTags(images: Image[], repository: string, engine: EngineKind | null): TagSuggestion[] {
  const want = shortName(repository).toLowerCase();
  const native = nativePlatform(engine);
  return images
    .filter((i) => i.repository && i.tag && i.tag !== "<none>" && shortName(i.repository).toLowerCase() === want)
    .map((i) => ({
      name: i.tag!,
      source: "local" as const,
      updated: i.createdAt ? new Date(i.createdAt * 1000).toISOString() : null,
      sizeBytes: i.sizeBytes,
      platforms: [native],
      native: true,
    }));
}

// ───────────── Registries ─────────────

// i18n-ignore-start: registries' own names
/** A registry's name in a sentence: "Docker Hub", "Quay", "contoso.azurecr.io". */
export function hostLabel(host: string | null): string {
  switch ((host ?? "docker.io").toLowerCase()) {
    case "docker.io":
    case "index.docker.io":
    case "registry-1.docker.io":
      return "Docker Hub";
    case "quay.io":
      return "Quay";
    case "mcr.microsoft.com":
      return "Microsoft Artifact Registry";
    case "ghcr.io":
    case "github":
      return "GitHub";
    default:
      return host ?? "Docker Hub";
  }
}
// i18n-ignore-end

/** The host a search source asks, for the per-host failure memory. */
export const hostOf = (reference: string) => (parseReference(reference).host ?? "docker.io").toLowerCase();

export interface RemoteImages {
  items: ImageSuggestion[];
  /** The registries that couldn't be reached or refused, by name. */
  failed: string[];
}

const toSuggestion = (hit: SearchHit, source: SuggestSource): ImageSuggestion => ({
  name: shortName(hit.name),
  source,
  about: hit.description,
  official: hit.official,
  pulls: hit.pulls,
});

export interface PlanStep {
  source: SuggestSource;
  /** What's asked: the text for a search, an owner for GitHub, a host for a registry's catalog. */
  key: string;
  host: string;
}

/** What goes out, and to which registry, for a name typed so far: only the registry the name is on. */
export function registryPlan(typed: string, registries: Registry[]): PlanStep[] {
  const slash = typed.indexOf("/");
  const first = slash >= 0 ? typed.slice(0, slash) : typed;
  if (slash < 0 || !isHost(first)) return typed.length >= 2 ? [{ source: "hub", key: typed, host: "docker.io" }] : [];
  const host = first.toLowerCase();
  const rest = typed.slice(slash + 1);
  if (host === "mcr.microsoft.com") return rest.length >= 2 ? [{ source: "mcr", key: rest, host }] : [];
  if (host === "quay.io") return rest.length >= 2 ? [{ source: "quay", key: rest, host }] : [];
  if (host === "ghcr.io") {
    const owner = rest.split("/")[0];
    return rest.includes("/") && /^[A-Za-z0-9-]{1,39}$/.test(owner) ? [{ source: "ghcr", key: owner.toLowerCase(), host: "github" }] : [];
  }
  if (!["docker.io", "index.docker.io"].includes(host) && registries.some((r) => r.server.replace(/^https?:\/\//, "").replace(/\/+$/, "").toLowerCase() === host)) {
    return [{ source: "registry", key: host, host }];
  }
  return [];
}

/** Signed-in registries, as hosts to type: `contoso.azurecr.io/`, and GitHub's as `ghcr.io/<your name>/`; then, once a name starts like one, public registries' hosts. */
export function registryHosts(typed: string, registries: Registry[]): ImageSuggestion[] {
  if (typed.includes("/")) return [];
  const hosts: ImageSuggestion[] = [];
  for (const r of registries) {
    const host = r.server.replace(/^https?:\/\//, "").replace(/\/+$/, "").toLowerCase();
    if (["docker.io", "index.docker.io", "registry-1.docker.io"].includes(host)) continue;
    const name = host === "ghcr.io" && r.username ? `ghcr.io/${r.username.toLowerCase()}/` : `${host}/`;
    hosts.push({ name, source: "host", about: "", official: false, pulls: null, registry: host });
  }
  if (!typed) return hosts;
  for (const host of PUBLIC_HOSTS) if (!hosts.some((h) => h.registry === host)) hosts.push({ name: `${host}/`, source: "host", about: "", official: false, pulls: null });
  return hosts.filter((h) => nameScore(h.name, typed) >= 60);
}

/** Asks the registries `plan` names, each through the cache. Null when cancelled. */
export async function remoteImages(plan: PlanStep[], signal?: AbortSignal): Promise<RemoteImages | null> {
  const answers = await Promise.all(
    plan.map(async (step): Promise<[PlanStep, Fetched<ImageSuggestion[]>]> => {
      const answer = await lookup(stepSource(step), stepKey(step), stepAsk(step), signal, step.host);
      return [step, answer && (answer.ok ? toImages(step, answer.value) : answer)];
    }),
  );
  if (signal?.aborted || answers.some(([, a]) => a === null)) return null;
  return collect(answers);
}

/** What `remoteImages` would answer from the cache alone, or undefined when some registry would have to be asked. */
export function cachedImages(plan: PlanStep[]): RemoteImages | undefined {
  const answers: [PlanStep, Fetched<ImageSuggestion[]>][] = [];
  for (const step of plan) {
    const hit = peek<unknown>(stepSource(step), stepKey(step)) ?? isDown(step.host);
    if (!hit) return undefined;
    answers.push([step, hit.ok ? toImages(step, hit.value) : hit]);
  }
  return collect(answers);
}

const stepSource = (step: PlanStep) => (step.source === "hub" || step.source === "quay" || step.source === "mcr" || step.source === "ghcr" ? step.source : "registry");
const stepKey = (step: PlanStep) => (step.source === "registry" ? step.host : step.key);

function stepAsk(step: PlanStep): () => Promise<unknown> {
  switch (step.source) {
    case "hub":
    case "quay":
    case "mcr": {
      const source = step.source;
      return () => api.imageSearch(source, step.key);
    }
    case "ghcr":
      return () => api.ghcrBrowse(step.key);
    default:
      return () => api.registryCatalog(step.host);
  }
}

function toImages(step: PlanStep, value: unknown): Fetched<ImageSuggestion[]> {
  switch (step.source) {
    case "hub":
    case "quay":
    case "mcr":
      return { ok: true, value: (value as SearchHit[]).map((h) => toSuggestion(h, step.source)) };
    case "ghcr": {
      const listing = value as GhcrListing;
      return listing.unavailable ? { ok: false, error: listing.unavailable } : { ok: true, value: listing.packages.map((h) => toSuggestion(h, "ghcr")) };
    }
    default:
      return { ok: true, value: (value as string[]).map((repo) => ({ name: `${step.host}/${repo}`, source: "registry" as const, about: "", official: false, pulls: null, registry: step.host })) };
  }
}

function collect(answers: [PlanStep, Fetched<ImageSuggestion[]>][]): RemoteImages {
  const items: ImageSuggestion[] = [];
  const failed: string[] = [];
  for (const [step, answer] of answers) {
    if (answer?.ok) items.push(...answer.value);
    else failed.push(hostLabel(step.host));
  }
  return { items, failed };
}

const toTags = (tags: HubTag[], engine: EngineKind | null): TagSuggestion[] => {
  const native = nativePlatform(engine);
  return tags.map((tag) => ({ name: tag.name, source: "registry", updated: tag.updated, sizeBytes: tag.sizeBytes, platforms: tag.platforms, native: runsOn(tag.platforms, native) }));
};

/** A repository's tags from its registry, through the cache. Null when cancelled. */
export async function remoteTags(repository: string, engine: EngineKind | null, signal?: AbortSignal): Promise<Fetched<TagSuggestion[]>> {
  const answer = await lookup<HubTag[]>("tags", shortName(repository), () => api.imageTags(repository), signal, hostOf(repository));
  return answer && (answer.ok ? { ok: true, value: toTags(answer.value, engine) } : answer);
}

/** A repository's tags from the cache alone, or undefined when its registry would have to be asked. */
export function cachedTags(repository: string, engine: EngineKind | null): Fetched<TagSuggestion[]> | undefined {
  const hit = peek<HubTag[]>("tags", shortName(repository)) ?? isDown(hostOf(repository));
  return hit && (hit.ok ? { ok: true, value: toTags(hit.value, engine) } : hit);
}

/** A tag's digest and platforms from its registry, through the cache. Null when cancelled. */
export function tagDetails(reference: string, signal?: AbortSignal): Promise<Fetched<TagDetails>> {
  return lookup<TagDetails>("digest", reference, () => api.registryTagDetails(reference), signal, hostOf(reference));
}

/** A tag's digest from the cache alone, or undefined when its registry would have to be asked. */
export function cachedDetails(reference: string): Fetched<TagDetails> | undefined {
  return peek<TagDetails>("digest", reference) ?? isDown(hostOf(reference));
}
