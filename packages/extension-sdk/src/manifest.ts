/**
 * `quayside-extension.json`, as Quayside reads it. Quayside checks every field when it installs an
 * extension and lists every problem it finds; `schema/quayside-extension.schema.json` describes the
 * same rules for editors.
 */

/** What an extension can ask for. `network:fetch:` names the hosts it may reach, comma separated. */
export type Permission =
  | "containers:read"
  | "containers:act"
  | "images:read"
  | "logs:read"
  | "mcp:tools"
  | "palette:commands"
  | "notifications"
  | `network:fetch:${string}`;

/** Every permission but `network:fetch:<hosts>`. */
export const PERMISSIONS = ["containers:read", "containers:act", "images:read", "logs:read", "mcp:tools", "palette:commands", "notifications"] as const;

export interface PageContribution {
  /** Lowercase letters, digits and single hyphens. */
  id: string;
  /** At most 30 characters. It names the page's item in the sidebar. */
  title: string;
  /** An HTML file in the extension's folder; the UI entry when left out. */
  path?: string;
}

export interface TabContribution {
  id: string;
  /** At most 24 characters. */
  title: string;
  /** Which pages show the tab. */
  for: "container" | "image" | "app";
  path?: string;
}

export interface CommandContribution {
  id: string;
  /** At most 60 characters, as the command palette shows it. */
  title: string;
}

export interface ToolContribution {
  /** Lowercase letters, digits and underscores. Agents see it as `ext_<id>_<name>`. */
  name: string;
  /** At most 40 characters. */
  title: string;
  /** At most 500 characters: what it does and what it returns. */
  description: string;
  /** `read` runs at once; Quayside asks the user before `change`, and every time before `destroy`. */
  effect: "read" | "change" | "destroy";
  /** A JSON schema for its arguments, an object. Strict unless it sets `additionalProperties`. */
  input?: Record<string, unknown>;
}

export interface Manifest {
  $schema?: string;
  manifestVersion: 1;
  /** 2 to 30 lowercase letters, digits and single hyphens, starting with a letter. */
  id: string;
  name: string;
  /** Semver: 1.0.0. */
  version: string;
  publisher: string;
  description?: string;
  /** An SVG or PNG file in the extension's folder. */
  icon?: string;
  ui: { entry: string };
  permissions?: Permission[];
  contributes?: {
    pages?: PageContribution[];
    tabs?: TabContribution[];
    commands?: CommandContribution[];
    tools?: ToolContribution[];
  };
  /** A backend Quayside runs with Docker Compose. */
  backend?: { compose: string; socket?: string };
}

/** Returns the manifest as it is, typed, for an extension that writes its manifest from code. */
export function defineManifest(manifest: Manifest): Manifest {
  return manifest;
}
