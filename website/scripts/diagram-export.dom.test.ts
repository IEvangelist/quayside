// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { diagramInline } from "../src/diagrams.mjs";
import { standaloneSvg } from "../src/diagram-export";

afterEach(() => vi.restoreAllMocks());

describe("diagram export", () => {
  it("writes a standalone SVG with the page's colors and a background", () => {
    document.body.innerHTML = diagramInline("update-flow");
    const svg = document.querySelector<SVGSVGElement>("svg.dg")!;
    const real = window.getComputedStyle;
    // jsdom doesn't cascade SVG paint, so stand in for site.css on the arrows.
    vi.spyOn(window, "getComputedStyle").mockImplementation((el) => {
      const style = real(el);
      if (!(el as Element).classList?.contains("dg-line")) return style;
      return { getPropertyValue: (p: string) => ({ stroke: "rgb(1, 2, 3)", "stroke-width": "1.25px", fill: "none" })[p] ?? "" } as CSSStyleDeclaration;
    });

    const out = standaloneSvg(svg, "rgb(9, 9, 9)");
    const doc = new DOMParser().parseFromString(out, "image/svg+xml");
    const root = doc.documentElement;

    expect(doc.querySelector("parsererror")).toBeNull();
    expect(root.namespaceURI).toBe("http://www.w3.org/2000/svg");
    expect(out).toContain('<svg xmlns="http://www.w3.org/2000/svg"');
    const [x, y, w] = root.getAttribute("viewBox")!.split(" ").map(Number);
    expect([x, y]).toEqual([-16, -16]);
    expect(w).toBe(Number(svg.getAttribute("width")) + 32);
    expect(root.querySelector("title")?.textContent).toBe(svg.querySelector("title")?.textContent);
    expect(root.querySelector(":scope > rect")?.getAttribute("fill")).toBe("rgb(9, 9, 9)");
    expect(root.querySelector("path")?.getAttribute("style")).toContain("stroke:rgb(1, 2, 3)");
    expect(out).not.toMatch(/ (class|id|aria-labelledby)="/);
    expect(svg.getAttribute("class")).toBe("dg");
  });
});
