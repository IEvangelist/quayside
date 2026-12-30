import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { mergeNotes, parseFragment, readFragments, releaseChangelog, releasedEdits, sectionText, sha256, splitChangelog } from "./changelog.mjs";

const fragment = (section, body, file = "changes/x.md") => ({ file, section, body });

describe("fragments", () => {
  it("reads the section from the front matter and the notes after it, in either line ending", () => {
    const text = "---\nsection: Other fixes\n---\n\n- Logs keep their place ([#7](https://github.com/IEvangelist/quayside/issues/7)).\n";
    const expected = { file: "changes/logs.md", section: "Other fixes", body: "- Logs keep their place ([#7](https://github.com/IEvangelist/quayside/issues/7))." };
    expect(parseFragment(text, "changes/logs.md")).toEqual(expected);
    expect(parseFragment(text.replace(/\n/g, "\r\n"), "changes/logs.md")).toEqual(expected);
    expect(parseFragment('---\nsection: "Kubernetes apps"\n---\nA theme opens with a sentence.\n', "a.md").section).toBe("Kubernetes apps");
  });

  it("names the file and the problem when a fragment can't be merged", () => {
    expect(() => parseFragment("- No front matter\n", "changes/a.md")).toThrow(/^changes\/a\.md: starts with front matter/);
    expect(() => parseFragment("---\nsection: Other fixes\n- never closed\n", "a.md")).toThrow(/no --- line closing/);
    expect(() => parseFragment("---\nsectoin: Other fixes\n---\n- x\n", "a.md")).toThrow(/front matter has sectoin; section is the only key/);
    expect(() => parseFragment("---\n---\n- x\n", "a.md")).toThrow(/names no section/);
    expect(() => parseFragment("---\nsection: ### Other fixes\n---\n- x\n", "a.md")).toThrow(/without the ###: section: Other fixes/);
    expect(() => parseFragment("---\nsection: Unreleased\n---\n- x\n", "a.md")).toThrow(/inside the release/);
    expect(() => parseFragment("---\nsection: Other fixes\n---\n\n", "a.md")).toThrow(/has no notes/);
    expect(() => parseFragment("---\nsection: Other fixes\n---\n### Other fixes\n\n- x\n", "a.md")).toThrow(/has the heading "### Other fixes"/);
  });

  it("reads every fragment in a folder by file name, leaving out its README", () => {
    const dir = mkdtempSync(join(tmpdir(), "quayside-changes-"));
    try {
      writeFileSync(join(dir, "README.md"), "# Changelog fragments\n");
      writeFileSync(join(dir, "zeta.md"), "---\nsection: Other fixes\n---\n- Last\n");
      writeFileSync(join(dir, "alpha.md"), "---\nsection: Other changes\n---\n- First\n");
      writeFileSync(join(dir, "notes.txt"), "not a fragment");
      expect(readFragments(dir).map((f) => f.file)).toEqual(["changes/alpha.md", "changes/zeta.md"]);
      expect(readFragments(join(dir, "missing"))).toEqual([]);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("are all well formed in changes/", () => {
    expect(() => readFragments()).not.toThrow();
  });
});

describe("merging the next release's notes", () => {
  it("adds each fragment under its section after the Unreleased notes, with themes before Other changes and Other fixes", () => {
    const unreleased = ["Lead sentence.", "", "### Other fixes", "", "- A fix from Unreleased.", "", "### Kubernetes", "", "- A cluster bullet."].join("\n");
    const notes = mergeNotes(unreleased, [
      fragment("other fixes", "- A fix from a fragment.", "changes/b.md"),
      fragment("Other changes", "- A change.", "changes/c.md"),
      fragment("Logs", "Logs follow faster.\n\n- A logs bullet.", "changes/a.md"),
      fragment("Kubernetes", "- Another cluster bullet.", "changes/d.md"),
    ]);
    expect(notes).toBe(
      [
        "Lead sentence.",
        "",
        "### Kubernetes",
        "",
        "- A cluster bullet.",
        "- Another cluster bullet.",
        "",
        "### Logs",
        "",
        "Logs follow faster.",
        "",
        "- A logs bullet.",
        "",
        "### Other changes",
        "",
        "- A change.",
        "",
        "### Other fixes",
        "",
        "- A fix from Unreleased.",
        "- A fix from a fragment.",
      ].join("\n"),
    );
  });

  it("starts a paragraph when notes that follow a list aren't one", () => {
    expect(mergeNotes("", [fragment("Logs", "- One.", "changes/a.md"), fragment("Logs", "A sentence.", "changes/b.md")])).toBe("### Logs\n\n- One.\n\nA sentence.");
    expect(mergeNotes("", [])).toBe("");
  });
});

describe("releasing", () => {
  const changelog = ["# Changelog", "", "Intro.", "", "## [Unreleased]", "", "### Other fixes", "", "- From Unreleased.", "", "## [0.13.0] - 2026-12-30", "", "Shipped.", ""].join("\n");

  it("turns Unreleased and the fragments into the version's section below an empty Unreleased", () => {
    const after = releaseChangelog(changelog, [fragment("Other fixes", "- From a fragment.")], "0.13.1", "2027-01-02");
    expect(after).toBe(
      [
        "# Changelog",
        "",
        "Intro.",
        "",
        "## [Unreleased]",
        "",
        "## [0.13.1] - 2027-01-02",
        "",
        "### Other fixes",
        "",
        "- From Unreleased.",
        "- From a fragment.",
        "",
        "## [0.13.0] - 2026-12-30",
        "",
        "Shipped.",
        "",
      ].join("\n"),
    );
    expect(splitChangelog(after).unreleased).toBe("");
    expect(sectionText(after, "0.13.0")).toBe(sectionText(changelog, "0.13.0"));
  });

  it("keeps a Windows checkout's line endings", () => {
    const after = releaseChangelog(changelog.replace(/\n/g, "\r\n"), [], "0.13.1", "2027-01-02");
    expect(after.match(/\r\n/g)).toHaveLength(after.match(/\n/g).length);
  });

  it("refuses a version that has a section, a release with nothing in it and malformed input", () => {
    expect(() => releaseChangelog(changelog, [], "0.13.0", "2027-01-02")).toThrow(/already has a ## \[0\.13\.0\] section/);
    expect(() => releaseChangelog(changelog.replace("- From Unreleased.", ""), [], "0.13.1", "2027-01-02")).toThrow(/nothing to release/);
    expect(() => releaseChangelog(changelog, [], "v0.13.1", "2027-01-02")).toThrow(/isn't a version/);
    expect(() => releaseChangelog(changelog, [], "0.13.1", "January 2")).toThrow(/isn't a date/);
    expect(() => releaseChangelog("# Changelog\n", [], "0.13.1", "2027-01-02")).toThrow(/no ## \[Unreleased\] section/);
  });
});

describe("released sections", () => {
  const tagged = (text) => new Map([["0.2.0", text]]);
  const shipped = "# Changelog\n\n## [Unreleased]\n\n## [0.2.0] - 2026-12-20\n\n- Shipped.\n\n## [0.1.0] - 2026-12-18\n\n- First.\n";

  it("match their tag's copy, whatever comes before or after them", () => {
    expect(releasedEdits(shipped.replace("## [Unreleased]\n", "## [Unreleased]\n\n- Next.\n").replace(/\n/g, "\r\n"), tagged(shipped))).toEqual([]);
  });

  it("fail when a bullet goes into one, or one is removed", () => {
    const edited = shipped.replace("- Shipped.\n", "- Shipped.\n- Sneaked in.\n");
    expect(releasedEdits(edited, tagged(shipped))).toEqual([{ version: "0.2.0", sha256: sha256(sectionText(edited, "0.2.0")), detail: 'line 4 of the section was (nothing) and is now "- Sneaked in."' }]);
    expect(releasedEdits(shipped.replace(/## \[0\.2\.0\][^#]*/, ""), tagged(shipped))).toEqual([{ version: "0.2.0", sha256: null, detail: "the section was removed" }]);
  });

  it("can be pinned when they change on purpose, and stay pinned to that text", () => {
    const renamed = shipped.replace("- Shipped.", "- Shipped, renamed.");
    expect(releasedEdits(renamed, tagged(shipped), { "0.2.0": { sha256: sha256(sectionText(renamed, "0.2.0")) } })).toEqual([]);
    expect(releasedEdits(renamed.replace("renamed", "renamed twice"), tagged(shipped), { "0.2.0": { sha256: sha256(sectionText(renamed, "0.2.0")) } })).toHaveLength(1);
    expect(releasedEdits(shipped.replace(/## \[0\.2\.0\][^#]*/, ""), tagged(shipped), { "0.2.0": { removed: true } })).toEqual([]);
  });

  it("aren't compared for a tag whose changelog had no section for it", () => {
    expect(releasedEdits("# Changelog\n\n## [Unreleased]\n", tagged("# Changelog\n"))).toEqual([]);
  });
});
