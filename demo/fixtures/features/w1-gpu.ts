/**
 * GPUs for containers (docs/specs/w1-gpu.md): this computer's GPUs, what each engine can give
 * containers, Check GPU, and GPU use for a container's Stats tab. Without a scenario the demo is
 * the PC this was built on: an AMD Radeon 860M and no NVIDIA GPU, so the WSL engines give DirectX 12
 * and nothing gives CUDA. Rows use the backend's own sentences (src-tauri/src/host/gpu/engines.rs).
 */
import type { EngineKind } from "../../../src/lib/api";
import type { ContainerGpus, EngineGpus, Gpu, GpuCheckReport, GpuCheckStep, GpuHost, GpuReading, GpuSample } from "../../../src/lib/gpus";
import { job, sender, type Args, type Handler } from "../plumbing";
import { addContainer, containerId, defOf, onLinux, onMac, scenario } from "../world";
import { HOUR, MIN } from "../util";

export const scenarios = {
  "w1-gpu-nvidia": "An NVIDIA GeForce RTX 4090 with CUDA in WSL (two NVIDIA GPUs on Linux): every engine gives CUDA, and ollama runs on it with live GPU use.",
  "w1-gpu-amd": "This PC's AMD Radeon 860M and no NVIDIA GPU, with blender given every GPU through DirectX 12: Stats says where to see its use.",
  "w1-gpu-setup": "An NVIDIA GPU, and Docker Engine without NVIDIA's container toolkit: Settings > Engines lists what to do, and DirectX 12 works until then.",
  "w1-gpu-none": "A computer with no GPU, such as a VM: no engine can give containers one.",
  "w1-gpu-old-driver": "An NVIDIA driver older than the CUDA image's: Check GPU warns and says to update it.",
};

const is = (name: string) => scenario === `w1-gpu-${name}`;
const nvidia = is("nvidia") || is("setup") || is("old-driver");
const GIB = 1024 ** 3;

const amd: Gpu = { id: "luid:00000000:00019bff", vendor: "amd", name: "AMD Radeon(TM) 860M Graphics", memoryBytes: 8_534_413_312, sharedBytes: 42_569_744_384, driver: "32.0.31044.1004", integrated: false, index: null, uuid: null };
const rtx4090: Gpu = { id: "GPU-5d5a1b2c-7e41-4c0f-9a8d-3b6e2f1c0d94", vendor: "nvidia", name: "NVIDIA GeForce RTX 4090", memoryBytes: 24 * GIB, sharedBytes: null, driver: is("old-driver") ? "551.86" : "581.57", integrated: false, index: 0, uuid: "GPU-5d5a1b2c-7e41-4c0f-9a8d-3b6e2f1c0d94" };
const rtx3060: Gpu = { id: "GPU-a17c9e02-33d8-4b1e-8f60-5c2d4e9b7a13", vendor: "nvidia", name: "NVIDIA GeForce RTX 3060", memoryBytes: 12 * GIB, sharedBytes: null, driver: "580.95.05", integrated: false, index: 1, uuid: "GPU-a17c9e02-33d8-4b1e-8f60-5c2d4e9b7a13" };
const intel: Gpu = { id: "/dev/dri/renderD128", vendor: "intel", name: "Intel Arc Graphics (Meteor Lake)", memoryBytes: null, sharedBytes: null, driver: "i915", integrated: true, index: null, uuid: null };
const apple: Gpu = { id: "apple:0", vendor: "apple", name: "Apple M3 Pro GPU", memoryBytes: null, sharedBytes: 36 * GIB, driver: null, integrated: true, index: null, uuid: null };

const cuda = is("old-driver") ? "12.4" : "13.0";

function gpus(): Gpu[] {
  if (is("none")) return [];
  if (onMac) return [apple];
  if (onLinux) return nvidia ? [{ ...rtx4090, driver: "580.95.05" }, rtx3060] : [intel];
  return nvidia ? [rtx4090, amd] : [amd];
}

