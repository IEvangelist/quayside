import type { ImagePackage } from "./api";
import { t } from "./i18n";

/** How each of Syft's package types reads in Quayside; OS packages come first, binaries last. */
const TYPES: Record<string, { label: string; os?: boolean }> = {
  // i18n-ignore-start: distribution, package manager and language names
  apk: { get label() { return t("packages.typeLabel.osPackages", "{{distro}} packages ({{tool}})", { distro: "Alpine", tool: "apk" }); }, os: true },
  deb: { get label() { return t("packages.typeLabel.osPackages", "{{distro}} packages ({{tool}})", { distro: "Debian", tool: "dpkg" }); }, os: true },
  rpm: { get label() { return t("packages.typeLabel.packages", "{{name}} packages", { name: "RPM" }); }, os: true },
  alpm: { get label() { return t("packages.typeLabel.osPackages", "{{distro}} packages ({{tool}})", { distro: "Arch", tool: "pacman" }); }, os: true },
  portage: { get label() { return t("packages.typeLabel.packages", "{{name}} packages", { name: "Gentoo" }); }, os: true },
  "linux-kernel": { get label() { return t("packages.typeLabel.linuxKernel", "Linux kernel"); }, os: true },
  "linux-kernel-module": { get label() { return t("packages.typeLabel.kernelModules", "Kernel modules"); }, os: true },
  npm: { label: "npm" },
  python: { label: "Python (pip)" },
  dotnet: { label: "NuGet (.NET)" },
  "go-module": { get label() { return t("packages.typeLabel.modules", "{{name}} modules", { name: "Go" }); } },
  "rust-crate": { label: "Cargo (Rust)" },
  "java-archive": { label: "Maven (Java)" },
  "jenkins-plugin": { get label() { return t("packages.typeLabel.plugins", "{{name}} plugins", { name: "Jenkins" }); } },
  gem: { label: "RubyGems" },
  "php-composer": { label: "Composer (PHP)" },
  "php-pecl": { label: "PECL (PHP)" },
  "dart-pub": { label: "Pub (Dart)" },
  hex: { label: "Hex (Elixir)" },
  "erlang-otp": { label: "Erlang/OTP" },
  conan: { label: "Conan (C/C++)" },
  cocoapods: { label: "CocoaPods" },
  "swift-package-manager": { get label() { return t("packages.typeLabel.packages", "{{name}} packages", { name: "Swift" }); } },
  "lua-rocks": { label: "LuaRocks" },
  "R-package": { get label() { return t("packages.typeLabel.packages", "{{name}} packages", { name: "R" }); } },
  "github-action": { label: "GitHub Actions" },
  "github-action-workflow": { get label() { return t("packages.typeLabel.githubWorkflows", "GitHub workflows"); } },
  // i18n-ignore-end
  binary: { get label() { return t("packages.typeLabel.binaries", "Binaries"); } },
};

export const packageType = (type: string) => ({ label: TYPES[type]?.label ?? type, os: !!TYPES[type]?.os });

/** OS packages first, then language packages by name, then binaries and anything unknown. */
function rank(type: string) {
  if (TYPES[type]?.os) return 0;
  if (type === "binary" || !TYPES[type]) return 2;
  return 1;
}

export function compareTypes(a: string, b: string) {
  return rank(a) - rank(b) || packageType(a).label.localeCompare(packageType(b).label);
}

/** Each type present and how many packages it has, in display order. */
export function countTypes(packages: ImagePackage[]): { type: string; count: number }[] {
  const counts = new Map<string, number>();
  for (const p of packages) counts.set(p.type, (counts.get(p.type) ?? 0) + 1);
  return [...counts].map(([type, count]) => ({ type, count })).sort((a, b) => compareTypes(a.type, b.type));
}

export type PackageRow = { kind: "group"; type: string; count: number } | { kind: "package"; pkg: ImagePackage };

/** The rows a package list shows: a heading per type, then its packages by name, after the filter. */
export function packageRows(packages: ImagePackage[], query: string, only: string | null): PackageRow[] {
  const q = query.trim().toLowerCase();
  const shown = packages.filter(
    (p) => (!only || p.type === only) && (!q || `${p.name} ${p.version} ${p.licenses.join(" ")} ${p.path ?? ""}`.toLowerCase().includes(q)),
  );
  const groups = new Map<string, ImagePackage[]>();
  for (const p of shown) {
    const list = groups.get(p.type);
    if (list) list.push(p);
    else groups.set(p.type, [p]);
  }
  const rows: PackageRow[] = [];
  for (const type of [...groups.keys()].sort(compareTypes)) {
    const list = groups.get(type)!.sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }) || a.version.localeCompare(b.version));
    rows.push({ kind: "group", type, count: list.length });
    for (const pkg of list) rows.push({ kind: "package", pkg });
  }
  return rows;
}
