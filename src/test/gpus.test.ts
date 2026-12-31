import { describe, expect, it } from "vitest";
import dockerShapes from "../../src-tauri/tests/fixtures/gpu/docker-inspect-gpus.json";
import podmanCdi from "../../src-tauri/tests/fixtures/gpu/podman-inspect-cdi.json";
import wslcInspect from "../../src-tauri/tests/fixtures/gpu/wslc-inspect-gpus.json";
import {
  chipTitle,
  gpuReach,
  gpusLabel,
  idsKey,
  isCdiName,
  type GpuHost,
} from "../lib/gpus";
import { choiceLine, fieldOf, formatGpuMemory, gpusPhrase, specGpus } from "../lib/gpuDetails";
import { gpusFromInspect } from "../lib/gpuInspect";
import { stepLine } from "../lib/gpuCheck";
import { specFromContainer } from "../lib/inspect";

describe("a container's GPUs from inspect", () => {
  // The same captures the backend's from_inspect reads (src-tauri/tests/fixtures/gpu), so both agree.
  const docker = (shape: keyof typeof dockerShapes) => gpusFromInspect({ HostConfig: dockerShapes[shape] });

  it("reads Docker's device requests, CDI devices and WSL's /dev/dxg", () => {
    expect(docker("gpus-all")).toEqual({ gpus: "all", gpuDriver: "nvidia" });
    expect(docker("gpus-device-0-1")).toEqual({ gpus: ["0", "1"], gpuDriver: "nvidia" });
    expect(docker("gpus-2")).toEqual({ gpus: 2, gpuDriver: "nvidia" });
    expect(docker("cdi-webgpu")).toEqual({ gpus: ["docker.com/gpu=webgpu"], gpuDriver: "cdi" });
    expect(docker("dxg")).toEqual({ gpus: "all", gpuDriver: "directx" });
    expect(gpusFromInspect({ HostConfig: { Devices: [{ PathOnHost: "/dev/ttyUSB0" }] } })).toEqual({ gpus: null, gpuDriver: null });
  });

  it("finds Podman's CDI devices in the command that made the container", () => {
    expect(gpusFromInspect(podmanCdi)).toEqual({ gpus: "all", gpuDriver: "cdi" });
    const command = { HostConfig: { Devices: [] }, Config: { CreateCommand: ["podman", "run", "--device", "nvidia.com/gpu=0", "--device=nvidia.com/gpu=1", "ollama/ollama"] } };
    expect(gpusFromInspect(command)).toEqual({ gpus: ["nvidia.com/gpu=0", "nvidia.com/gpu=1"], gpuDriver: "cdi" });
    expect(gpusFromInspect({ HostConfig: { Devices: [{ PathOnHost: "/dev/nvidia0" }, { PathOnHost: "/dev/nvidiactl" }] } })).toEqual({ gpus: ["0"], gpuDriver: "nvidia" });
    expect(isCdiName("nvidia.com/gpu=all") && isCdiName("amd.com/gpu=0")).toBe(true);
    expect(isCdiName("/dev/dri") || isCdiName("gpu=all") || isCdiName("nvidia.com/=0") || isCdiName("a=b")).toBe(false);
  });

  it("can't tell from WSL Containers' inspect, which says nothing about GPUs", () => {
    expect(gpusFromInspect((wslcInspect as unknown[])[0])).toEqual({ gpus: null, gpuDriver: null });
  });

  it("keeps a container's GPUs when it's edited, without mounting WSL's libraries twice", () => {
    const container = {
      Name: "/ml",
      Config: { Image: "ml:1" },
      HostConfig: dockerShapes.dxg,
      Mounts: [
        { Type: "bind", Source: "/usr/lib/wsl", Destination: "/usr/lib/wsl", RW: false },
        { Type: "volume", Name: "models", Source: "/var/lib/docker/volumes/models/_data", Destination: "/models", RW: true },
      ],
    };
    const spec = specFromContainer(container, {}, []);
    expect([spec.gpus, spec.gpuDriver]).toEqual(["all", "directx"]);
    expect(spec.volumes.map((v) => v.target)).toEqual(["/models"]);
    const plain = specFromContainer({ ...container, HostConfig: {} }, {}, []);
    expect([plain.gpus, plain.volumes.length]).toEqual([null, 2]);
  });
});

