import { createHash } from "node:crypto";
import { describe, expect, it } from "vitest";
import { pickAssets, render, renderPackages } from "./package-managers.mjs";

// Every asset v0.11.2 shipped, with made-up digests.
const NAMES = [
  "latest.json",
  "Quayside-0.11.2-1.aarch64.rpm",
  "Quayside-0.11.2-1.aarch64.rpm.sig",
  "Quayside-0.11.2-1.x86_64.rpm",
  "Quayside-0.11.2-1.x86_64.rpm.sig",
  "Quayside_0.11.2_aarch64.app.tar.gz",
  "Quayside_0.11.2_aarch64.app.tar.gz.sig",
  "Quayside_0.11.2_aarch64.AppImage",
  "Quayside_0.11.2_aarch64.AppImage.sig",
  "Quayside_0.11.2_aarch64.dmg",
  "Quayside_0.11.2_amd64.AppImage",
  "Quayside_0.11.2_amd64.AppImage.sig",
  "Quayside_0.11.2_amd64.deb",
  "Quayside_0.11.2_amd64.deb.sig",
  "Quayside_0.11.2_arm64-setup.exe",
  "Quayside_0.11.2_arm64-setup.exe.sig",
  "Quayside_0.11.2_arm64.cdx.json",
  "Quayside_0.11.2_arm64.deb",
  "Quayside_0.11.2_arm64.deb.sig",
  "Quayside_0.11.2_arm64_en-US.msi",
  "Quayside_0.11.2_arm64_en-US.msi.sig",
  "Quayside_0.11.2_x64-setup.exe",
  "Quayside_0.11.2_x64-setup.exe.sig",
  "Quayside_0.11.2_x64.app.tar.gz",
  "Quayside_0.11.2_x64.app.tar.gz.sig",
  "Quayside_0.11.2_x64.cdx.json",
  "Quayside_0.11.2_x64.dmg",
  "Quayside_0.11.2_x64_en-US.msi",
  "Quayside_0.11.2_x64_en-US.msi.sig",
];
const sha = (name) => createHash("sha256").update(name).digest("hex");
const download = (name) => `https://github.com/IEvangelist/quayside/releases/download/v0.11.2/${name}`;
const release = (changes = {}) => ({
  tag_name: "v0.11.2",
  draft: false,
  prerelease: false,
  assets: NAMES.map((name) => ({ name, state: "uploaded", digest: `sha256:${sha(name)}`, browser_download_url: download(name) })),
  ...changes,
});
const failure = (fn) => {
  try {
    fn();
  } catch (error) {
    return error.message;
  }
  return "";
};

describe("package manager files", () => {
  it("renders every template with the release's version and digests", () => {
    const files = renderPackages(pickAssets(release()));
    for (const [file, text] of Object.entries(files)) expect(text, file).not.toMatch(/\{\{|\}\}/);

    // The cask builds its URL from version and arch, so resolve it the way Homebrew does.
    const cask = files["homebrew/Casks/quayside.rb"];
    expect(cask).toContain('version "0.11.2"');
    const [, arm, intel] = /arch arm: "(\w+)", intel: "(\w+)"/.exec(cask);
    const url = /url "(.+?)"/.exec(cask)[1].replaceAll("#{version}", "0.11.2");
    expect(url.replace("#{arch}", arm)).toBe(download("Quayside_0.11.2_aarch64.dmg"));
    expect(url.replace("#{arch}", intel)).toBe(download("Quayside_0.11.2_x64.dmg"));
    expect(cask).toMatch(new RegExp(`arm:\\s+"${sha("Quayside_0.11.2_aarch64.dmg")}",\\s+intel:\\s+"${sha("Quayside_0.11.2_x64.dmg")}"`));

    const scoop = JSON.parse(files["scoop/bucket/quayside.json"]);
    expect(scoop.version).toBe("0.11.2");
    expect(scoop.architecture.arm64.hash).toBe(sha("Quayside_0.11.2_arm64-setup.exe"));
    expect(scoop.architecture["64bit"].hash).toBe(sha("Quayside_0.11.2_x64-setup.exe"));
    // Scoop fills in $version itself when a new release comes out, and must land on the same URLs.
    for (const [arch, { url: next }] of Object.entries(scoop.autoupdate.architecture)) {
      expect(next).not.toContain("0.11.2");
      expect(next.replaceAll("$version", "0.11.2")).toBe(scoop.architecture[arch].url);
    }
    expect(scoop.architecture.arm64.url).toBe(`${download("Quayside_0.11.2_arm64-setup.exe")}#/dl.7z`);

    const install = files["chocolatey/tools/chocolateyinstall.ps1"];
    for (const name of ["Quayside_0.11.2_x64_en-US.msi", "Quayside_0.11.2_arm64_en-US.msi"]) {
      expect(install).toContain(`'${download(name)}'`);
      expect(install).toContain(`'${sha(name)}'`);
    }
    expect(files["chocolatey/quayside.nuspec"]).toContain("<version>0.11.2</version>");
  });

  it("names every installer that's missing or has no digest", () => {
    const broken = release();
    broken.assets = broken.assets.filter((a) => a.name !== "Quayside_0.11.2_arm64_en-US.msi");
    broken.assets.find((a) => a.name === "Quayside_0.11.2_x64.dmg").digest = null;
    const message = failure(() => pickAssets(broken));
    expect(message).toMatch(/Quayside_0\.11\.2_arm64_en-US\.msi isn't attached/);
    expect(message).toMatch(/Quayside_0\.11\.2_x64\.dmg has no SHA-256 digest/);
  });

  it("refuses drafts and prereleases", () => {
    expect(failure(() => pickAssets(release({ draft: true })))).toMatch(/v0\.11\.2 is a draft/);
    expect(failure(() => pickAssets(release({ tag_name: "v0.12.0-preview.1", prerelease: true })))).toMatch(/v0\.12\.0-preview\.1 is a prerelease/);
  });

  it("fails on a placeholder it has no value for", () => {
    expect(failure(() => render('version "{{version}}"\nsha256 "{{sha256_mac_riscv}}"', { version: "1.0.0" }))).toMatch(/\{\{sha256_mac_riscv\}\}/);
  });
});
