import { describe, expect, it } from "vitest";
import type { CatalogEntry } from "../lib/extensions";
import { orderCatalog } from "../lib/marketplacePulls";

const entry = (title: string, rounded: [string, number] | null, pulls: number | null = null): CatalogEntry => ({
  image: `vendor/${title.toLowerCase()}`,
  title,
  publisher: "",
  description: "",
  logo: null,
  pulls,
  roundedPulls: rounded && { text: rounded[0], about: rounded[1] },
  reviewed: false,
  categories: [],
});

describe("the Marketplace's order", () => {
  it("ranks exact counts above the catalog's rounded ties, and extensions without a count last", () => {
    const list = [entry("beta", ["100K+", 100_000]), entry("Alpha", ["100K+", 100_000]), entry("Gamma", ["7.4K", 7_400]), entry("Delta", null), entry("Epsilon", ["10K+", 10_000], 2_482_628)];
    const exact = (e: CatalogEntry) => e.pulls;
    expect(orderCatalog(list, "pulls", exact).map((e) => e.title)).toEqual(["Epsilon", "Alpha", "beta", "Gamma", "Delta"]);
    expect(orderCatalog(list, "name", exact).map((e) => e.title)).toEqual(["Alpha", "beta", "Delta", "Epsilon", "Gamma"]);
  });
});