const smi = onLinux ? "/usr/bin/nvidia-smi" : "C:\\Windows\\System32\\nvidia-smi.exe";
const host: GpuHost = {
  gpus: gpus(),
  cuda: nvidia ? cuda : null,
  wslCuda: nvidia && !onLinux && !onMac,
  cdi: onLinux && nvidia ? ["nvidia.com/gpu=0", "nvidia.com/gpu=1", "nvidia.com/gpu=all"] : [],
  renderNodes: onLinux && !is("none") ? ["/dev/dri/renderD128"] : [],
  elapsedMs: nvidia ? 74 : 6,
  notes: [],
  sources: nvidia
    ? [{ command: `${smi} --query-gpu=index,uuid,name,memory.total,driver_version,pci.bus_id --format=csv,noheader,nounits`, output: gpus().filter((g) => g.vendor === "nvidia").map((g) => `${g.index}, ${g.uuid}, ${g.name}, ${Math.round((g.memoryBytes ?? 0) / 1024 / 1024)}, ${g.driver}, 00000000:0${(g.index ?? 0) + 1}:00.0`).join("\n") }]
    : [],
};

const named = (list: Gpu[]) => {
  const names = list.map((g) => `the ${g.name}`);
  return names.length <= 1 ? (names[0] ?? "no GPU") : `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
};
const nvidiaGpus = host.gpus.filter((g) => g.vendor === "nvidia");
const WSL_ONE_GPU = "On WSL a container that gets a GPU sees every GPU, through one device. To use one, set CUDA_VISIBLE_DEVICES in the container.";
const CUDA_PLAN = { kind: "cuda" as const, image: "docker.io/nvidia/cuda@sha256:b382332b575435b081b805b15b3aa1779a350a4e513f4d0449b4d7ad098e94ff", shown: "nvidia/cuda:12.8.2-base-ubuntu24.04", bytes: 34_792_394, present: false };
/** Whether each engine has pulled the CUDA image, so a second Check GPU doesn't ask again. */
const pulled = new Set<EngineKind>();

const base = (engine: EngineKind, name: string): EngineGpus => ({
  engine,
  name,
  state: "ready",
  summary: "",
  apis: [],
  all: false,
  driver: null,
  choices: [],
  chooseNote: null,
  notes: [],
  checklist: [],
  check: { kind: "none", reason: "" },
});

function stopped(engine: EngineKind, name: string, reason: string): EngineGpus {
  const summary = `${reason} Start it to see what it can do with this computer's GPUs.`;
  return { ...base(engine, name), state: "notRunning", summary, check: { kind: "none", reason: summary } };
}

function noGpu(engine: EngineKind, name: string, summary: string): EngineGpus {
  return { ...base(engine, name), state: "noGpu", summary, check: { kind: "none", reason: summary } };
}

const cudaPlan = (engine: EngineKind) => ({ ...CUDA_PLAN, present: pulled.has(engine) });

function wslc(): EngineGpus {
  const name = "WSL Containers";
  if (!host.gpus.length) return noGpu("wslc", name, "WSL has no GPU to give containers on this PC.");
  const row: EngineGpus = { ...base("wslc", name), all: true, chooseNote: "WSL Containers gives a container every GPU or none." };
  if (nvidiaGpus.length && host.wslCuda) return { ...row, summary: `Containers get every GPU with --gpus all: CUDA on ${named(nvidiaGpus)}, and DirectX 12 on all of them.`, apis: ["cuda", "directx"], check: cudaPlan("wslc") };
  return { ...row, summary: `Containers get ${named(host.gpus)} through DirectX 12 with --gpus all. CUDA needs an NVIDIA GPU.`, apis: ["directx"], check: { kind: "directx" } };
}

