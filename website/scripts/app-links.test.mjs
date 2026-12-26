import { Marked } from "marked";
import { describe, expect, it } from "vitest";
import { isLinkRoute } from "../../src/lib/links";
import { APP_LINKS, linkAppChains } from "../src/app-links.mjs";

const render = (md) => linkAppChains(new Marked({ gfm: true }).parse(md));

describe("app links in the docs", () => {
  it("links a listed chain to the page it names", () => {
    const html = render("Open **Extensions** > **Marketplace** to browse.");
    expect(html).toContain('<a class="app-link" href="quayside://open/extensions?tab=marketplace" aria-label="Extensions &gt; Marketplace, opens in Quayside"');
    expect(html).toContain("<strong>Extensions</strong> &gt; <strong>Marketplace</strong></a> to browse.");
  });

  it("matches the whole chain, so longer or unlisted ones stay plain", () => {
    expect(render("Windows **Settings** > **Apps** > **Installed apps**")).not.toContain("app-link");
    expect(render("**Settings** > **Engines** > **Move…**")).toContain('href="quayside://open/move"');
  });

  it("leaves chains in headings, links and code alone", () => {
    expect(render("## **Settings** > **Engines**")).not.toContain("app-link");
    expect(render("[**Settings** > **Engines**](/docs/engines)")).not.toContain("app-link");
    expect(render("`**Settings** > **Engines**`")).not.toContain("app-link");
  });

  it("only uses routes the app opens", () => {
    for (const route of Object.values(APP_LINKS)) expect(isLinkRoute(route), route).toBe(true);
  });
});
