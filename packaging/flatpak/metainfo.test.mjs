import { describe, expect, it } from "vitest";
import { description, metainfo, plain, releases } from "./metainfo.mjs";

const CHANGELOG = `# Changelog

## [Unreleased]

- Not released yet.

## [0.12.0] - 2026-12-30

Quayside 0.12.0 adds a Flatpak for Linux, so the **Flatpak** <works>.

### A Flatpak

- Install it with \`flatpak install --user\` ([#55](https://github.com/IEvangelist/quayside/issues/55), [abc1234](https://github.com/IEvangelist/quayside/commit/abc1234))
- Read [Install](https://ievangelist.github.io/quayside/docs/install) & more.

## [0.12.0-preview.1] - 2026-12-28

- A preview.

## [0.11.2] - 2026-12-27

- One fix.
`;

const TEMPLATE = '<component>\n  <id>io.github.ievangelist.Quayside</id>\n  <releases/>\n</component>\n';

describe("the Flatpak's release notes", () => {
  it("lists released versions newest first and leaves out Unreleased", () => {
    expect(releases(CHANGELOG)).toEqual([
      { version: "0.12.0", date: "2026-12-30" },
      { version: "0.12.0-preview.1", date: "2026-12-28" },
      { version: "0.11.2", date: "2026-12-27" },
    ]);
  });

  it("turns a changelog line into plain text without its trailing links", () => {
    expect(plain("Install it with `flatpak install --user` ([#55](https://x/55), [abc1234](https://x/abc1234))")).toBe("Install it with flatpak install --user");
    expect(plain("Read [Install](https://x) and **this**.")).toBe("Read Install and this.");
  });

  it("writes AppStream markup with the lead paragraph and the bullets, escaped", () => {
    const body = "Lead with <angle> & ampersand.\n\n### Theme\n\n- First\n- Second";
    expect(description(body)).toBe("<p>Lead with &lt;angle&gt; &amp; ampersand.</p><ul><li>First</li><li>Second</li></ul>");
  });

  it("fills the template, marking previews as development releases", () => {
    const xml = metainfo(TEMPLATE, CHANGELOG);
    expect(xml).not.toContain("<releases/>");
    expect(xml).toContain('<release version="0.12.0" date="2026-12-30">');
    expect(xml).toContain('<release version="0.12.0-preview.1" date="2026-12-28" type="development">');
    expect(xml).toContain("<url type=\"details\">https://github.com/IEvangelist/quayside/releases/tag/v0.12.0</url>");
    expect(xml).toContain("<li>Install it with flatpak install --user</li>");
    expect(xml.indexOf('version="0.12.0"')).toBeLessThan(xml.indexOf('version="0.11.2"'));
  });

  it("refuses a template without a place for the releases", () => {
    expect(() => metainfo("<component/>", CHANGELOG)).toThrow(/no <releases\/>/);
  });
});