function docker(): EngineGpus {
  if (onMac) {
    const summary = "Docker runs containers in a Linux VM on a Mac, and the VM has no GPU. Podman machines on krunkit can give containers this Mac's GPU.";
    return { ...base("docker", "Docker Engine"), state: "unsupported", summary, check: { kind: "none", reason: summary } };
  }
  const name = onLinux ? "Docker Engine" : "Docker Engine in Ubuntu-24.04";
  const inDistro = onLinux ? "" : " in Ubuntu-24.04";
  if (!host.gpus.length) return noGpu("docker", name, "This computer has no GPU Docker can give containers.");
  if (is("setup")) {
    return {
      ...base("docker", name),
      state: "setup",
      summary: `This computer has ${named(nvidiaGpus)}, and Docker Engine needs NVIDIA's container toolkit${inDistro} to give it to containers.`,
      apis: onLinux ? [] : ["directx"],
      all: !onLinux,
      driver: onLinux ? null : "directx",
      notes: onLinux ? [] : ["Until then, All gives containers DirectX 12 through /dev/dxg."],
      checklist: [
        { id: "driver", title: "NVIDIA's driver", done: true, detail: `nvidia-smi sees ${named(nvidiaGpus)}.`, command: null },
        { id: "toolkit", title: `Install NVIDIA's container toolkit${inDistro}`, done: false, detail: "Follow NVIDIA's install guide for your distribution: https://docs.nvidia.com/datacenter/cloud-native/container-toolkit/latest/install-guide.html", command: null },
        { id: "runtime", title: "Let Docker use it", done: false, detail: "Adds NVIDIA's runtime to Docker's daemon.json.", command: "sudo nvidia-ctk runtime configure --runtime=docker" },
        { id: "restart", title: "Restart Docker", done: false, detail: "Docker reads the new runtime when it starts.", command: "sudo systemctl restart docker" },
      ],
      check: cudaPlan("docker"),
    };
  }
  if (nvidiaGpus.length) {
    return {
      ...base("docker", name),
      summary: `Containers get ${named(nvidiaGpus)} through NVIDIA's container toolkit, with CUDA.`,
      apis: onLinux ? ["cuda"] : ["cuda", "directx"],
      all: true,
      driver: "nvidia",
      choices: onLinux ? nvidiaGpus.map((g) => ({ id: String(g.index), gpu: g.id, label: `${g.name} (GPU ${g.index})` })) : [],
      chooseNote: onLinux ? null : WSL_ONE_GPU,
      check: cudaPlan("docker"),
    };
  }
  if (onLinux) {
    const summary = `Containers get ${named(host.gpus)} through /dev/dri, for VA-API, Vulkan and OpenGL.`;
    return { ...base("docker", name), summary, apis: ["dri"], all: true, driver: "dri", check: { kind: "none", reason: "Check GPU runs nvidia-smi, which needs an NVIDIA GPU." } };
  }
  return {
    ...base("docker", name),
    summary: `Docker passes GPUs with NVIDIA's container toolkit, which needs an NVIDIA GPU. Containers get ${named(host.gpus)} through DirectX 12 instead: /dev/dxg and WSL's Direct3D 12 libraries.`,
    apis: ["directx"],
    all: true,
    driver: "directx",
    chooseNote: "On WSL a container that gets a GPU sees every GPU, through one device.",
    check: { kind: "directx" },
  };
}

function podman(): EngineGpus {
  if (onMac) return stopped("podman", "Podman", "podman-machine-default is stopped.");
  if (!onLinux) return stopped("podman", "Podman", "podman-machine-default is stopped.");
  if (!host.gpus.length) return noGpu("podman", "Podman", "This computer has no GPU Podman can give containers.");
  if (nvidiaGpus.length) {
    return {
      ...base("podman", "Podman"),
      summary: `Containers get ${named(nvidiaGpus)} through CDI, with CUDA.`,
      apis: ["cuda"],
      all: true,
      driver: "cdi",
      choices: nvidiaGpus.map((g) => ({ id: `nvidia.com/gpu=${g.index}`, gpu: g.id, label: `${g.name} (nvidia.com/gpu=${g.index})` })),
      check: cudaPlan("podman"),
    };
  }
  const summary = `Containers get ${named(host.gpus)} through /dev/dri, for VA-API, Vulkan and OpenGL.`;
  return { ...base("podman", "Podman"), summary, apis: ["dri"], all: true, driver: "dri", check: { kind: "none", reason: "Check GPU runs nvidia-smi, which needs an NVIDIA GPU." } };
}

function appleRow(): EngineGpus {
  const summary = "Apple containers each run in their own VM, and Apple's Virtualization framework gives Linux VMs no GPU.";
  return { ...base("apple", "Apple Containers"), state: "unsupported", summary, check: { kind: "none", reason: summary } };
}

function windowsRow(): EngineGpus {
  const name = "Windows Containers";
  if (!host.gpus.length) return noGpu("windows", name, "Windows has no GPU to give containers on this PC.");
  const summary = `Containers with process isolation get ${named(host.gpus)} through DirectX, with the GPU's device class. Containers with Hyper-V isolation get none.`;
  return {
    ...base("windows", name),
    summary,
    apis: ["directx"],
    all: true,
    driver: "directx",
    chooseNote: "Windows containers reach every GPU through DirectX's device class, or none, so they can't take a list or a count. Choose All.",
    check: { kind: "none", reason: "Check GPU runs a Linux image, so it can't check Windows containers. Run your own Windows image with All GPUs to try it." },
  };
}

function status(engine: EngineKind): EngineGpus {
  switch (engine) {
    case "wslc":
      return wslc();
    case "docker":
      return docker();
    case "podman":
      return podman();
    case "apple":
      return appleRow();
    case "windows":
      return windowsRow();
  }
}

