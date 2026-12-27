// The latest release as the site shows it, from a GitHub API release object. Shared by the build
// (scripts/sync.mjs writes it into generated/release.json) and the browser (release.ts checks for a
// newer one on load), so both pick the same installers.
export const REPO = "IEvangelist/quayside";

function pickAssets(assets) {
  const find = (re) => {
    const a = assets.find((x) => re.test(x.name));
    return a ? { name: a.name, url: a.browser_download_url, size: a.size } : null;
  };
  return {
    x64: find(/_x64-setup\.exe$/i),
    arm64: find(/_arm64-setup\.exe$/i),
    x64Msi: find(/_x64_.*\.msi$/i),
    arm64Msi: find(/_arm64_.*\.msi$/i),
    // Releases up to 0.4.0 shipped one universal DMG for both.
    mac: find(/_aarch64\.dmg$/i) ?? find(/_universal\.dmg$/i),
    macIntel: find(/_x64\.dmg$/i) ?? find(/_universal\.dmg$/i),
    appImage: find(/_amd64\.AppImage$/i),
    deb: find(/_amd64\.deb$/i),
    rpm: find(/\.x86_64\.rpm$/i),
    appImageArm: find(/_aarch64\.AppImage$/i),
    debArm: find(/_arm64\.deb$/i),
    rpmArm: find(/\.aarch64\.rpm$/i),
    // Flatpak bundles start with the release after 0.11.2.
    flatpak: find(/_x86_64\.flatpak$/i),
    flatpakArm: find(/_aarch64\.flatpak$/i),
  };
}

export function summarize(r) {
  return {
    version: r.tag_name.replace(/^v/, ""),
    tag: r.tag_name,
    url: r.html_url,
    publishedAt: r.published_at,
    assets: pickAssets(r.assets ?? []),
  };
}

/** Whether version `a` is newer than `b`, comparing major.minor.patch (a preview suffix counts as older). */
export function isNewer(a, b) {
  const parse = (v) => {
    const [core, pre] = String(v).split("-");
    return [...core.split(".").map((n) => Number(n) || 0), pre ? 0 : 1];
  };
  const x = parse(a);
  const y = parse(b);
  for (let i = 0; i < 4; i++) if (x[i] !== y[i]) return x[i] > y[i];
  return false;
}
