import { describe, expect, it } from "vitest";
import { changelogSection, compareVersions, footer, previousVersion, pullRequests } from "./release-notes.mjs";

describe("release notes", () => {
  it("reads one changelog section", () => {
    const md = "# Changelog\n\n## [Unreleased]\n\n- next\n\n## [0.2.0] - 2026-12-20\n\nLead.\n\n### Theme\n\n- item\n\n## [0.1.0] - 2026-12-18\n\n- first\n";
    expect(changelogSection(md, "0.2.0")).toBe("Lead.\n\n### Theme\n\n- item");
    expect(changelogSection(md, "0.1.0")).toBe("- first");
    expect(changelogSection(md, "0.3.0")).toBeNull();
  });

  it("orders prereleases before their release", () => {
    const sorted = ["0.3.0", "0.3.0-preview.10", "0.2.1", "0.3.0-preview.2", "0.10.0"].sort(compareVersions);
    expect(sorted).toEqual(["0.2.1", "0.3.0-preview.2", "0.3.0-preview.10", "0.3.0", "0.10.0"]);
  });

  it("compares a Stable release with the previous Stable one and a preview with anything older", () => {
    const tags = ["0.1.0", "0.2.0", "0.2.1", "0.3.0-preview.1", "0.3.0"];
    expect(previousVersion(tags, "0.3.0")).toBe("0.2.1");
    expect(previousVersion(tags, "0.3.0-preview.2")).toBe("0.3.0-preview.1");
    expect(previousVersion(tags, "0.1.0")).toBeNull();
  });

  it("finds pull requests in squash and merge subjects", () => {
    expect(pullRequests(["Bump zstd (#25)", "Fix a thing", "Merge pull request #3 from x/y", "Bump zstd again (#25)"])).toEqual([
      { number: 25, title: "Bump zstd" },
      { number: 3, title: "Merge pull request #3 from x/y" },
    ]);
  });

  it("writes the compare link, contributors and pull requests", () => {
    expect(footer({ version: "0.3.0", previous: "0.2.1", contributors: ["IEvangelist"], pulls: [{ number: 25, title: "Bump zstd" }] })).toBe(
      [
        "---",
        "",
        "- Compare: [v0.2.1...v0.3.0](https://github.com/IEvangelist/quayside/compare/v0.2.1...v0.3.0)",
        "- Contributors: [@IEvangelist](https://github.com/IEvangelist)",
        "- Pull requests: [#25](https://github.com/IEvangelist/quayside/pull/25) Bump zstd",
      ].join("\n"),
    );
    expect(footer({ version: "0.1.0", previous: null })).toBe("");
  });

  it("names first-time contributors after the full list", () => {
    const tail = footer({ version: "0.7.0", previous: "0.6.1", contributors: ["IEvangelist", "newcomer"], firstTimers: ["newcomer", "dependabot"] });
    expect(tail.split("\n").slice(-2)).toEqual([
      "- Contributors: [@IEvangelist](https://github.com/IEvangelist), [@newcomer](https://github.com/newcomer)",
      "- First contributions: [@newcomer](https://github.com/newcomer)",
    ]);
  });
});
