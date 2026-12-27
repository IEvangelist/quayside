import { describe, expect, it } from "vitest";
import { textWidth } from "../src/diagram.mjs";
import { diagramHtml, diagramMarkdown, diagrams } from "../src/diagrams.mjs";

describe("diagrams", () => {
  it.each(Object.keys(diagrams))("%s renders with a title and description", (id) => {
    const html = diagramHtml(id);
    expect(html).toContain(`<title id="dg-${id}-title">`);
    expect(html).toContain(`aria-labelledby="dg-${id}-title dg-${id}-desc"`);
    expect(html).toContain(`<figure class="diagram" id="diagram-${id}">`);
    expect(html).toContain(`<div class="diagram-actions" data-diagram="${id}"></div>`);
  });

  it.each(Object.entries(diagrams))("%s keeps every node's text inside it and every node inside the drawing", (id, spec) => {
    for (const n of spec.nodes) {
      const lamp = n.lamp ? 20 : 0;
      expect(textWidth(n.title, 13) + lamp, `${id}: ${n.title}`).toBeLessThanOrEqual(n.w - 12);
      for (const s of [n.sub ?? []].flat()) expect(textWidth(s, 11, true), `${id}: ${s}`).toBeLessThanOrEqual(n.w - 12);
      expect(n.x + n.w).toBeLessThanOrEqual(spec.width);
      expect(n.y + n.h).toBeLessThanOrEqual(spec.height);
    }
  });

  it("names the node an edge can't find", () => {
    diagrams.broken = { title: "Broken", alt: "", width: 100, height: 100, nodes: [], edges: [{ from: "a.r", to: "b.l" }] };
    try {
      expect(() => diagramHtml("broken")).toThrow('no node "a"');
    } finally {
      delete diagrams.broken;
    }
    expect(() => diagramHtml("missing")).toThrow("isn't in website/src/diagrams.mjs");
  });

  it("writes Mermaid for the Markdown copy, with groups and labels", () => {
    const md = diagramMarkdown("mcp-call", "One call");
    expect(md).toMatch(/^One call\. An agent calls/);
    expect(md).toContain("```mermaid\nflowchart LR");
    expect(md).toContain('policy -->|"Ask First"| dialog');
    expect(md).toContain('dialog -.->|"Deny"| denied');
    expect(diagramMarkdown("architecture")).toContain('subgraph g1["Quayside"]');
  });
});
