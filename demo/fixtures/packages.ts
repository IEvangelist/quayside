import type { EngineKind, ImagePackage, OsRelease, PackageChange, PackageComparison, PackageReport, SbomTool } from "../../src/lib/api";
import { findImage, images } from "./images";
import { msAgo } from "./util";

/** Syft, as Quayside downloaded it. */
export const sbomTool: SbomTool = { path: "C:\\Users\\you\\AppData\\Roaming\\dev.quayside.app\\tools\\syft.exe", version: "1.58.0", managed: true };

const ALPINE: OsRelease = { id: "alpine", name: "Alpine Linux", version: "3.22.2", prettyName: "Alpine Linux v3.22", codename: null, homeUrl: "https://alpinelinux.org/" };
const DEBIAN: OsRelease = { id: "debian", name: "Debian GNU/Linux", version: "12", prettyName: "Debian GNU/Linux 12 (bookworm)", codename: "bookworm", homeUrl: "https://www.debian.org/" };

type Spec = [name: string, version: string, license: string];

const ALPINE_BASE: Spec[] = [
  ["alpine-baselayout", "3.7.0-r0", "GPL-2.0-only"],
  ["alpine-baselayout-data", "3.7.0-r0", "GPL-2.0-only"],
  ["alpine-keys", "2.5-r0", "MIT"],
  ["alpine-release", "3.22.2-r0", "MIT"],
  ["apk-tools", "2.14.9-r3", "GPL-2.0-only"],
  ["busybox", "1.37.0-r18", "GPL-2.0-only"],
  ["busybox-binsh", "1.37.0-r18", "GPL-2.0-only"],
  ["ca-certificates-bundle", "20250911-r0", "MPL-2.0 AND MIT"],
  ["libcrypto3", "3.5.4-r0", "Apache-2.0"],
  ["libssl3", "3.5.4-r0", "Apache-2.0"],
  ["musl", "1.2.5-r10", "MIT"],
  ["musl-utils", "1.2.5-r10", "MIT AND BSD-2-Clause AND GPL-2.0-or-later"],
  ["scanelf", "1.3.8-r1", "GPL-2.0-only"],
  ["ssl_client", "1.37.0-r18", "GPL-2.0-only"],
  ["zlib", "1.3.1-r2", "Zlib"],
];

const NODE_APK: Spec[] = [
  ["libgcc", "14.2.0-r6", "GPL-2.0-or-later AND LGPL-2.1-or-later"],
  ["libstdc++", "14.2.0-r6", "GPL-2.0-or-later AND LGPL-2.1-or-later"],
  ["tini", "0.19.0-r3", "MIT"],
];

const API_NPM: Spec[] = [
  ["accepts", "2.0.0", "MIT"],
  ["body-parser", "2.2.0", "MIT"],
  ["bytes", "3.1.2", "MIT"],
  ["content-type", "1.0.5", "MIT"],
  ["cookie", "1.0.2", "MIT"],
  ["cors", "2.8.5", "MIT"],
  ["debug", "4.4.3", "MIT"],
  ["depd", "2.0.0", "MIT"],
  ["dotenv", "17.2.3", "BSD-2-Clause"],
  ["etag", "1.8.1", "MIT"],
  ["express", "5.1.0", "MIT"],
  ["fast-json-stringify", "6.1.1", "MIT"],
  ["finalhandler", "2.1.0", "MIT"],
  ["helmet", "8.1.0", "MIT"],
  ["http-errors", "2.0.0", "MIT"],
  ["ioredis", "5.8.2", "MIT"],
  ["jsonwebtoken", "9.0.2", "MIT"],
  ["lodash.merge", "4.6.2", "MIT"],
  ["mime-types", "3.0.1", "MIT"],
  ["ms", "2.1.3", "MIT"],
  ["on-finished", "2.4.1", "MIT"],
  ["path-to-regexp", "8.3.0", "MIT"],
  ["pg", "8.16.3", "MIT"],
  ["pg-pool", "3.10.1", "MIT"],
  ["pg-protocol", "1.10.3", "MIT"],
  ["pino", "10.1.0", "MIT"],
  ["pino-http", "11.0.0", "MIT"],
  ["pino-std-serializers", "7.0.0", "MIT"],
  ["qs", "6.14.0", "BSD-3-Clause"],
  ["raw-body", "3.0.1", "MIT"],
  ["redis-errors", "1.2.0", "MIT"],
  ["safe-buffer", "5.2.1", "MIT"],
  ["send", "1.2.0", "MIT"],
  ["serve-static", "2.2.0", "MIT"],
  ["sonic-boom", "4.2.0", "MIT"],
  ["statuses", "2.0.2", "MIT"],
  ["type-is", "2.0.1", "MIT"],
  ["uuid", "13.0.0", "MIT"],
  ["vary", "1.1.2", "MIT"],
  ["zod", "4.1.12", "MIT"],
];

