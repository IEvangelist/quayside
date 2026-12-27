import { describe, expect, it } from "vitest";
import { summarize } from "../src/release-summary.mjs";

const asset = (name) => ({ name, browser_download_url: `https://github.com/IEvangelist/quayside/releases/download/v0.12.0/${name}`, size: 1 });
const release = (names) => ({ tag_name: "v0.12.0", html_url: "https://github.com/IEvangelist/quayside/releases/tag/v0.12.0", published_at: null, assets: names.map(asset) });

describe("the site's download picks", () => {
  it("finds each architecture's Flatpak bundle beside the Linux packages", () => {
    const { assets } = summarize(
      release(["Quayside-0.12.0-1.x86_64.rpm", "Quayside_0.12.0_amd64.AppImage", "Quayside_0.12.0_x86_64.flatpak", "Quayside_0.12.0_aarch64.AppImage", "Quayside_0.12.0_aarch64.flatpak"]),
    );
    expect(assets.flatpak?.name).toBe("Quayside_0.12.0_x86_64.flatpak");
    expect(assets.flatpakArm?.name).toBe("Quayside_0.12.0_aarch64.flatpak");
    expect(assets.rpm?.name).toBe("Quayside-0.12.0-1.x86_64.rpm");
    expect(assets.appImageArm?.name).toBe("Quayside_0.12.0_aarch64.AppImage");
  });

  it("leaves the Flatpak rows out for releases without bundles", () => {
    const { assets } = summarize(release(["Quayside_0.11.2_amd64.AppImage", "Quayside_0.11.2_amd64.deb"]));
    expect(assets.flatpak).toBeNull();
    expect(assets.flatpakArm).toBeNull();
  });
});
