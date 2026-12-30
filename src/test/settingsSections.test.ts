import { describe, expect, it } from "vitest";
import { GROUP_IDS } from "../settings/groups";
import { sectionModules } from "../settings/registry";

describe("settings sections", () => {
  it("keeps every section's id and place unique", () => {
    const ids = sectionModules.map((m) => m.id);
    const orders = sectionModules.map((m) => m.order);
    expect(new Set(ids).size).toBe(ids.length);
    expect(new Set(orders).size).toBe(orders.length);
  });

  it("lists each group's sections together, About first", () => {
    const groups = sectionModules.map((m) => m.group);
    expect(groups[0]).toBe("about");
    // A group's sections sit side by side: once the list leaves a group it never comes back.
    expect(groups.filter((g, i) => g !== groups[i - 1])).toEqual([...new Set(groups)]);
    expect(new Set(groups)).toEqual(new Set(GROUP_IDS));
  });
});
