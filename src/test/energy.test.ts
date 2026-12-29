import { describe, expect, it } from "vitest";
import { view } from "../../demo/fixtures/features/w3-energy";
import { batteryShare, busyOnBattery, containerWatts, formatCpus, formatWatts, idleMinutes, processesMissing, sharedNote, sourceSentence, wattsPerCpuFor, type EnergyView, type EngineEnergy } from "../lib/energy";

const nbsp = (s: string) => s.replace(/\u00a0/g, " ");
const MIN = 60_000;

function busy(engine: EngineEnergy["engine"], label: string, shared = false): EngineEnergy {
  return { engine, label, shared, measured: false, cpu: 0.06, watts: 0.21, wattsPerCpu: 3.5, idle: true, idleBusy: { since: 0, until: 14 * MIN, cpu: 0.06, watts: 0.21, samples: 85 }, history: [] };
}

describe("energy figures", () => {
  it("read as watts with as many digits as the size needs", () => {
    expect(nbsp(formatWatts(0.112))).toBe("0.11 W");
    expect(nbsp(formatWatts(3.456))).toBe("3.5 W");
    expect(nbsp(formatWatts(11.4))).toBe("11 W");
    expect(nbsp(formatWatts(0.004))).toBe("<0.01 W");
    expect(nbsp(formatWatts(0))).toBe("0 W");
    expect(formatWatts(null)).toBe("—");
    expect(formatWatts(Number.NaN)).toBe("—");
  });

  it("say CPU the way the rest of the app does", () => {
    expect(formatCpus(0.06)).toBe("6% of a CPU");
    expect(formatCpus(0.001)).toBe("1% of a CPU");
    expect(formatCpus(1.25)).toBe("1.3 CPUs");
    expect(formatCpus(0)).toBe("no CPU");
  });

  it("estimate a container from its CPU at what a busy CPU costs on its engine", () => {
    const now = view();
    expect(wattsPerCpuFor(now, "wslc")).toBe(3.5);
    expect(wattsPerCpuFor(now, "podman")).toBe(now.wattsPerCpu);
    expect(wattsPerCpuFor({ ...now, sampledAt: null }, "wslc")).toBeNull();
    expect(containerWatts(3.2, 3.5)).toBeCloseTo(0.112, 6);
    expect(containerWatts(-5, 3.5)).toBe(0);
    expect(containerWatts(null, 3.5)).toBeNull();
    expect(containerWatts(3.2, null)).toBeNull();
  });

  it("put watts against the battery only on battery", () => {
    const battery = { kind: "battery" as const, drawW: 11.4, percent: 64, capacityWh: 57 };
    expect(batteryShare(0.21, battery)).toBe("0.4% of the battery an hour");
    expect(batteryShare(9, battery)).toBe("16% of the battery an hour");
    expect(batteryShare(0.01, battery)).toBe("under 0.1% of the battery an hour");
    expect(batteryShare(0.21, { kind: "mains" })).toBeNull();
    expect(batteryShare(0.21, { ...battery, capacityWh: null })).toBeNull();
  });
});

describe("the status bar's note", () => {
  it("names engines busy while idle, only on battery", () => {
    const docker = busy("docker", "WSL's VM", true);
    const onBattery: EnergyView = { ...view(), power: { kind: "battery", drawW: 11.4, percent: 64, capacityWh: 57 }, engines: [...view().engines, docker] };
    expect(busyOnBattery(onBattery)).toEqual([docker]);
    expect(busyOnBattery({ ...onBattery, power: { kind: "mains" } })).toEqual([]);
    expect(busyOnBattery({ ...onBattery, on: false })).toEqual([]);
    expect(busyOnBattery(undefined)).toEqual([]);
    expect(idleMinutes(docker.idleBusy!)).toBe(14);
    expect(sharedNote(docker)).toBe("shared with your other WSL distros");
    expect(sharedNote(busy("docker", "Docker Engine's VM", true))).toBe("shared with another engine");
    expect(sharedNote(busy("wslc", "WSL Containers' VM"))).toBeNull();
  });

  it("says where each figure comes from", () => {
    const now = view();
    expect(nbsp(sourceSentence(now))).toBe("Estimated from CPU time and a model of a 28 W laptop processor.");
    expect(nbsp(sourceSentence({ ...now, source: "battery", device: { ...now.device, ratedW: 19.6, calibrated: "battery" } }))).toBe(
      "Estimated from CPU time, with the processor's power (20 W) measured from the battery's discharge.",
    );
    expect(nbsp(sourceSentence({ ...now, source: "rapl" }))).toContain("measured by its energy counter");
    expect(sourceSentence({ ...now, source: "process" })).toBe("Engines' figures are macOS's own energy counts. Containers' are estimated from their CPU time.");
  });

  it("names an engine whose processes weren't found in one message, with its possessive in English", () => {
    expect(processesMissing("Docker Engine")).toBe("Quayside didn't find Docker Engine's processes on this computer, so only the container is estimated.");
    expect(processesMissing("WSL Containers")).toBe("Quayside didn't find WSL Containers' processes on this computer, so only the container is estimated.");
  });
});
