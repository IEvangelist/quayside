import type { DockerfileCheck } from "./craft";

/**
 * What the workbench's Optimize and Security tabs show before their panels load: the counts on the
 * tabs and the fixes Review Fixes… makes. `DockerfileInsights.tsx` re-exports both; the panels load
 * with their tab, so the editor opens without them.
 */

/** The counts the tabs show. */
export function insightCounts(check: Pick<DockerfileCheck, "findings">): { optimize: number; security: number } {
  let optimize = 0;
  let security = 0;
  for (const f of check.findings) {
    if (f.category === "security") security++;
    else if (f.category === "cache" || f.category === "size") optimize++;
  }
  return { optimize, security };
}

/** The fixes Review Fixes… on each tab makes: Optimize's cache and size findings, and Security's. */
export function insightFixes(check: Pick<DockerfileCheck, "findings">): { optimize: string[]; security: string[] } {
  const fixable = check.findings.filter((f) => f.fixable);
  return {
    optimize: fixable.filter((f) => f.category === "cache" || f.category === "size").map((f) => f.id),
    security: fixable.filter((f) => f.category === "security").map((f) => f.id),
  };
}
