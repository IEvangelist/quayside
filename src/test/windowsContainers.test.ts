import { describe, expect, it } from "vitest";
import table from "../../src-tauri/tests/fixtures/windows/fit.json";
import { specFromContainer } from "../lib/inspect";
import { t } from "../lib/i18n";
import { buildFromTag, buildOf, fit, fitLamp, fitWord, releaseName, tagFit, verdictSentence, windowsContainerPath, type Fit } from "../lib/windowsContainers";
import { engineLede } from "../pages/Welcome";

type Host = { product: string; build: number; server: boolean; arch: string };
const hosts = table.hosts as Record<string, Host>;
const win11 = hosts["windows11-24h2"];

describe("which Windows images run here", () => {
  // The same table engine::windows::images reads in its tests, so Explore and the Images page agree.
  it.each(table.cases)("$why: $os $arch $osVersion on $host is $fit", (c) => {
    expect(fit(hosts[c.host], c.os, c.arch, buildOf(c.osVersion)).fit).toBe(c.fit as Fit);
  });

  it.each(table.tags)("reads $tag as build $build", ({ tag, build }) => {
    expect(buildFromTag(tag)).toBe(build);
  });

  it("says why, naming the release and both builds", () => {
    expect(fit(win11, "windows", "amd64", 17763).reason).toBe("It's built for Windows Server 2019 (build 17763). This PC's build is 26100, so it runs only with Hyper-V isolation.");
    expect(fit(hosts["windows11-23h2"], "windows", "amd64", 26100).reason).toContain("newer than this PC's build 22631");
    expect(fit(hosts["windows11-arm64"], "windows", "amd64", 26100).reason).toBe("It's built for x64 PCs, and this PC is Arm64.");
    expect(releaseName(20348)).toBe("Windows Server 2022");
    expect(buildOf("10.0.20348.2655")).toBe(20348);
    expect(buildOf("6.3.9600")).toBeNull();
  });

  it("reads a tag from its platforms and builds first, then its name, and leaves Linux tags alone", () => {
    expect(tagFit(win11, "latest", ["linux/amd64", "linux/arm64"])).toBeNull();
    expect(tagFit(win11, "latest", ["linux/amd64", "windows/amd64"], ["10.0.17763.7558", "10.0.26100.4652"])).toMatchObject({ fit: "process", build: 26100 });
    expect(tagFit(win11, "ltsc2019", [])).toMatchObject({ fit: "hyperv", build: 17763 });
    expect(tagFit(win11, "1.27.3", [])).toBeNull();
    expect(tagFit(win11, "nanoserver", ["windows/amd64"])).toMatchObject({ fit: "hyperv", build: null });
    expect(tagFit(hosts["windows11-arm64"], "ltsc2025", ["windows/amd64"], ["10.0.26100.4652"])?.fit).toBe("no");
  });

  it("names each fit in words, so color isn't the only signal", () => {
    expect(fitWord("process", false)).toBe("Runs here");
    expect(fitWord("hyperv", true)).toBe("Hyper-V only");
    expect(fitWord("hyperv", false)).toBe("Needs Hyper-V");
    expect(fitWord("no", true)).toBe("Won't run here");
    expect(fitLamp("hyperv", false).tone).toBe("warn");
    expect(fitLamp("hyperv", true).tone).toBe("info");
  });
});

describe("Windows containers elsewhere in the app", () => {
  it("takes container paths Windows does", () => {
    for (const ok of [String.raw`C:\data`, "c:/data", String.raw`\\.\pipe\docker_engine`, "//./pipe/app"]) expect(windowsContainerPath(ok), ok).toBe(true);
    for (const bad of ["/data", "data", "C:data", "C:\\a:b", "C:\\a,b", "\\\\.\\pipe\\", "C:\\a\nb"]) expect(windowsContainerPath(bad), bad).toBe(false);
  });

  it("says Windows containers run on Windows Containers, not the Linux engines", () => {
    expect(engineLede(["wslc", "docker", "podman"], t)).toBe("Quayside runs Linux containers on WSL Containers, Docker Engine or Podman.");
    expect(engineLede(["wslc", "docker", "podman", "windows"], t)).toBe("Quayside runs Linux containers on WSL Containers, Docker Engine or Podman, and Windows containers on Windows Containers.");
    expect(engineLede(["windows"], t)).toBe("Quayside runs Windows containers on Windows Containers.");
  });

  it("keeps a Windows container's isolation when it's edited", () => {
    const inspect = (isolation: string) => ({ Name: "/iis", Config: { Image: "mcr.microsoft.com/windows/servercore/iis:ltsc2022" }, HostConfig: { Isolation: isolation } });
    expect(specFromContainer(inspect("hyperv"), {}, []).isolation).toBe("hyperv");
    expect(specFromContainer(inspect("process"), {}, []).isolation).toBe("process");
    expect("isolation" in specFromContainer(inspect(""), {}, [])).toBe(false);
  });

  it("says what each verdict means", () => {
    expect(verdictSentence({ kind: "ready", version: "28.5.2" })).toContain("28.5.2 is running");
    expect(verdictSentence({ kind: "blocked", reason: "Windows Home has no Containers feature." })).toBe("Windows Home has no Containers feature.");
  });
});
