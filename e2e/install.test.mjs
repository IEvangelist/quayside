import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterAll, describe, expect, it } from "vitest";
import { buildVersion, checkMatrices, entriesFor, findNamed, hasCommandLine, installerPattern, KINDS, newestStable, removalCommands, usesConfigDir, versionInName } from "./install.mjs";

// The assets of a real release (v0.11.2), signatures and SBOMs included.
const ASSETS = [
  "Quayside-0.11.2-1.aarch64.rpm",
  "Quayside-0.11.2-1.aarch64.rpm.sig",
  "Quayside-0.11.2-1.x86_64.rpm",
  "Quayside-0.11.2-1.x86_64.rpm.sig",
  "Quayside_0.11.2_aarch64.app.tar.gz",
  "Quayside_0.11.2_aarch64.AppImage",
  "Quayside_0.11.2_aarch64.AppImage.sig",
  "Quayside_0.11.2_aarch64.dmg",
  "Quayside_0.11.2_amd64.AppImage",
  "Quayside_0.11.2_amd64.deb",
  "Quayside_0.11.2_amd64.deb.sig",
  "Quayside_0.11.2_arm64-setup.exe",
  "Quayside_0.11.2_arm64.cdx.json",
  "Quayside_0.11.2_arm64.deb",
  "Quayside_0.11.2_arm64_en-US.msi",
  "Quayside_0.11.2_x64-setup.exe",
  "Quayside_0.11.2_x64-setup.exe.sig",
  "Quayside_0.11.2_x64.app.tar.gz",
  "Quayside_0.11.2_x64.dmg",
  "Quayside_0.11.2_x64_en-US.msi",
  "Quayside_0.11.2_x64_en-US.msi.sig",
  "latest.json",
];

