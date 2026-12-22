import compatibilityJson from "./generated/compatibility.json";
import releaseJson from "./generated/release.json";
import shotsJson from "./generated/shots.json";

export type EngineKind = "wslc" | "docker" | "podman" | "apple";
export type SupportStatus = "yes" | "built" | "unverified" | "no" | "planned";

export interface Support {
  word: string;
  label: string;
  note: string;
  status: SupportStatus;
}

export interface CompatRow {
  workflow: string;
  key: string;
  engines: Record<EngineKind, Support>;
  evidence: string;
  workflowText: string;
  evidenceText: string;
}

export interface Asset {
  name: string;
  url: string;
  size: number;
}

export interface Release {
  source: "github" | "fallback";
  version: string;
  tag: string;
  url: string;
  publishedAt: string | null;
  assets: { x64: Asset | null; arm64: Asset | null; x64Msi: Asset | null; arm64Msi: Asset | null; mac?: Asset | null; macIntel?: Asset | null; appImage?: Asset | null; deb?: Asset | null; rpm?: Asset | null; appImageArm?: Asset | null; debArm?: Asset | null; rpmArm?: Asset | null };
  preview: Omit<Release, "source" | "preview"> | null;
}

export interface Shot {
  alt: string;
  light: string;
  dark: string;
  width: number;
  height: number;
}

export const compatibility = compatibilityJson as { intro: string; rows: CompatRow[] };
export const release = releaseJson as Release;
export const shots = shotsJson as Record<string, Shot>;

export const REPO_URL = "https://github.com/IEvangelist/quayside";

export function compatRow(query: string): CompatRow {
  const row = compatibility.rows.find((r) => r.key.toLowerCase().includes(query.toLowerCase()));
  if (!row) throw new Error(`No row in docs/compatibility.md matches "${query}"`);
  return row;
}

export function formatSize(bytes: number) {
  return `${(bytes / 1024 / 1024).toFixed(bytes > 100 * 1024 * 1024 ? 0 : 1)} MB`;
}
