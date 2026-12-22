import { describe, expect, it } from "vitest";
import { htmlText } from "./html-text.mjs";

describe("htmlText", () => {
  it("extracts text without attributes, scripts, or generated anchors", () => {
    const html = '<a class="anchor">#</a><em title="1 > 0">Heading</em><script>ignored</script><figure>caption</figure>';
    expect(htmlText(html, { separateTags: true })).toBe("Heading");
  });

  it("decodes entities once and leaves escaped markup as text", () => {
    expect(htmlText("<p>&amp;lt;node&amp;gt; &lt;em&gt; &amp;#39; &#39;</p>"))
      .toBe("&lt;node&gt; <em> &#39; '");
  });
});
