/**
 * Which Windows images run on a PC, and how, by Microsoft's version compatibility tables, as
 * `engine::windows::images` decides it. Both read `src-tauri/tests/fixtures/windows/fit.json` in
 * their tests, so Explore (which works it out here, without an engine) and the Images page (which
 * asks the backend) agree. Nothing here imports the rest of the app, so the demo's fixtures can use
 * it before the app loads.
 */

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

const RELEASES: Record<number, string> = {
  14393: "Windows Server 2016",
  16299: "Windows Server, version 1709",
  17134: "Windows Server, version 1803",
  17763: "Windows Server 2019",
  18362: "Windows Server, version 1903",
  18363: "Windows Server, version 1909",
  19041: "Windows Server, version 2004",
  19042: "Windows Server, version 20H2",
  20348: "Windows Server 2022",
  26100: "Windows Server 2025",
};

/** The release Windows base images of this build come from. */
export function releaseName(build: number): string | null {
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

const archName = (a: string) => (a.toLowerCase() === "arm64" ? "Arm64" : a.toLowerCase() === "amd64" ? "x64" : "another architecture");

/** How an image built for `os` on `arch` with Windows `build` runs on `host`. */
export function fit(host: FitHost, os: string, arch: string | null, build: number | null): { fit: Fit; reason: string } {
  if (os.toLowerCase() !== "windows") return { fit: "no", reason: `It's a ${os || "non-Windows"} image. Run it on one of the Linux engines.` };
  const here = host.arch === "arm64" ? "arm64" : "amd64";
  if (arch && arch.toLowerCase() !== here) return { fit: "no", reason: `It's built for ${archName(arch)} PCs, and this PC is ${archName(here)}.` };
  if (build == null) return { fit: "hyperv", reason: "It doesn't say which Windows build it's for, so Hyper-V isolation is the safe choice." };
  const named = (b: number) => (releaseName(b) ? `${releaseName(b)} (build ${b})` : `build ${b}`);
  if (build > host.build) return { fit: "no", reason: `It's built for ${named(build)}, newer than this PC's build ${host.build}. Windows can't run newer images.` };
  if (build === host.build) return { fit: "process", reason: `It's built for this PC's build, ${build}, so it runs with process isolation.` };
  const process = (build === 20348 && host.build >= 22000) || (build === 26100 && !host.server && host.build >= 26100);
  if (process) return { fit: "process", reason: `It's built for ${named(build)}, which Windows runs with process isolation on this PC's build ${host.build}.` };
  return { fit: "hyperv", reason: `It's built for ${named(build)}. This PC's build is ${host.build}, so it runs only with Hyper-V isolation.` };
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