// ───────────── A container with a GPU ─────────────

const ollama = "ollama";
if (nvidia && !onMac) {
  addContainer({
    name: ollama,
    image: "ollama/ollama:0.12.3",
    command: "/bin/ollama serve",
    state: "running",
    health: null,
    upFor: 2 * HOUR + 14 * MIN,
    createdAgo: 2 * HOUR + 15 * MIN,
    ports: [{ hostIp: "127.0.0.1", hostPort: 11434, containerPort: 11434, protocol: "tcp" }],
    project: null,
    service: null,
    networks: ["bridge"],
    ips: { bridge: "172.17.0.5" },
    env: ["OLLAMA_HOST=0.0.0.0:11434", "OLLAMA_KEEP_ALIVE=24h"],
    mounts: [{ type: "volume", name: "ollama-models", source: "/var/lib/docker/volumes/ollama-models/_data", target: "/root/.ollama", rw: true }],
    restart: "unless-stopped",
    cpu: 6.5,
    mem: 2_340_000_000,
    limit: 33_554_432_000,
    pids: 23,
    // Started with --gpus all on WSL Containers, whose inspect doesn't record it.
    gpus: { driver: onLinux || onMac ? "nvidia" : null },
  });
}
if (is("amd")) {
  addContainer({
    name: "blender",
    image: "linuxserver/blender:4.5.3",
    command: "/init",
    state: "running",
    health: null,
    upFor: 41 * MIN,
    createdAgo: 42 * MIN,
    ports: [{ hostIp: "127.0.0.1", hostPort: 3010, containerPort: 3000, protocol: "tcp" }],
    project: null,
    service: null,
    networks: ["bridge"],
    ips: { bridge: "172.17.0.6" },
    env: ["PUID=1000", "PGID=1000", "GALLIUM_DRIVER=d3d12", "LD_LIBRARY_PATH=/usr/lib/wsl/lib"],
    mounts: [{ type: "volume", name: "blender-config", source: "/var/lib/docker/volumes/blender-config/_data", target: "/config", rw: true }],
    restart: "unless-stopped",
    cpu: 9.2,
    mem: 1_180_000_000,
    limit: 33_554_432_000,
    pids: 61,
    gpus: { driver: null },
  });
}

function containersGpus(args: Args): ContainerGpus[] {
  const ids = (args.ids as string[]) ?? [];
  return ids.flatMap((id) => {
    const def = defOf(id);
    if (!def?.gpus) return [];
    return [{ id: containerId(def.name), gpus: def.gpus.ids ?? "all", driver: def.gpus.driver }];
  });
}

// ───────────── GPU use ─────────────

const started = Date.now();
function sample(args: Args): GpuSample {
  const listed = nvidiaGpus;
  if (!listed.length) return { gpus: [], unavailable: "Quayside reads GPU use with nvidia-smi, which comes with NVIDIA's driver. This computer doesn't have it." };
  const wanted = ((args.ids as string[]) ?? []).map((w) => w.split("=").pop()!);
  const t = (Date.now() - started) / 1000;
  const readings: GpuReading[] = listed.map((g, i) => {
    const busy = i === 0 ? 58 + Math.sin(t / 5) * 24 + Math.sin(t / 1.7) * 9 : 3 + Math.abs(Math.sin(t / 11)) * 4;
    const used = i === 0 ? 9.6 * GIB + Math.sin(t / 23) * 0.4 * GIB : 0.4 * GIB;
    return {
      index: g.index ?? i,
      uuid: g.uuid,
      name: g.name,
      utilization: Math.round(Math.min(100, Math.max(0, busy))),
      memoryUsedBytes: Math.round(used),
      memoryTotalBytes: g.memoryBytes,
      temperatureC: i === 0 ? Math.round(58 + busy / 8) : 34,
      powerW: i === 0 ? Math.round(110 + busy * 2.6) : 17,
    };
  });
  return { gpus: wanted.length ? readings.filter((r) => wanted.includes(String(r.index)) || wanted.includes(r.uuid ?? "") || wanted.includes("all")) : readings, unavailable: null };
}

// ───────────── Check GPU ─────────────

const pending = (id: string, title: string): GpuCheckStep => ({ id, title, status: "pending", summary: "", explanation: null, evidence: [], elapsedMs: null });

