import { beforeEach, describe, expect, it, vi } from "vitest";
import type { WatchSpec, WatchStatus } from "../lib/api";
import { appOnScreen, arrange, commandMatches, filterSections, firstOf, readRecent, RECENT_KEY, RECENT_SHOWN, recentCommands, rememberRecent, watchCommand, words } from "../lib/palette";
import recentSaved from "./fixtures/v0.13.1/palette-recent.json";

const run = () => {};
const sections = [
  { id: "go", title: "Go to", items: [{ id: "a", label: "Go to Containers", icon: null, run }, { id: "b", label: "Go to Images", icon: null, run }] },
  { id: "containers", title: "Containers", items: [{ id: "c", label: "Restart api", icon: null, run }] },
];
const contains = (text: string, sub: string) => text.toLowerCase().includes(sub.toLowerCase());

const store = new Map<string, string>();
vi.stubGlobal("localStorage", { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v), removeItem: (k: string) => void store.delete(k), clear: () => store.clear() });
beforeEach(() => store.clear());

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

  it("finds a command by its keywords as well as its name", () => {
    const prune = { label: "Remove Unused Images…", keywords: words("clean, clean up, delete", "prune", "rmi") };
    expect(commandMatches(prune, "prune", contains)).toBe(true);
    expect(commandMatches(prune, "clean up", contains)).toBe(true);
    expect(commandMatches(prune, "unused", contains)).toBe(true);
    expect(commandMatches(prune, "restart", contains)).toBe(false);
    const filtered = filterSections([{ id: "actions", title: "Actions", items: [{ ...prune, id: "p", icon: null, run }, { id: "q", label: "Pull an Image…", icon: null, run }] }], "prun", contains);
    expect(filtered[0].items.map((c) => c.id)).toEqual(["p"]);
  });

  it("matches a keyword from the start of one of its words, so run doesn't find prune", () => {
    const prune = { label: "Remove Unused Images…", keywords: ["prune", "free up space"] };
    const run = { label: "Run a Container…", keywords: ["docker run"] };
    const open = { label: "Open shop-web-1", keywords: ["nginx:1.29-alpine"] };
    expect(commandMatches(prune, "run", contains)).toBe(false);
    expect(commandMatches(run, "run", contains)).toBe(true);
    expect(commandMatches(run, "docker r", contains)).toBe(true);
    expect(commandMatches(prune, "space", contains)).toBe(true);
    expect(commandMatches(prune, "up space", contains)).toBe(true);
    expect(commandMatches(prune, "pace", contains)).toBe(false);
    expect(commandMatches(open, "nginx", contains)).toBe(true);
    expect(commandMatches(open, "alpine", contains)).toBe(true);
    expect(commandMatches(open, "lpine", contains)).toBe(false);
  });
});

describe("keywords", () => {
  it("splits a translation's list on its own commas, and adds the CLI's words as they are", () => {
    expect(words("clean, clean up , delete", "prune")).toEqual(["clean", "clean up", "delete", "prune"]);
    expect(words("掃除、削除，空き容量")).toEqual(["掃除", "削除", "空き容量"]);
    expect(words("", "docker run")).toEqual(["docker run"]);
  });
});

describe("the palette's order", () => {
  const ids = (list: { id: string }[]) => list.map((s) => s.id);
  const all = ["go", "actions", "labs", "templates", "containers", "images", "apps", "extensions", "explain", "container-ops", "recent"].map((id) => ({ id, title: id, items: [{ label: id }] }));

  it("leads with what's on the page and recent commands, then containers, images and apps, then commands, and no Labs switches or templates", () => {
    expect(ids(arrange(all, false))).toEqual(["container-ops", "explain", "recent", "containers", "images", "apps", "actions", "go", "extensions"]);
  });

  it("puts commands first once something is typed, and lets Labs switches and templates join", () => {
    expect(ids(arrange(all.filter((s) => s.id !== "recent" && s.id !== "container-ops"), true))).toEqual(["explain", "go", "actions", "extensions", "containers", "images", "apps", "labs", "templates"]);
  });

  it("keeps a section it doesn't know, at the end", () => {
    expect(ids(arrange([{ id: "new", title: "", items: [] }, ...all.slice(0, 2)], false))).toEqual(["actions", "go", "new"]);
  });

  it("shows the first few of a long section", () => {
    const long = { id: "containers", title: "Containers", items: Array.from({ length: 20 }, (_, i) => ({ label: `c${i}` })) };
    expect(firstOf(long, 8).items.map((c) => c.label)).toEqual(["c0", "c1", "c2", "c3", "c4", "c5", "c6", "c7"]);
    expect(firstOf(sections[0], 8)).toBe(sections[0]);
  });
});

describe("recent commands", () => {
  it("reads what 0.13.1 kept, and leads with what ran last", () => {
    store.set(RECENT_KEY, JSON.stringify(recentSaved));
    expect(readRecent()).toEqual(recentSaved);
    rememberRecent("cleanup-images");
    expect(readRecent()).toEqual(["cleanup-images", ...recentSaved.filter((id) => id !== "cleanup-images")]);
  });

  it("doesn't keep what means something else next time: AI's numbered assists, Ask Quayside and Find on Every Engine", () => {
    for (const id of ["explain-0", "ask-quayside", "find-on-engines", "recent-go-images"]) rememberRecent(id);
    expect(readRecent()).toEqual([]);
    store.set(RECENT_KEY, JSON.stringify(["explain-2", 7, "go-images", null]));
    expect(readRecent()).toEqual(["go-images"]);
  });

  it("forgets the oldest past a dozen, and ignores what isn't a list", () => {
    for (let i = 0; i < 15; i++) rememberRecent(`go-${i}`);
    expect(readRecent()).toHaveLength(12);
    expect(readRecent()[0]).toBe("go-14");
    store.set(RECENT_KEY, JSON.stringify({ "go-images": true }));
    expect(readRecent()).toEqual([]);
  });

  it("lists the ones still offered, newest first, under ids of their own that name the command", () => {
    const listed = recentCommands(["gone", "b", "c", "a"], sections);
    expect(listed.map((c) => [c.id, c.source, c.label])).toEqual([
      ["recent-b", "b", "Go to Images"],
      ["recent-c", "c", "Restart api"],
      ["recent-a", "a", "Go to Containers"],
    ]);
    const many = { id: "go", title: "Go to", items: Array.from({ length: 9 }, (_, i) => ({ id: `g${i}`, label: `Go ${i}`, icon: null, run })) };
    expect(recentCommands(many.items.map((c) => c.id), [many])).toHaveLength(RECENT_SHOWN);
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
