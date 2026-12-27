import { describe, expect, it } from "vitest";
import { sectionModules } from "../settings/registry";

describe("settings sections", () => {
  it("keeps every section's id and place unique", () => {
    const ids = sectionModules.map((m) => m.id);
    const orders = sectionModules.map((m) => m.order);
    expect(new Set(ids).size).toBe(ids.length);
    expect(new Set(orders).size).toBe(orders.length);
  });

  it("lists the sections in the order the page has always shown them", () => {
    const ids = sectionModules.map((m) => m.id);
    const known = ["about", "registries", "updates", "appearance", "engines", "resources", "docker-api", "kubernetes", "startup", "notifications", "logs", "ai", "keyboard", "backup"];
    // New sections may sit anywhere; the ones that existed keep their relative order.
    expect(ids.filter((id) => known.includes(id))).toEqual(known);
  });
});
