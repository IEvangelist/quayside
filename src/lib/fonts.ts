/** The fonts for the interface, code and reading. What Settings offers, and which are installed, is in fontChoices.ts. */

export type FontRole = "ui" | "mono" | "prose";

export interface FontChoice {
  /** The family name, or "" for Quayside's default stack. */
  family: string;
  label: string;
}

/** The CSS stack for a chosen family, falling back to the role's generic family. */
export function fontStack(role: FontRole, family: string) {
  const generic = role === "mono" ? "ui-monospace, monospace" : role === "prose" && /georgia|charter|cambria|serif|merriweather|literata|palatino|iowan/i.test(family) ? "serif" : "system-ui, sans-serif";
  return `"${family.replace(/"/g, "")}", ${generic}`;
}
