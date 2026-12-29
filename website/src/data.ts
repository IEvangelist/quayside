import compatibilityJson from "./generated/compatibility.json";
import releaseJson from "./generated/release.json";
import shotsJson from "./generated/shots.json";

export type EngineKind = "wslc" | "docker" | "podman" | "apple";
/** The compatibility matrix's columns: the engines above, and Windows containers beside them. */
export type MatrixEngine = EngineKind | "windows";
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
  engines: Record<MatrixEngine, Support>;
  evidence: string;
  workflowText: string;
  evidenceText: string;
  /** The evidence as the drawer lays it out: per-engine commands or notes, then shared notes. */
  blocks: EvidenceBlock[];
  /** Live tests in src-tauri/src/live.rs the evidence names. */
  tests: LiveTest[];
  /** The row's line in docs/compatibility.md. */
  line: number;
}

export interface EvidenceBlock {
  /** The engine it's about, or null for what applies to every engine. */
  engine: MatrixEngine | null;
  commands: string[];
  /** Inline HTML; empty when the block is commands. */
  note: string;
}

export interface LiveTest {
  name: string;
  /** The line its function starts on. */
  line: number;
  /** Its /// summary, as inline HTML; empty when it has none. */
  summary: string;
  engines: MatrixEngine[];
  /** Runs it on every engine it covers, from src-tauri. */
  command: string;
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
  assets: { x64: Asset | null; arm64: Asset | null; x64Msi: Asset | null; arm64Msi: Asset | null; mac?: Asset | null; macIntel?: Asset | null; appImage?: Asset | null; deb?: Asset | null; rpm?: Asset | null; appImageArm?: Asset | null; debArm?: Asset | null; rpmArm?: Asset | null; flatpak?: Asset | null; flatpakArm?: Asset | null };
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
