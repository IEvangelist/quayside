import { describe, expect, it } from "vitest";
import type { WatchSpec, WatchStatus } from "../lib/api";
import { appOnScreen, filterSections, watchCommand } from "../lib/palette";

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

describe("watching from the palette", () => {
  const rules: WatchSpec = { workloads: [{ name: "web", context: null, rules: [{ action: "sync", path: "C:\\shop\\web", target: "/app", ignore: [], include: [], initialSync: false, exec: null }] }], issues: [] };
  const shop = { name: "shop", file: "C:\\shop\\compose.yaml", running: 2, watch: rules };
  const status = (state: WatchStatus["state"]) => ({ state }) as WatchStatus;

  it("finds the app whose page is open", () => {
    expect(appOnScreen("/apps/shop")).toBe("shop");
    expect(appOnScreen("/apps/my%20app/")).toBe("my app");
    expect(appOnScreen("/apps")).toBeNull();
    expect(appOnScreen("/containers/abc")).toBeNull();
  });

  it("offers Start Watching once the app runs, and Stop Watching while it's watched", () => {
    expect(watchCommand(shop, null)).toEqual({ on: true, label: "Start Watching shop" });
    expect(watchCommand(shop, status("stopped"))).toEqual({ on: true, label: "Start Watching shop" });
    expect(watchCommand(shop, status("waiting"))).toEqual({ on: false, label: "Stop Watching shop" });
    expect(watchCommand({ ...shop, running: 0 }, status("watching"))).toEqual({ on: false, label: "Stop Watching shop" });
  });

  it("offers nothing it couldn't do", () => {
    expect(watchCommand(undefined, null)).toBeNull();
    expect(watchCommand({ ...shop, running: 0 }, null)).toBeNull();
    expect(watchCommand({ ...shop, file: null }, null)).toBeNull();
    expect(watchCommand({ ...shop, watch: { workloads: [], issues: [] } }, status("watching"))).toBeNull();
  });
});
