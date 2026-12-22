import { describe, expect, it } from "vitest";
import { isShowRoute } from "../lib/tray";

describe("show_in_quayside routes", () => {
  it("opens the pages agents may show, with encoded items", () => {
    expect(isShowRoute("/containers")).toBe(true);
    expect(isShowRoute("/images/ghcr.io%2Fowner%2Fapp%3A1.0")).toBe(true);
    expect(isShowRoute("/apps/k8s/shop/web")).toBe(true);
  });

  it("refuses anything else", () => {
    for (const route of ["/settings", "/extensions/evil", "containers", "/containers/..", "/containers/../settings", "/containers/a b", "https://example.com", "/containers?x=1"]) {
      expect(isShowRoute(route), route).toBe(false);
    }
  });
});
