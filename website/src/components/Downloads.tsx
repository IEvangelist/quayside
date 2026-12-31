import { Download } from "lucide-react";
import { useEffect, useState, type Key } from "react";
import { Tab, TabList, TabPanel, Tabs } from "react-aria-components";
import { formatSize, type Asset, type Release } from "../data";
import { useRelease } from "../release";
import { BASE, byOs, useOs, type Os } from "./ui";

type Family = "windows" | "mac" | "linux";

/** Quayside's Microsoft Store listing (docs/releasing.md, "Microsoft Store"). */
const STORE_URL = "https://apps.microsoft.com/detail/9NGZ6NBPP5SG";

interface File {
  asset: Asset | null | undefined;
  label: string;
  note: string;
  /** The OS this file is the best pick for, when the visitor is on it. */
  bestFor?: Os;
  /** A page to open instead of a file in the release, shown as Microsoft's own badge. */
  page?: { url: string; label: string };
}

const families = (a: Release["assets"]): { id: Family; label: string; files: File[] }[] => [
  {
    id: "windows",
    label: "Windows",
    files: [
      {
        asset: null,
        label: "Microsoft Store",
        note: "The Store installs and updates it, with no SmartScreen prompt. x64, and Arm64 PCs through emulation",
        page: { url: STORE_URL, label: "Get Quayside from the Microsoft Store" },
      },
      { asset: a.x64, label: "Setup for x64", note: "Installs for your account only, no administrator prompt", bestFor: "windows" },
      { asset: a.arm64, label: "Setup for Arm64", note: "Installs for your account only, no administrator prompt", bestFor: "windows-arm" },
      { asset: a.x64Msi, label: ".msi for x64", note: "Installs for every account on the PC, for managed installs" },
      { asset: a.arm64Msi, label: ".msi for Arm64", note: "Installs for every account on the PC, for managed installs" },
    ],
  },
  {
    id: "mac",
    label: "macOS",
    files: [
      { asset: a.mac, label: "Disk image for Apple silicon", note: "Preview. macOS 11 or later on M-series Macs", bestFor: "mac" },
      { asset: a.macIntel, label: "Disk image for Intel", note: "Preview. macOS 11 or later on Intel Macs" },
    ],
  },
  {
    id: "linux",
    label: "Linux",
    files: [
      { asset: a.appImage, label: "AppImage for x64", note: "Preview. Any x64 Linux with WebKitGTK 4.1, and it updates itself", bestFor: "linux" },
      { asset: a.deb, label: ".deb for x64", note: "Preview. Ubuntu, Debian and their relatives" },
      { asset: a.rpm, label: ".rpm for x64", note: "Preview. Fedora, openSUSE and their relatives" },
      // Releases up to 0.6.0 had no Arm64 Linux builds; those rows hide rather than link to the release page.
      ...(a.appImageArm ? [{ asset: a.appImageArm, label: "AppImage for Arm64", note: "Preview. Any Arm64 Linux with WebKitGTK 4.1, and it updates itself" }] : []),
      ...(a.debArm ? [{ asset: a.debArm, label: ".deb for Arm64", note: "Preview. Ubuntu, Debian and their relatives" }] : []),
      ...(a.rpmArm ? [{ asset: a.rpmArm, label: ".rpm for Arm64", note: "Preview. Fedora, openSUSE and their relatives" }] : []),
      // Flatpak bundles start with the release after 0.11.2; until then the rows stay hidden.
      ...(a.flatpak ? [{ asset: a.flatpak, label: "Flatpak for x64", note: "Preview. Any x64 Linux with Flatpak, using the engine on your computer" }] : []),
      ...(a.flatpakArm ? [{ asset: a.flatpakArm, label: "Flatpak for Arm64", note: "Preview. Any Arm64 Linux with Flatpak, using the engine on your computer" }] : []),
    ],
  },
];

const familyOf = (os: Os): Family => (os === "windows-arm" ? "windows" : os);

/** Every installer in the latest release, grouped by OS, opening on the visitor's own. */
export function DownloadPicker() {
  const os = useOs();
  const release = useRelease();
  const FAMILIES = byOs(families(release.assets), os, (f) => (f.id === "windows" ? ["windows", "windows-arm"] : f.id)).map((f) => ({
    ...f,
    files: byOs(f.files, os, (file) => file.bestFor ?? []),
  }));
  const [family, setFamily] = useState<Family>("windows");
  useEffect(() => setFamily(familyOf(os)), [os]);
  return (
    <section className="downloads" aria-label="Downloads">
      <Tabs selectedKey={family} onSelectionChange={(k: Key) => setFamily(k as Family)}>
        <div className="downloads-head">
          <TabList className="downloads-tabs" aria-label="Operating system">
            {FAMILIES.map((f) => (
              <Tab key={f.id} id={f.id} className="downloads-tab">
                {f.label}
              </Tab>
            ))}
          </TabList>
          <span className="downloads-version">Version {release.version}</span>
        </div>
        {FAMILIES.map((f) => (
          <TabPanel key={f.id} id={f.id} className="downloads-panel">
            <ul>
              {f.files.map((file) => {
                const best = file.bestFor === os;
                return (
                  <li key={file.label} data-best={best || undefined}>
                    <span className="downloads-file">
                      <strong>
                        {file.label}
                        {best && <span className="downloads-badge">Recommended for you</span>}
                      </strong>
                      <small>{file.note}</small>
                    </span>
                    {file.page ? (
                      // Microsoft's Store badge as it ships (get.microsoft.com), black on the light theme and white on the dark.
                      <a className="downloads-store" href={file.page.url} aria-label={file.page.label}>
                        <img className="downloads-store-light" src={`${BASE}store/microsoft-store-badge-dark.svg`} alt="" width={161} height={44} />
                        <img className="downloads-store-dark" src={`${BASE}store/microsoft-store-badge-light.svg`} alt="" width={161} height={44} />
                      </a>
                    ) : (
                      <a
                        className={`button${best ? " button-primary" : ""}`}
                        data-size="sm"
                        href={file.asset?.url ?? release.url}
                        aria-label={`Download the ${f.label} ${file.label}${file.asset ? `, ${formatSize(file.asset.size)}` : ""}`}
                        title={file.asset?.name}
                      >
                        <Download size={15} aria-hidden="true" />
                        {file.asset ? formatSize(file.asset.size) : "Download"}
                      </a>
                    )}
                  </li>
                );
              })}
            </ul>
          </TabPanel>
        ))}
      </Tabs>
    </section>
  );
}
