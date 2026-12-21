import fc from "fast-check";
import { describe, expect, it } from "vitest";
import { htmlText } from "./html-text.mjs";

describe("htmlText", () => {
  it("extracts text without attributes, scripts, or generated anchors", () => {
    const html = '<a class="anchor">#</a><em title="1 > 0">Heading</em><script>ignored</script><figure>caption</figure>';
    expect(htmlText(html, { separateTags: true })).toBe("Heading");
  });

  it("preserves arbitrary entity-like text after one decode", () => {
    fc.assert(fc.property(
      fc.array(fc.constantFrom("a", " ", "<", ">", "&", "&lt;", "&#39;", "&amp;"), { maxLength: 40 }),
      (parts) => {
        const text = parts.join("");
        const escaped = text.replace(/[&<>]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;" })[c]);
        expect(htmlText(`<p>${escaped}</p>`)).toBe(text.trim());
      },
    ));
  });
});
