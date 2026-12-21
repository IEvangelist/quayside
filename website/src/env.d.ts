declare module "*.md" {
  const doc: { meta: Record<string, string>; headings: { depth: number; id: string; text: string }[]; html: string };
  export default doc;
}

declare module "*/lamps.mjs" {
  export const lampIcons: Record<"yes" | "built" | "unverified" | "no" | "planned", string>;
  export const lampTone: Record<"yes" | "built" | "unverified" | "no" | "planned", "ok" | "info" | "warn" | "danger" | "idle">;
  export const engines: { kind: "wslc" | "docker" | "podman" | "apple"; name: string; short: string; logo: string | null }[];
  export const applePaths: string;
  export function lampSvg(status: string, size?: number): string;
}
