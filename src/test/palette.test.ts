import { describe, expect, it } from "vitest";
import { filterSections } from "../lib/palette";

const run = () => {};
const sections = [
  { id: "go", title: "Go to", items: [{ id: "a", label: "Go to Containers", icon: null, run }, { id: "b", label: "Go to Images", icon: null, run }] },
  { id: "containers", title: "Containers", items: [{ id: "c", label: "Restart api", icon: null, run }] },
];
const contains = (text: string, sub: string) => text.toLowerCase().includes(sub.toLowerCase());

describe("filterSections", () => {
  it("returns every section for an empty or blank query", () => {
    expect(filterSections(sections, "", contains)).toBe(sections);
    expect(filterSections(sections, "   ", contains)).toBe(sections);
  });

  it("keeps matching commands in order and drops sections with none", () => {
    expect(filterSections(sections, "images", contains)).toEqual([{ ...sections[0], items: [sections[0].items[1]] }]);
    expect(filterSections(sections, " API ", contains).map((s) => s.id)).toEqual(["containers"]);
    expect(filterSections(sections, "nothing", contains)).toEqual([]);
  });
});