function gpuLine(): string {
  return host.gpus.map((g) => (g.integrated ? `${g.name} (integrated)` : g.memoryBytes ? `${g.name} (${Math.round(g.memoryBytes / GIB)} GB)` : g.name)).join(", ");
}

const cliOf = (engine: EngineKind) => (engine === "wslc" ? "wslc" : engine === "podman" ? "podman" : "docker");

function gpuFlags(row: EngineGpus): string {
  if (row.engine === "wslc") return "--gpus all";
  if (row.driver === "cdi" || row.engine === "podman") return "--device nvidia.com/gpu=all";
  if (row.driver === "directx") return "--device /dev/dxg --volume /usr/lib/wsl:/usr/lib/wsl:ro";
  return "--gpus all";
}

function smiOutput(): string {
  const driver = nvidiaGpus[0]?.driver ?? "";
  const list = nvidiaGpus.map((g) => `GPU ${g.index}: ${g.name} (UUID: ${g.uuid})`).join("\n");
  return `${list}\n+-----------------------------------------------------------------------------------------+\n| NVIDIA-SMI 580.95.02              Driver Version: ${driver}         CUDA Version: ${cuda}     |\n+-----------------------------------------+------------------------+----------------------+`;
}

function check(args: Args): Promise<GpuCheckReport> {
  const engine = args.engine as EngineKind;
  const row = status(engine);
  const send = sender<GpuCheckReport>(args.onReport);
  const plan = row.check;
  const steps = [pending("gpus", "Find this computer's GPUs"), pending("engine", `See what ${row.name} can give containers`)];
  if (plan.kind === "cuda") {
    if (!plan.present) steps.push(pending("pull", `Pull ${plan.shown} (35 MB)`));
    steps.push(pending("run", "Run nvidia-smi in a container"));
  } else if (plan.kind === "directx") {
    steps.push(pending("directx", `Look for DirectX 12 where ${row.name} runs`));
  }
  const report: GpuCheckReport = { engine, name: row.name, startedMs: Date.now(), steps, verdict: null, cuda: null };
  const find = (id: string) => report.steps.find((s) => s.id === id)!;
  const set = (id: string, change: Partial<GpuCheckStep>) => Object.assign(find(id), change);
  const publish = () => send(JSON.parse(JSON.stringify(report)) as GpuCheckReport);
  const skipRest = (why: string) => report.steps.filter((s) => s.status === "pending" || s.status === "running").forEach((s) => Object.assign(s, { status: "skipped", summary: why }));

  if (plan.kind === "cuda" && !plan.present && !args.allowPull) {
    return Promise.reject({ code: "invalidInput", message: `Quayside needs to pull ${plan.shown} (35 MB) to check.`, detail: null });
  }

  const beats: (() => void)[] = [
    () => {
      set("gpus", host.gpus.length ? { status: "pass", summary: gpuLine(), elapsedMs: host.elapsedMs, evidence: host.sources.map((s) => ({ ...s })) } : { status: "fail", summary: "No GPU found.", explanation: "Neither DXGI, nvidia-smi nor /dev/dri found a GPU containers could use.", elapsedMs: host.elapsedMs });
      set("engine", { status: "running" });
    },
    () => {
      const stop = row.state !== "ready" && !(row.state === "setup" && plan.kind !== "cuda");
      set("engine", { status: row.state === "ready" ? "pass" : row.state === "setup" ? "warn" : "fail", summary: row.summary, explanation: row.notes.length ? row.notes.join(" ") : null });
      if (stop) {
        skipRest("Not run.");
        report.verdict =
          row.state === "setup"
            ? { status: "fail", summary: `${row.name} needs NVIDIA's container toolkit first.`, fix: "Settings > Engines > GPUs lists the steps. Check again when they're done.", snippet: null }
            : row.state === "notRunning"
              ? { status: "fail", summary: `${row.name} isn't running.`, fix: `Start ${row.name} and check again.`, snippet: null }
              : { status: "fail", summary: row.state === "noGpu" ? "This computer has no GPU containers can use." : row.summary, fix: null, snippet: null };
        return;
      }
      if (plan.kind === "cuda") set(plan.present ? "run" : "pull", { status: "running" });
      else if (plan.kind === "directx") set("directx", { status: "running" });
    },
  ];
  if (plan.kind === "cuda" && !plan.present) {
    beats.push(() => {
      if (report.verdict) return;
      pulled.add(engine);
      set("pull", { status: "pass", summary: `Pulled ${plan.shown}, pinned by its digest.`, elapsedMs: 4_812, evidence: [{ command: `${cliOf(engine)} pull ${plan.image}`, output: `Status: Downloaded newer image for nvidia/cuda@sha256:b382332b575435b081b805b15b3aa1779a350a4e513f4d0449b4d7ad098e94ff` }] });
      set("run", { status: "running" });
    });
  }
  if (plan.kind === "cuda") {
    beats.push(() => {
      if (report.verdict) return;
      const names = nvidiaGpus.map((g) => g.name);
      const driver = nvidiaGpus[0]?.driver ?? null;
      set("run", {
        status: "pass",
        summary: `nvidia-smi sees ${names.join(", ")}, driver ${driver}, CUDA ${cuda}.`,
        elapsedMs: 1_642,
        evidence: [{ command: `${cliOf(engine)} run --rm ${gpuFlags(row)} --env NVIDIA_DISABLE_REQUIRE=1 ${plan.shown} sh -c 'PATH="$PATH:/usr/lib/wsl/lib"; nvidia-smi -L && nvidia-smi'`, output: smiOutput() }],
      });
      report.cuda = { driver, cuda, gpus: names };
      const snippet = `${cliOf(engine)} run --rm ${gpuFlags(row)} ${plan.shown} nvidia-smi`;
      report.verdict = is("old-driver")
        ? { status: "warn", summary: `CUDA works on ${row.name}: ${names.join(", ")}. The driver supports CUDA ${cuda}, older than images built for CUDA 12.8 need.`, fix: "Update NVIDIA's driver to run current CUDA images.", snippet }
        : { status: "pass", summary: `CUDA works on ${row.name}: ${names.join(", ")}, CUDA ${cuda}.`, fix: null, snippet };
    });
  } else if (plan.kind === "directx") {
    beats.push(() => {
      if (report.verdict) return;
      const probe = engine === "wslc" ? "wslc system session run sh -c 'ls -l /dev/dxg; ls /usr/lib/wsl/lib'" : engine === "podman" ? "podman machine ssh podman-machine-default 'ls -l /dev/dxg; ls /usr/lib/wsl/lib'" : "wsl -d Ubuntu-24.04 --exec sh -c 'ls -l /dev/dxg; ls /usr/lib/wsl/lib'";
      set("directx", {
        status: "pass",
        summary: "/dev/dxg and WSL's Direct3D 12 libraries are there: libd3d12.so, libd3d12core.so, libdxcore.so.",
        elapsedMs: 167,
        evidence: [{ command: probe, output: "crw-rw-rw- 1 root root 10, 258 Dec 17 01:58 /dev/dxg\nlibd3d12.so\nlibd3d12core.so\nlibdxcore.so" }],
      });
      report.verdict = {
        status: "pass",
        summary: `DirectX 12 works on ${row.name}: containers get ${named(host.gpus)} through /dev/dxg.`,
        fix: nvidiaGpus.length ? null : "Apps built for DirectML, or for Mesa's D3D12 driver (OpenGL 4.6, and Vulkan through Dozen), can use it. CUDA needs an NVIDIA GPU.",
        snippet: engine === "wslc" ? "wslc run --rm --gpus all ubuntu:24.04 ls -l /dev/dxg" : `${cliOf(engine)} run --rm --device /dev/dxg --volume /usr/lib/wsl:/usr/lib/wsl:ro ubuntu:24.04 ls -l /dev/dxg`,
      };
    });
  } else {
    beats.push(() => {
      if (report.verdict) return;
      report.verdict = { status: "pass", summary: row.summary, fix: plan.reason || null, snippet: null };
    });
  }
  publish();
  return job<GpuCheckReport>(args.jobId as string | undefined, (resolve) => {
    let i = 0;
    const timer = window.setInterval(() => {
      if (i < beats.length && !report.verdict) {
        beats[i++]();
        publish();
        return;
      }
      window.clearInterval(timer);
      resolve(JSON.parse(JSON.stringify(report)) as GpuCheckReport);
    }, 450);
    return () => {
      window.clearInterval(timer);
      // Only a cancelled check has steps left to mark.
      if (!report.verdict && report.steps.some((s) => s.status === "pending" || s.status === "running")) {
        skipRest("Cancelled.");
        publish();
      }
    };
  });
}

export const handlers: Record<string, Handler> = {
  gpu_host: () => structuredClone(host),
  gpu_engine: (args) => status(args.engine as EngineKind),
  gpu_sample: sample,
  containers_gpus: containersGpus,
  gpu_check: check,
};