const DEBIAN_BASE: Spec[] = [
  ["apt", "2.6.1", "GPL-2.0-only"],
  ["base-files", "12.4+deb12u12", "GPL-2.0-or-later"],
  ["bash", "5.2.15-2+b8", "GPL-3.0-or-later"],
  ["ca-certificates", "20230311+deb12u1", "MPL-2.0"],
  ["coreutils", "9.1-1", "GPL-3.0-or-later"],
  ["dpkg", "1.21.22", "GPL-2.0-or-later"],
  ["libc6", "2.36-9+deb12u13", "LGPL-2.1-or-later"],
  ["libexpat1", "2.5.0-1+deb12u2", "MIT"],
  ["libsqlite3-0", "3.40.1-2+deb12u2", "Public-Domain"],
  ["libssl3", "3.0.17-1~deb12u3", "Apache-2.0"],
  ["libstdc++6", "12.2.0-14+deb12u1", "GPL-3.0-or-later"],
  ["libsystemd0", "252.39-1~deb12u1", "LGPL-2.1-or-later"],
  ["perl-base", "5.36.0-7+deb12u3", "GPL-1.0-or-later OR Artistic-1.0-Perl"],
  ["tzdata", "2025b-0+deb12u2", "Public-Domain"],
  ["zlib1g", "1:1.2.13.dfsg-1", "Zlib"],
];

const ALPINE_DB = "/lib/apk/db/installed";
const DPKG_DB = "/var/lib/dpkg/status";

function report(engine: EngineKind, imageId: string, image: string, os: OsRelease, layers: number, packages: ImagePackage[], ago: number): PackageReport {
  return { image, imageId, engine, syftVersion: "1.58.0", generatedMs: msAgo(ago), os, layers, packages };
}

/** The layer (from 1 at the bottom) whose files include `path`, the last one when several do. */
function layerOf(imageId: string, path: string): number | null {
  const layers = images.find((i) => i.id === imageId)?.layers ?? [];
  let found: number | null = null;
  layers.forEach((l, i) => {
    if (l.files.some((f) => f.path === path)) found = i + 1;
  });
  return found;
}

const pkg = (type: string, [name, version, license]: Spec, path: string | null, layer: number | null, purl: string): ImagePackage => ({
  name,
  version,
  type,
  licenses: license ? [license] : [],
  path,
  layer,
  purl,
});

function shopApi(engine: EngineKind, imageId: string): PackageReport {
  const apkLayer = layerOf(imageId, ALPINE_DB) ?? 1;
  const apk = [...ALPINE_BASE, ...NODE_APK].map((s) => pkg("apk", s, ALPINE_DB, apkLayer, `pkg:apk/alpine/${s[0]}@${s[1]}?arch=x86_64&distro=alpine-3.22.2`));
  const npm = API_NPM.map((s) => {
    const path = `/app/node_modules/${s[0]}/package.json`;
    return pkg("npm", s, path, layerOf(imageId, path), `pkg:npm/${s[0]}@${s[1]}`);
  });
  const runtime = [
    pkg("npm", ["npm", "10.9.4", "Artistic-2.0"], "/usr/local/lib/node_modules/npm/package.json", layerOf(imageId, "/usr/local/lib/node_modules/npm/package.json"), "pkg:npm/npm@10.9.4"),
    pkg("npm", ["corepack", "0.34.0", "MIT"], "/usr/local/lib/node_modules/corepack/package.json", 2, "pkg:npm/corepack@0.34.0"),
    pkg("npm", ["yarn", "1.22.22", "BSD-2-Clause"], "/opt/yarn-v1.22.22/package.json", 3, "pkg:npm/yarn@1.22.22"),
    pkg("binary", ["node", "22.21.1", ""], "/usr/local/bin/node", layerOf(imageId, "/usr/local/bin/node"), "pkg:generic/node@22.21.1"),
  ];
  const layers = images.find((i) => i.id === imageId)?.layers.length ?? 9;
  return report(engine, imageId, "shop-api:latest", ALPINE, layers, [...apk, ...npm, ...runtime], 2 * 60 * 60);
}

