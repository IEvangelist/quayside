import { describe, expect, it } from "vitest";
import { t } from "../lib/i18n";
import { pageTitle, windowTitle } from "../lib/pageTitles";
import app from "../App.tsx?raw";

/** Every route `src/App.tsx` renders, with its parameters filled in, the way a link reaches it. */
const routes = [...app.matchAll(/<Route path="([^"]+)"/g)]
  .map((m) => m[1])
  .filter((path) => path !== "/" && path !== "*")
  .map((path) => path.replace(/:\w+\??/g, "shop"));

describe("window titles (WCAG 2.4.2)", () => {
  it("finds the routes", () => {
    expect(routes.length).toBeGreaterThan(40);
  });

  it.each(routes)("titles %s", (path) => {
    expect(pageTitle(path, t), `${path} has no title in src/lib/pageTitles.ts`).toBeTruthy();
    expect(windowTitle(path, null, t)).not.toBe("Quayside");
  });

  it("puts a detail page's object first", () => {
    expect(windowTitle("/containers/3f2a9c", "shop-api-1", t)).toBe("shop-api-1 · Container · Quayside");
    expect(windowTitle("/apps/k8s/shop/payments", "payments", t)).toBe("payments · Kubernetes App · Quayside");
    expect(windowTitle("/builds/bake", "shop", t)).toBe("shop · Bake · Quayside");
  });

  it("names no object on a list page, even while a detail page is leaving", () => {
    expect(windowTitle("/containers", "shop-api-1", t)).toBe("Containers · Quayside");
    expect(windowTitle("/images/compare", null, t)).toBe("Compare Images · Quayside");
  });
});