describe("GPUs in words", () => {
  it("names what a container has and what it gives it", () => {
    expect([gpusLabel("all"), gpusLabel(1), gpusLabel(3), gpusLabel(["0"]), gpusLabel(["nvidia.com/gpu=0", "nvidia.com/gpu=2"]), gpusLabel(null)]).toEqual([
      "Every GPU",
      "1 GPU",
      "3 GPUs",
      "GPU 0",
      "GPUs 0 and 2",
      "No GPU",
    ]);
    expect([gpusPhrase("all"), gpusPhrase(2), gpusPhrase(["1"])]).toEqual(["every GPU", "2 GPUs", "GPU 1"]);
    const wslc = { id: "a", gpus: "all" as const, driver: null };
    expect(gpuReach(wslc, ["cuda", "directx"])).toBe("CUDA and DirectX 12");
    expect(gpuReach(wslc, ["directx"])).toBe("DirectX 12");
    expect(gpuReach(wslc, undefined)).toBe("DirectX 12");
    expect(gpuReach({ id: "a", gpus: "all", driver: "nvidia" }, ["directx"])).toBe("CUDA");
    expect(gpuReach({ id: "a", gpus: ["docker.com/gpu=webgpu"], driver: "cdi" }, [])).toBe("CDI devices");
    expect(gpuReach({ id: "a", gpus: "all", driver: "cdi" }, [])).toBe("CUDA through CDI");
    expect(chipTitle({ id: "a", gpus: "all", driver: "directx" }, ["directx"])).toBe("Every GPU, with DirectX 12.");
  });

  it("sizes GPU memory the way GPU makers and Task Manager do", () => {
    expect([formatGpuMemory(24 * 1024 ** 3), formatGpuMemory(8_534_413_312), formatGpuMemory(512 * 1024 ** 2), formatGpuMemory(null)]).toEqual(["24 GB", "7.9 GB", "512 MB", "—"]);
  });

  it("lists a choice with its GPU's memory and driver", () => {
    const host = { gpus: [{ id: "GPU-1", vendor: "nvidia", name: "NVIDIA GeForce RTX 3060", memoryBytes: 12 * 1024 ** 3, sharedBytes: null, driver: "580.95.05", integrated: false, index: 1, uuid: "GPU-1" }] } as GpuHost;
    expect(choiceLine({ id: "1", gpu: "GPU-1", label: "NVIDIA GeForce RTX 3060 (GPU 1)" }, host)).toEqual({ label: "NVIDIA GeForce RTX 3060 (GPU 1)", detail: "12 GB memory · driver 580.95.05" });
    expect(choiceLine({ id: "nvidia.com/gpu=7", gpu: null, label: "nvidia.com/gpu=7" }, host)).toEqual({ label: "nvidia.com/gpu=7", detail: null });
  });

  it("turns the Run dialog's field into the run spec and back", () => {
    expect([specGpus("none", ["0"]), specGpus("all", []), specGpus("choose", ["0", "1"]), specGpus("choose", [])]).toEqual([null, "all", ["0", "1"], null]);
    expect([fieldOf(undefined), fieldOf("all"), fieldOf(2), fieldOf(["1"])]).toEqual([
      { mode: "none", chosen: [] },
      { mode: "all", chosen: [] },
      { mode: "all", chosen: [] },
      { mode: "choose", chosen: ["1"] },
    ]);
  });

  it("keys a set of containers the same whatever its order", () => {
    expect(idsKey(["b", "a"])).toBe(idsKey(["a", "b"]));
    expect(idsKey(["a", "b"])).not.toBe(idsKey(["a", "c"]));
    expect(idsKey(["ab"])).not.toBe(idsKey(["a", "b"]));
  });

  it("reads a finished Check GPU step as one line of Activity output", () => {
    expect(stepLine({ id: "directx", title: "Look for DirectX 12 where WSL Containers runs", status: "pass", summary: "/dev/dxg is there.", explanation: null, evidence: [], elapsedMs: 167 })).toBe(
      "Passed: Look for DirectX 12 where WSL Containers runs. /dev/dxg is there.",
    );
  });
});
