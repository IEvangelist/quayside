declare module "*.md" {
  const doc: { meta: Record<string, string>; headings: { depth: number; id: string; text: string }[]; html: string };
  export default doc;
}

declare module "*/lamps.mjs" {
  export const lampIcons: Record<"yes" | "built" | "unverified" | "no" | "planned", string>;
  export const lampTone: Record<"yes" | "built" | "unverified" | "no" | "planned", "ok" | "info" | "warn" | "danger" | "idle">;
  export const engines: { kind: "wslc" | "docker" | "podman" | "apple"; name: string; short: string; logo: string | null }[];
  export const matrixEngines: { kind: "wslc" | "docker" | "podman" | "apple" | "windows"; name: string; short: string; logo: string | null }[];
  export function lampSvg(status: string, size?: number): string;
}

declare module "*/diagrams.mjs" {
  export const diagrams: Record<string, { title: string; alt: string }>;
  export function diagramHtml(id: string, caption?: string): string;
  export function diagramInline(id: string): string;
  export function diagramMarkdown(id: string, caption?: string): string;
}

declare module "*/release-summary.mjs" {
  import type { Release } from "./data";
  export const REPO: string;
  export function summarize(r: unknown): Omit<Release, "source" | "preview">;
  export function isNewer(a: string, b: string): boolean;
}