describe("install checks", () => {
  it("picks exactly one installer of a release for each kind and processor, and reads its version", () => {
    const picked = {};
    for (const arch of ["x64", "arm64"]) {
      for (const kind of Object.keys(KINDS)) {
        const matches = ASSETS.filter((name) => installerPattern(kind, arch).test(name));
        expect(matches, `${kind} on ${arch}`).toHaveLength(1);
        expect(versionInName(matches[0])).toBe("0.11.2");
        picked[`${kind}-${arch}`] = matches[0];
      }
    }
    expect(picked["rpm-x64"]).toBe("Quayside-0.11.2-1.x86_64.rpm");
    expect(picked["dmg-arm64"]).toBe("Quayside_0.11.2_aarch64.dmg");
    expect(picked["msi-arm64"]).toBe("Quayside_0.11.2_arm64_en-US.msi");
    expect(() => installerPattern("nsis", "ia32")).toThrow();
  });

  it("gives a branch build the next patch when its version is already released", () => {
    expect(buildVersion("0.11.2", "0.11.2")).toBe("0.11.3");
    expect(buildVersion("0.11.1", "v0.11.2")).toBe("0.11.3");
    expect(buildVersion("0.12.0", "0.11.2")).toBe("0.12.0");
    expect(buildVersion("0.12.0-preview.1", "0.11.2")).toBe("0.12.0-preview.1");
    expect(newestStable(["0.9.0", "0.11.1", "0.12.0-preview.1", "0.11.2", "channel-preview"])).toBe("0.11.2");
    expect(newestStable(["0.1.0-preview.1"])).toBeNull();
  });

  it("looks for a release's settings where that release keeps them", () => {
    expect(usesConfigDir("v0.11.2")).toBe(true);
    expect(usesConfigDir("0.9.0")).toBe(true);
    expect(usesConfigDir("0.11.3")).toBe(false);
    expect(usesConfigDir("0.12.0-preview.1")).toBe(false);
  });

  it("checks the command line only in versions that have it, a branch build after 0.11.2 included", () => {
    expect(hasCommandLine("v0.11.2")).toBe(false);
    expect(hasCommandLine("0.11.3")).toBe(true);
    expect(hasCommandLine("0.12.0-preview.1")).toBe(true);
  });

  it("counts a PATH's entries for a folder as Windows reads them", () => {
    const vars = { LocalAppData: "C:\\Users\\me\\AppData\\Local" };
    const bin = "C:\\Users\\me\\AppData\\Local\\Quayside\\bin";
    expect(entriesFor("C:\\Tools;%LOCALAPPDATA%\\Quayside\\bin\\;c:\\users\\ME\\appdata\\local\\quayside\\BIN", bin, vars)).toBe(2);
    expect(entriesFor("%NOT_SET%\\Quayside\\bin;C:\\Tools;;", bin, vars)).toBe(0);
    expect(entriesFor("", bin, vars)).toBe(0);
  });

  it("checks every installer kind, and a published release's Arm64 and Intel installers too", () => {
    const kinds = (matrices) => Object.values(matrices).flatMap((m) => JSON.parse(m).include.map((j) => `${j.kind} ${j.os}`));
    const build = kinds(checkMatrices(true));
    expect(new Set(build.map((k) => k.split(" ")[0]))).toEqual(new Set(Object.keys(KINDS)));
    const release = kinds(checkMatrices(false));
    expect(release).toEqual(expect.arrayContaining(build));
    expect(release.filter((k) => !build.includes(k))).toHaveLength(6);
  });

  it("finds a removal command for every OS in install.md's Uninstall section, and the AppImage's", () => {
    const blocks = removalCommands(readFileSync(new URL("../website/content/docs/install.md", import.meta.url), "utf8"));
    expect(Object.keys(blocks).sort()).toEqual(["appimage", "darwin", "linux", "win32"]);
    expect(blocks.win32.lang).toBe("powershell");
    for (const os of ["darwin", "linux", "win32"]) expect(blocks[os].code).toContain(".quayside");
    // The packages register links in the desktop file they install; only the AppImage writes a handler of its own.
    expect(blocks.linux.code).not.toContain("quayside-handler.desktop");
    expect(blocks.appimage.code).toContain("quayside-handler.desktop");
    expect(blocks.appimage.code).toContain("mimeapps.list");
  });

  it("takes only a code block right after an On <OS> or For the AppImage line, inside the Uninstall section", () => {
    const md = [
      "## Install",
      "On Linux:",
      "```sh",
      "not this one",
      "```",
      "## Uninstall",
      "On Linux, remove the package.",
      "Then something else.",
      "```sh",
      "not this one either",
      "```",
      "On macOS:",
      "",
      "```sh",
      "rm -rf ~/.quayside",
      "  ~/Library/Logs/dev.quayside.app",
      "```",
      "For the AppImage, also run:",
      "```sh",
      "rm -f ~/.local/share/applications/quayside-handler.desktop",
      "```",
      "## Next",
      "On Windows:",
      "```powershell",
      "outside the section",
      "```",
    ].join("\n");
    expect(removalCommands(md)).toEqual({
      darwin: { lang: "sh", code: "rm -rf ~/.quayside\n  ~/Library/Logs/dev.quayside.app" },
      appimage: { lang: "sh", code: "rm -f ~/.local/share/applications/quayside-handler.desktop" },
    });
    expect(() => removalCommands("# Install\n")).toThrow(/Uninstall/);
  });

  describe("what's left", () => {
    const dir = mkdtempSync(join(tmpdir(), "install-check-"));
    afterAll(() => rmSync(dir, { recursive: true, force: true }));
    const touch = (...parts) => {
      mkdirSync(join(dir, ...parts.slice(0, -1)), { recursive: true });
      writeFileSync(join(dir, ...parts), "");
    };

    it("finds names to the depth asked, without looking inside a match or a skipped folder", () => {
      touch("home", ".quayside", "quayside-inside.json");
      touch("home", "share", "applications", "quayside-handler.desktop");
      touch("home", "share", "deep", "deeper", "quayside.txt");
      touch("home", "quayside-checkout", "README.md");
      touch("home", "unrelated.txt");
      const found = findNamed([{ dir: join(dir, "home"), depth: 1 }, { dir: join(dir, "home", "share"), depth: 2 }, { dir: join(dir, "missing"), depth: 3 }], /quayside/i, [join(dir, "home", "quayside-checkout")]);
      expect(found).toEqual([join(dir, "home", ".quayside"), join(dir, "home", "share", "applications", "quayside-handler.desktop")]);
    });
  });
});
