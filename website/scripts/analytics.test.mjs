import { describe, expect, it } from "vitest";
import { analyticsTag } from "./analytics.mjs";

describe("analyticsTag", () => {
  it("adds nothing without a measurement ID", () => {
    expect(analyticsTag(undefined)).toBe("");
    expect(analyticsTag("")).toBe("");
  });

  it("rejects an ID that isn't a GA4 measurement ID, so nothing lands in the page unescaped", () => {
    expect(() => analyticsTag('G-1"</script>')).toThrow(/G-XXXXXXXXXX/);
    expect(() => analyticsTag("UA-12345-1")).toThrow();
  });

  it("loads gtag for the ID only when the browser allows tracking", () => {
    const tag = analyticsTag("G-ABC123");
    expect(tag).toContain('gtag("config", "G-ABC123")');
    expect(tag).toContain("gtag/js?id=G-ABC123");
    expect(tag).toMatch(/globalPrivacyControl[^\n]*doNotTrack[^\n]*return;/);
  });
});
