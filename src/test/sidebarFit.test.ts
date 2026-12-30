import { describe, expect, it } from "vitest";
import { overflowPages, type FitSizes } from "../lib/sidebarFit";

// A short window's sidebar: 20px headings 2px above their pages, 28px rows, 8px between groups.
const short: FitSizes = { heading: 20, headingGap: 2, page: 28, groupGap: 8 };
const engine = ["/containers", "/apps", "/images", "/builds", "/volumes", "/networks", "/ports"];
const workflows = ["/explore", "/templates", "/deploy", "/kubernetes", "/sandboxes", "/tests", "/engines", "/security", "/storage"];
const heads = (groups: number) => groups * (short.heading + short.headingGap) + (groups - 1) * short.groupGap;

describe("which sidebar pages move into More", () => {
  it("keeps every page when the room holds them", () => {
    expect(overflowPages([{ pages: engine }, { pages: workflows }], short, heads(2) + 16 * short.page)).toEqual([]);
  });

  it("moves the pages at the end when every group's first pages still fit", () => {
    const room = heads(2) + 13 * short.page + 3;
    expect(overflowPages([{ pages: engine }, { pages: workflows }], short, room)).toEqual(["/engines", "/security", "/storage"]);
  });

  it("keeps each group's heading and first two pages when the first group could fill the room", () => {
    const devices = [...engine, "/devices"];
    const room = heads(3) + 10 * short.page;
    const moved = overflowPages([{ pages: devices }, { pages: workflows }, { pages: ["/ext/hello"] }], short, room);
    // Engine fills what's left after Workflows' two and the extension's one.
    expect(moved).toEqual(["/devices", ...workflows.slice(2)]);
  });

  it("keeps one page each when two each don't fit, then gives up on headings when even that doesn't", () => {
    const groups = [{ pages: engine }, { pages: workflows }];
    expect(overflowPages(groups, short, heads(2) + 3 * short.page)).toEqual([...engine.slice(2), ...workflows.slice(1)]);
    // Too short for both headings: pages fill in order and the second group leaves with its pages.
    expect(overflowPages(groups, short, heads(1) + 2 * short.page)).toEqual([...engine.slice(2), ...workflows]);
  });

  it("counts a folded group's heading, which stays without its pages", () => {
    const room = heads(2) + 7 * short.page;
    expect(overflowPages([{ pages: [] }, { pages: workflows }], short, room)).toEqual(workflows.slice(7));
  });
});
