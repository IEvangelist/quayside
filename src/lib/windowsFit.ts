/**
 * Which Windows images run on a PC, and how, by Microsoft's version compatibility tables, as
 * `engine::windows::images` decides it. Both read `src-tauri/tests/fixtures/windows/fit.json` in
 * their tests, so Explore (which works it out here, without an engine) and the Images page (which
 * asks the backend) agree. Nothing here imports the rest of the app but its messages, so the demo's
 * fixtures can use it before the app loads.
 */
import { t } from "./i18n";

export type Fit = "process" | "hyperv" | "no";

/** What fitting an image needs to know about a PC. */
export interface FitHost {
  build: number;
  server: boolean;
  /** `x64` or `arm64`. */
  arch: string;
}

/** The build in a Windows version: 20348 in `10.0.20348.2655`. */
export function buildOf(version: string | null | undefined): number | null {
  const [major, minor, build] = (version ?? "").trim().split(".");
  if (major !== "10" || minor !== "0" || !build || !/^\d+$/.test(build)) return null;
  const n = Number(build);
  return n > 0 ? n : null;
}

// i18n-ignore-start: product names
const RELEASES: Record<number, string> = {
  14393: "Windows Server 2016",
  17763: "Windows Server 2019",
  20348: "Windows Server 2022",
  26100: "Windows Server 2025",
};
// i18n-ignore-end

/** The semi-annual releases, named by their version: "Windows Server, version 1709". */
const VERSIONS: Record<number, string> = {
  16299: "1709",
  17134: "1803",
  18362: "1903",
  18363: "1909",
  19041: "2004",
  19042: "20H2",
};

/** The release Windows base images of this build come from. */
export function releaseName(build: number): string | null {
  const version = VERSIONS[build];
  if (version) return t("windowsFit.releaseName.version", "Windows Server, version {{version}}", { version });
  return RELEASES[build] ?? null;
}

const TAG_WORDS: Record<string, number> = {
  ltsc2016: 14393,
  sac2016: 14393,
  "1709": 16299,
  "1803": 17134,
  "1809": 17763,
  ltsc2019: 17763,
  "1903": 18362,
  "1909": 18363,
  "2004": 19041,
  "20h2": 19042,
  ltsc2022: 20348,
  ltsc2025: 26100,
};

/** The build a tag names, for registries that list tags without platforms (Microsoft Artifact Registry). */
export function buildFromTag(tag: string): number | null {
  for (const word of tag.toLowerCase().split(/[-_]/)) {
    if (Object.hasOwn(TAG_WORDS, word)) return TAG_WORDS[word];
    const build = buildOf(word);
    if (build != null) return build;
  }
  return null;
}

const archName = (a: string) => (a.toLowerCase() === "arm64" ? "Arm64" : a.toLowerCase() === "amd64" ? "x64" : null);

/** How an image built for `os` on `arch` with Windows `build` runs on `host`. */
export function fit(host: FitHost, os: string, arch: string | null, build: number | null): { fit: Fit; reason: string } {
  if (os.toLowerCase() !== "windows") {
    const reason = os
      ? t("windowsFit.fitReason.otherOs", "It's a {{os}} image. Run it on one of the Linux engines.", { os })
      : t("windowsFit.fitReason.notWindows", "It's a non-Windows image. Run it on one of the Linux engines.");
    return { fit: "no", reason };
  }
  const here = host.arch === "arm64" ? "arm64" : "amd64";
  const hereName = archName(here) ?? here;
  if (arch && arch.toLowerCase() !== here) {
    const built = archName(arch);
    const reason = built
      ? t("windowsFit.fitReason.otherArch", "It's built for {{arch}} PCs, and this PC is {{here}}.", { arch: built, here: hereName })
      : t("windowsFit.fitReason.unknownArch", "It's built for another architecture PCs, and this PC is {{here}}.", { here: hereName });
    return { fit: "no", reason };
  }
  if (build == null) return { fit: "hyperv", reason: t("windowsFit.fitReason.noBuild", "It doesn't say which Windows build it's for, so Hyper-V isolation is the safe choice.") };
  // An image's build, with its release's name when it has one: "Windows Server 2022 (build 20348)".
  const release = releaseName(build);
  const builds = { select: release ? "named" : "other", release: release ?? "", build: String(build), host: String(host.build) };
  if (build > host.build) {
    const reason = t(
      "windowsFit.fitReason.newer",
      {
        named: "It's built for {{release}} (build {{build}}), newer than this PC's build {{host}}. Windows can't run newer images.",
        other: "It's built for build {{build}}, newer than this PC's build {{host}}. Windows can't run newer images.",
      },
      builds,
    );
    return { fit: "no", reason };
  }
  if (build === host.build) return { fit: "process", reason: t("windowsFit.fitReason.sameBuild", "It's built for this PC's build, {{build}}, so it runs with process isolation.", builds) };
  const process = (build === 20348 && host.build >= 22000) || (build === 26100 && !host.server && host.build >= 26100);
  if (process) {
    const reason = t(
      "windowsFit.fitReason.olderProcess",
      {
        named: "It's built for {{release}} (build {{build}}), which Windows runs with process isolation on this PC's build {{host}}.",
        other: "It's built for build {{build}}, which Windows runs with process isolation on this PC's build {{host}}.",
      },
      builds,
    );
    return { fit: "process", reason };
  }
  const reason = t(
    "windowsFit.fitReason.olderHyperv",
    {
      named: "It's built for {{release}} (build {{build}}). This PC's build is {{host}}, so it runs only with Hyper-V isolation.",
      other: "It's built for build {{build}}. This PC's build is {{host}}, so it runs only with Hyper-V isolation.",
    },
    builds,
  );
  return { fit: "hyperv", reason };
}

const RANK: Record<Fit, number> = { process: 0, hyperv: 1, no: 2 };

/**
 * How a registry tag runs here, from its platforms (`windows/amd64`), the Windows builds its images
 * say (Docker Hub lists them) or, failing those, its name. Null for a tag that isn't a Windows one,
 * as far as anything says.
 */
export function tagFit(host: FitHost, tag: string, platforms: string[], osVersions: string[] = []): { fit: Fit; reason: string; build: number | null } | null {
  const windows = platforms.filter((p) => p.toLowerCase().startsWith("windows/"));
  const named = buildFromTag(tag);
  if (!windows.length && !osVersions.length && (platforms.length > 0 || named == null)) return null;
  const here = host.arch === "arm64" ? "arm64" : "amd64";
  const arches = windows.map((p) => p.split("/")[1] ?? "");
  const arch = arches.length === 0 || arches.includes(here) ? here : arches[0];
  const builds = [...new Set([...osVersions.map(buildOf), named].filter((b): b is number => b != null))];
  const reads = (builds.length ? builds : [null]).map((build) => ({ ...fit(host, "windows", arch, build), build }));
  return reads.sort((a, b) => RANK[a.fit] - RANK[b.fit])[0];
}