/** Packages listed in this session, by image ID; shop-api:latest has been listed already. */
const listed = new Set<string>();

export function packageReport(engine: EngineKind, imageId: string): PackageReport | null {
  const image = findImage(imageId);
  if (!image) return null;
  if (image.reference === "shop-api:latest") return shopApi(engine, image.id);
  if (!listed.has(image.id)) return null;
  // The build before the latest: a few dependencies older, one since replaced.
  if (image.def.seed === "shop-api-prev") {
    const now = shopApi(engine, image.id);
    const older: Record<string, string> = { "body-parser": "2.1.0", cookie: "0.7.2", cors: "2.8.4" };
    const packages = now.packages.filter((p) => p.name !== "accepts").map((p) => (p.type === "npm" && older[p.name] ? { ...p, version: older[p.name], purl: `pkg:npm/${p.name}@${older[p.name]}` } : p));
    packages.push(pkg("npm", ["negotiator", "0.6.3", "MIT"], "/app/node_modules/negotiator/package.json", null, "pkg:npm/negotiator@0.6.3"));
    return { ...now, image: image.id, generatedMs: msAgo(0), packages };
  }
  const debian = !(image.reference ?? "").includes("alpine") && /python|shop-worker|ubuntu/.test(image.reference ?? "");
  const base = debian ? DEBIAN_BASE : ALPINE_BASE;
  const db = debian ? DPKG_DB : ALPINE_DB;
  const packages = base.map((s) => pkg(debian ? "deb" : "apk", s, db, 1, debian ? `pkg:deb/debian/${s[0]}@${s[1]}?distro=debian-12` : `pkg:apk/alpine/${s[0]}@${s[1]}`));
  return report(engine, image.id, image.reference ?? image.id, debian ? DEBIAN : ALPINE, image.layers.length, packages, 0);
}

export function listPackages(engine: EngineKind, imageId: string): PackageReport | null {
  const image = findImage(imageId);
  if (image) listed.add(image.id);
  return packageReport(engine, imageId);
}

/** The same pairing as layers/compare.rs: by type and name, differing when the set of versions does. */
export function comparePackages(engine: EngineKind, a: string | null, b: string | null): PackageComparison {
  const [ra, rb] = [a, b].map((id) => (id ? packageReport(engine, id) : null));
  const info = (r: PackageReport | null) => (r ? { packages: r.packages.length, generatedMs: r.generatedMs, fromRegistry: false } : null);
  if (!ra || !rb) return { lists: [info(ra), info(rb)], diff: null, notes: [null, null] };
  const versions = (r: PackageReport) => {
    const map = new Map<string, Set<string>>();
    for (const p of r.packages) {
      const key = `${p.type}\u0000${p.name}`;
      map.set(key, (map.get(key) ?? new Set()).add(p.version));
    }
    return map;
  };
  const [va, vb] = [versions(ra), versions(rb)];
  const joined = (v: Set<string> | undefined) => (v ? [...v].sort().join(", ") : null);
  const changes: PackageChange[] = [];
  let unchanged = 0;
  for (const key of [...new Set([...va.keys(), ...vb.keys()])].sort()) {
    const [x, y] = [joined(va.get(key)), joined(vb.get(key))];
    if (x === y) unchanged++;
    else {
      const [type, name] = key.split("\u0000");
      changes.push({ type, name, a: x, b: y });
    }
  }
  return { lists: [info(ra), info(rb)], diff: { changes, unchanged }, notes: [null, null] };
}
