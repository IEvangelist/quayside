// Pins the images in Quayside's templates (templates/catalog.json and templates/stacks/*.yaml) to the
// digests their tags point at now, and records the platforms each one runs on. Run it by hand after
// changing a tag, and commit what it writes:
//
//   node scripts/templates-refresh.mjs                       # update digests and platforms
//   node scripts/templates-refresh.mjs --check               # change nothing; fail when something moved
//   node scripts/templates-refresh.mjs --inspect <ref>       # an image's ports, volumes, env, user and health check
//   node scripts/templates-refresh.mjs --tags <repository>   # the newest tags of a repository
//   node scripts/templates-refresh.mjs --outdated            # images whose repository has a newer tag of the same kind
//   node scripts/templates-refresh.mjs --bump [--summary f]  # move them to it and pin; f gets a pull request body
//
// "The same kind" is the same shape with its digits blanked: 18.7-alpine moves to 18.8-alpine or 19.0-alpine,
// never to 19.0 or 18.8-bookworm. .github/workflows/template-tags.yml runs --bump every week.
//
// It reads registries anonymously, the way an engine pulls a public image.
import { readFileSync, writeFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

const ROOT = join(import.meta.dirname, "..", "templates");
const CATALOG = join(ROOT, "catalog.json");
const STACKS = join(ROOT, "stacks");
const TIMEOUT_MS = 30_000;
const INDEX_TYPES = ["application/vnd.oci.image.index.v1+json", "application/vnd.docker.distribution.manifest.list.v2+json"];
const MANIFEST_TYPES = ["application/vnd.oci.image.manifest.v1+json", "application/vnd.docker.distribution.manifest.v2+json"];

/** `postgres:18`, `docker.io/library/postgres:18@sha256:…` or `mcr.microsoft.com/mssql/server:2022-latest`, split up. */
export function parseReference(reference) {
  const [withTag, digest = null] = reference.split("@");
  const slash = withTag.indexOf("/");
  const first = slash < 0 ? "" : withTag.slice(0, slash);
  const explicit = first.includes(".") || first.includes(":") || first === "localhost";
  let registry = explicit ? first : "docker.io";
  let path = explicit ? withTag.slice(slash + 1) : withTag;
  const colon = path.lastIndexOf(":");
  const tag = colon > path.lastIndexOf("/") ? path.slice(colon + 1) : null;
  if (tag !== null) path = path.slice(0, colon);
  if (registry === "docker.io" && !path.includes("/")) path = `library/${path}`;
  const host = registry === "docker.io" ? "registry-1.docker.io" : registry;
  return { registry, host, repository: path, tag, digest };
}

/** `Bearer realm="https://auth.docker.io/token",service="registry.docker.io",scope="repository:x:pull"` as its parts. */
export function parseChallenge(header) {
  if (!header || !/^bearer\s/i.test(header)) return null;
  const parts = {};
  for (const m of header.slice(7).matchAll(/(\w+)="([^"]*)"/g)) parts[m[1].toLowerCase()] = m[2];
  return parts.realm ? parts : null;
}

/** The platforms an index covers, without attestation entries (`unknown/unknown`). */
export function platformsOf(index) {
  const seen = new Set();
  for (const m of index.manifests ?? []) {
    const p = m.platform;
    if (!p || p.os === "unknown" || p.architecture === "unknown") continue;
    seen.add(`${p.os}/${p.architecture}${p.variant && p.architecture !== "arm64" ? `/${p.variant}` : ""}`);
  }
  return [...seen].sort();
}

/** The stack's text with each `image:` pinned to the digest `resolved` gives its reference. */
export function pinStack(text, resolved) {
  return text.replace(/^(\s*image:\s*)(["']?)([^\s"'#]+)\2(.*)$/gm, (line, lead, quote, reference, rest) => {
    const unpinned = reference.split("@")[0];
    const digest = resolved.get(unpinned);
    return digest ? `${lead}${quote}${unpinned}@${digest}${quote}${rest}` : line;
  });
}

/** The image references a stack names, without their digests. */
export function stackImages(text) {
  return [...text.matchAll(/^\s*image:\s*["']?([^\s"'#]+)/gm)].map((m) => m[1].split("@")[0]);
}

const tokens = new Map();

async function get(url, { accept, method = "GET", scope } = {}) {
  const headers = { "User-Agent": "quayside-templates-refresh" };
  if (accept) headers.Accept = accept.join(", ");
  const key = scope ?? new URL(url).host;
  if (tokens.has(key)) headers.Authorization = `Bearer ${tokens.get(key)}`;
  let response = await fetch(url, { method, headers, signal: AbortSignal.timeout(TIMEOUT_MS) });
  if (response.status === 401) {
    const challenge = parseChallenge(response.headers.get("www-authenticate"));
    if (!challenge) throw new Error(`${url} needs a sign-in Quayside can't do anonymously.`);
    const query = new URLSearchParams();
    if (challenge.service) query.set("service", challenge.service);
    query.set("scope", challenge.scope ?? scope ?? "");
    const auth = await fetch(`${challenge.realm}?${query}`, { signal: AbortSignal.timeout(TIMEOUT_MS) });
    if (!auth.ok) throw new Error(`${challenge.realm} refused an anonymous token (${auth.status}).`);
    const body = await auth.json();
    tokens.set(key, body.token ?? body.access_token);
    headers.Authorization = `Bearer ${tokens.get(key)}`;
    response = await fetch(url, { method, headers, signal: AbortSignal.timeout(TIMEOUT_MS) });
  }
  if (response.status === 429) throw new Error(`${url}: the registry's limit for anonymous requests was reached. Try again later.`);
  if (!response.ok) throw new Error(`${method} ${url}: ${response.status} ${response.statusText}`);
  return response;
}

async function manifest(ref, reference, accept = [...INDEX_TYPES, ...MANIFEST_TYPES]) {
  const url = `https://${ref.host}/v2/${ref.repository}/manifests/${reference}`;
  const response = await get(url, { accept, scope: `repository:${ref.repository}:pull` });
  return { digest: response.headers.get("docker-content-digest"), body: await response.json() };
}

async function blob(ref, digest) {
  const response = await get(`https://${ref.host}/v2/${ref.repository}/blobs/${digest}`, { scope: `repository:${ref.repository}:pull` });
  return response.json();
}

/** The architectures a template's download size is recorded for: the ones Quayside's hosts run. */
const SIZED = ["amd64", "arm64"];

/** Docker Hub's own API, which answers without counting against the registry's anonymous pull limit. */
async function fromHub(ref) {
  const [namespace, ...rest] = ref.repository.split("/");
  const url = `https://hub.docker.com/v2/namespaces/${namespace}/repositories/${rest.join("/")}/tags/${encodeURIComponent(ref.tag ?? "latest")}`;
  const response = await fetch(url, { signal: AbortSignal.timeout(TIMEOUT_MS) });
  if (!response.ok) throw new Error(`${url}: ${response.status} ${response.statusText}`);
  const tag = await response.json();
  const images = (tag.images ?? []).filter((i) => i.os && i.os !== "unknown" && i.architecture !== "unknown");
  const platforms = [...new Set(images.map((i) => `${i.os}/${i.architecture}${i.variant && i.architecture !== "arm64" ? `/${i.variant}` : ""}`))].sort();
  const size = {};
  for (const arch of SIZED) {
    const image = images.find((i) => i.os === "linux" && i.architecture === arch);
    if (image?.size) size[arch] = image.size;
  }
  return { digest: tag.digest, platforms, size };
}

/** The digest a tag points at now, the platforms behind it and its compressed size on each host architecture. */
export async function resolve(reference) {
  const ref = parseReference(reference);
  if (ref.registry === "docker.io") {
    const hub = await fromHub(ref);
    if (!hub.digest?.startsWith("sha256:")) throw new Error(`${reference}: Docker Hub didn't say which digest the tag points at.`);
    return hub;
  }
  const { digest, body } = await manifest(ref, ref.tag ?? "latest");
  if (!digest?.startsWith("sha256:")) throw new Error(`${reference}: the registry didn't say which digest the tag points at.`);
  const size = {};
  if (!body.manifests) {
    const config = await blob(ref, body.config.digest);
    const total = (body.layers ?? []).reduce((sum, l) => sum + (l.size ?? 0), 0);
    if (config.os === "linux" && SIZED.includes(config.architecture)) size[config.architecture] = total;
    return { digest, platforms: [`${config.os}/${config.architecture}`], size };
  }
  for (const arch of SIZED) {
    const entry = body.manifests.find((m) => m.platform?.os === "linux" && m.platform?.architecture === arch);
    if (!entry) continue;
    const platform = (await manifest(ref, entry.digest, MANIFEST_TYPES)).body;
    size[arch] = (platform.layers ?? []).reduce((sum, l) => sum + (l.size ?? 0), 0);
  }
  return { digest, platforms: platformsOf(body), size };
}

/** What an image's config says: what a template needs to get right. */
async function inspect(reference, platform = "linux/amd64") {
  const ref = parseReference(reference);
  const top = await manifest(ref, ref.digest ?? ref.tag ?? "latest");
  let body = top.body;
  if (body.manifests) {
    const [os, architecture] = platform.split("/");
    const entry = body.manifests.find((m) => m.platform?.os === os && m.platform?.architecture === architecture) ?? body.manifests[0];
    body = (await manifest(ref, entry.digest, MANIFEST_TYPES)).body;
  }
  const config = (await blob(ref, body.config.digest)).config ?? {};
  const size = (body.layers ?? []).reduce((sum, l) => sum + (l.size ?? 0), 0);
  return {
    reference,
    digest: top.digest,
    platforms: top.body.manifests ? platformsOf(top.body) : null,
    compressedMB: Math.round(size / 1e5) / 10,
    user: config.User || "(root)",
    entrypoint: config.Entrypoint ?? null,
    cmd: config.Cmd ?? null,
    workdir: config.WorkingDir || null,
    exposed: Object.keys(config.ExposedPorts ?? {}),
    volumes: Object.keys(config.Volumes ?? {}),
    env: config.Env ?? [],
    healthcheck: config.Healthcheck ?? null,
    labels: config.Labels ?? {},
  };
}

async function tags(repository) {
  const ref = parseReference(repository);
  if (ref.registry === "docker.io") {
    const url = `https://hub.docker.com/v2/repositories/${ref.repository}/tags?page_size=60&ordering=last_updated`;
    const response = await fetch(url, { signal: AbortSignal.timeout(TIMEOUT_MS) });
    if (!response.ok) throw new Error(`${url}: ${response.status}`);
    return (await response.json()).results.map((t) => `${t.name}  ${t.last_updated?.slice(0, 10) ?? ""}`);
  }
  const response = await get(`https://${ref.host}/v2/${ref.repository}/tags/list`, { scope: `repository:${ref.repository}:pull` });
  return ((await response.json()).tags ?? []).slice(-60);
}

/**
 * A tag's shape and version: each run of digits becomes `#` in the shape, and the runs are the version.
 * `18.7-alpine` is `#.#-alpine` at [18, 7]. A tag with no digits (`latest`, `vnext-latest`) has no version.
 */
export function tagShape(tag) {
  const numbers = [...tag.matchAll(/\d+/g)].map((m) => Number(m[0]));
  return numbers.length ? { shape: tag.replace(/\d+/g, "#"), numbers } : null;
}

/** The newest of `candidates` shaped like `current` and higher than it, or null. */
export function newerTag(current, candidates) {
  const mine = tagShape(current);
  if (!mine) return null;
  const higher = (a, b) => {
    for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return a[i] > b[i];
    return false;
  };
  let best = null;
  for (const tag of candidates) {
    const theirs = tagShape(tag);
    if (theirs?.shape !== mine.shape || !higher(theirs.numbers, (best ? tagShape(best) : mine).numbers)) continue;
    best = tag;
  }
  return best;
}

/** Every tag name a repository lists, newest first on Docker Hub; the most recent few hundred there. */
async function tagNames(repository) {
  const ref = parseReference(repository);
  const names = [];
  if (ref.registry === "docker.io") {
    let url = `https://hub.docker.com/v2/repositories/${ref.repository}/tags?page_size=100&ordering=last_updated`;
    for (let page = 0; url && page < 3; page++) {
      const response = await fetch(url, { signal: AbortSignal.timeout(TIMEOUT_MS) });
      if (!response.ok) throw new Error(`${url}: ${response.status}`);
      const body = await response.json();
      names.push(...body.results.map((t) => t.name));
      url = body.next;
    }
    return names;
  }
  let url = `https://${ref.host}/v2/${ref.repository}/tags/list?n=1000`;
  for (let page = 0; url && page < 10; page++) {
    const response = await get(url, { scope: `repository:${ref.repository}:pull` });
    names.push(...((await response.json()).tags ?? []));
    const next = /<([^>]+)>;\s*rel="next"/.exec(response.headers.get("link") ?? "")?.[1];
    url = next ? new URL(next, url).href : null;
  }
  return names;
}

/** Each template image whose repository has a newer tag of the same shape, and that tag. */
async function outdated() {
  const catalog = JSON.parse(readFileSync(CATALOG, "utf8"));
  const images = new Map();
  for (const t of catalog.templates) {
    const refs = t.image ? [t.image.split("@")[0]] : stackImages(readFileSync(join(STACKS, t.stack), "utf8"));
    for (const r of refs) images.set(r, [...(images.get(r) ?? []), t.id]);
  }
  const found = [];
  for (const [reference, templates] of images) {
    const ref = parseReference(reference);
    if (!ref.tag) continue;
    const newer = newerTag(ref.tag, await tagNames(reference));
    if (!newer) continue;
    const major = tagShape(newer).numbers[0] !== tagShape(ref.tag).numbers[0];
    found.push({ reference, templates, from: ref.tag, to: newer, major });
  }
  return found;
}

/** Moves each outdated image to its newer tag in the catalog and the stacks; pinning comes after. */
function bump(found) {
  const moved = (f) => `${f.reference.slice(0, -f.from.length)}${f.to}`;
  const escape = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const catalog = found.reduce((text, f) => text.replaceAll(`"${f.reference}@`, `"${moved(f)}@`), readFileSync(CATALOG, "utf8"));
  writeFileSync(CATALOG, catalog);
  for (const file of readdirSync(STACKS).filter((f) => /\.ya?ml$/.test(f))) {
    const path = join(STACKS, file);
    const text = readFileSync(path, "utf8");
    const next = found.reduce((t, f) => t.replace(new RegExp(`(image:\\s*["']?)${escape(f.reference)}(?=[@"'\\s#]|$)`, "gm"), `$1${moved(f)}`), text);
    if (next !== text) writeFileSync(path, next);
  }
}

/** The pull request's body: each move, with major versions called out for a closer look. */
export function summary(found) {
  if (!found.length) return "Every template image is on the newest tag of its kind.\n";
  const rows = found.map((f) => `| ${f.templates.join(", ")} | \`${f.reference}\` | \`${f.to}\` | ${f.major ? "New major version: check the template's ports, values and volumes" : ""} |`);
  return ["Newer tags for the templates' images, re-pinned to their digests by `node scripts/templates-refresh.mjs --bump`.", "", "| Template | Was | Now | |", "|---|---|---|---|", ...rows, ""].join("\n");
}

const sameList = (a = [], b = []) => a.length === b.length && a.every((x, i) => x === b[i]);
const sameSize = (a = {}, b = {}) => SIZED.every((arch) => a[arch] === b[arch]);

/** Each architecture's total over `sizes`, for the architectures every one of them has. */
export function addSizes(sizes) {
  const total = {};
  for (const arch of SIZED) if (sizes.length && sizes.every((s) => s[arch])) total[arch] = sizes.reduce((sum, s) => sum + s[arch], 0);
  return total;
}

async function refresh(check) {
  const catalog = JSON.parse(readFileSync(CATALOG, "utf8"));
  const changes = [];
  const resolved = new Map();
  const pin = async (reference) => {
    const unpinned = reference.split("@")[0];
    if (!resolved.has(unpinned)) resolved.set(unpinned, await resolve(unpinned));
    return resolved.get(unpinned);
  };
  for (const t of catalog.templates) {
    let platforms = [];
    let size = {};
    if (t.image) {
      const unpinned = t.image.split("@")[0];
      const r = await pin(t.image);
      const next = `${unpinned}@${r.digest}`;
      if (next !== t.image) changes.push(`${t.id}: ${t.image} -> ${next}`);
      t.image = next;
      platforms = r.platforms;
      size = r.size;
    }
    if (t.stack) {
      const file = join(STACKS, t.stack);
      const text = readFileSync(file, "utf8");
      const images = stackImages(text);
      const digests = new Map();
      const sizes = [];
      let common = null;
      for (const image of images) {
        const r = await pin(image);
        digests.set(image, r.digest);
        sizes.push(r.size);
        common = common ? common.filter((p) => r.platforms.includes(p)) : r.platforms;
      }
      const pinned = pinStack(text, digests);
      if (pinned !== text) {
        changes.push(`${t.id}: pinned ${images.join(", ")} in stacks/${t.stack}`);
        if (!check) writeFileSync(file, pinned);
      }
      platforms = common ?? [];
      size = addSizes(sizes);
    }
    if (!sameList(platforms, t.platforms)) changes.push(`${t.id}: platforms ${JSON.stringify(t.platforms)} -> ${JSON.stringify(platforms)}`);
    if (!sameSize(size, t.size)) changes.push(`${t.id}: size ${JSON.stringify(t.size)} -> ${JSON.stringify(size)}`);
    t.platforms = platforms;
    t.size = size;
    console.log(`${t.id}: ${platforms.join(", ")}`);
  }
  const unused = readdirSync(STACKS).filter((f) => /\.ya?ml$/.test(f) && !catalog.templates.some((t) => t.stack === f));
  if (unused.length) console.warn(`No template uses ${unused.join(", ")}.`);
  if (check) {
    if (changes.length) {
      console.error(`The templates' pins are out of date:\n  ${changes.join("\n  ")}\nRun node scripts/templates-refresh.mjs and commit what it writes.`);
      process.exit(1);
    }
    console.log("Every template image is pinned to its tag's current digest.");
    return;
  }
  writeFileSync(CATALOG, `${JSON.stringify(catalog, null, 2)}\n`);
  console.log(changes.length ? `Updated:\n  ${changes.join("\n  ")}` : "Nothing changed.");
}

async function main(args) {
  const at = (flag) => args[args.indexOf(flag) + 1];
  if (args.includes("--inspect")) {
    const platform = args.includes("--platform") ? at("--platform") : undefined;
    console.log(JSON.stringify(await inspect(at("--inspect"), platform), null, 2));
  } else if (args.includes("--tags")) {
    console.log((await tags(at("--tags"))).join("\n"));
  } else if (args.includes("--outdated") || args.includes("--bump")) {
    const found = await outdated();
    for (const f of found) console.log(`${f.templates.join(", ")}: ${f.reference} -> ${f.to}${f.major ? " (new major version)" : ""}`);
    if (!found.length) console.log("Every template image is on the newest tag of its kind.");
    if (args.includes("--summary")) writeFileSync(at("--summary"), summary(found));
    if (args.includes("--bump") && found.length) {
      bump(found);
      await refresh(false);
    }
  } else {
    await refresh(args.includes("--check"));
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main(process.argv.slice(2)).catch((e) => {
    console.error(e.message ?? e);
    process.exit(1);
  });
}
