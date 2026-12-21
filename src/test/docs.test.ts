import { describe, expect, it } from "vitest";
import { DOCS_URL, docsUrl } from "../lib/docs";

// The site also builds these from generated data rather than Markdown (website/src/content.ts).
const docs = new Set([...Object.keys(import.meta.glob("../../website/content/docs/*.md")).map((p) => p.replace(/^.*\/|\.md$/g, "")), "compatibility", "keyboard-shortcuts", "release-notes"]);

describe("docsUrl", () => {
  it("picks the most specific page for a route", () => {
    expect(docsUrl("/containers")).toBe(`${DOCS_URL}containers`);
    expect(docsUrl("/containers/abc123")).toBe(`${DOCS_URL}container-details`);
    expect(docsUrl("/apps/k8s/default/web")).toBe(`${DOCS_URL}kubernetes`);
    expect(docsUrl("/apps/shop")).toBe(`${DOCS_URL}app-details`);
    expect(docsUrl("/move")).toBe(`${DOCS_URL}engines#move-to-another-engine`);
  });

  it("falls back to the introduction", () => {
    expect(docsUrl("/somewhere-new")).toBe(`${DOCS_URL}introduction`);
  });

  it("only links to docs pages that exist", () => {
    for (const path of ["/containers", "/containers/x", "/images", "/images/x", "/apps", "/apps/x", "/apps/k8s/n/x", "/kubernetes", "/extensions", "/extensions/x", "/move", "/deploy", "/ai", "/explore", "/builds", "/volumes", "/networks", "/storage", "/security", "/settings", "/diagnostics", "/compatibility"]) {
      const page = docsUrl(path).slice(DOCS_URL.length).split("#")[0];
      expect(docs.has(page), page).toBe(true);
    }
  });
});
