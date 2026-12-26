import { describe, expect, it } from "vitest";
import { isLinkRoute } from "../lib/links";

describe("quayside://open link routes", () => {
  it("opens top-level pages with a tab, section or registry", () => {
    expect(isLinkRoute("/extensions?tab=marketplace")).toBe(true);
    expect(isLinkRoute("/settings?section=docker-api")).toBe(true);
    expect(isLinkRoute("/containers")).toBe(true);
  });

  it("refuses anything else", () => {
    for (const route of ["/nowhere", "/containers/abc", "/settings?run=1", "/settings?section=A", "/settings?section=", "/settings?tab=a&tab=b", "/settings#x", "settings", "//evil.example"]) {
      expect(isLinkRoute(route), route).toBe(false);
    }
  });
});
