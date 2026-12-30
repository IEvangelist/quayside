// GPUs for containers (docs/specs/w1-gpu.md): flows over the demo, and the states the accessibility
// audit visits. Scenarios come from demo/fixtures/features/w1-gpu.ts; without one, the demo is a PC
// like the one this was built on, with an AMD Radeon 860M and no NVIDIA GPU.
import { axeFor } from "../lib/demo.mjs";

const ENGINES = "#/settings?section=engines";
const IMAGE = "#/images/nginx%3A1.29-alpine";
const at = (scenario, route) => `?scenario=w1-gpu-${scenario}${route}`;
const gpuRows = { role: "list", name: "What each engine can give containers" };
const dialog = { role: "dialog" };
// GPUs wait under the Run dialog's More Options until a container has some.
const MORE = { role: "button", name: /^More Options/ };
const openRun = [{ wait: 600 }, { click: { role: "button", name: /^Run/ } }, { wait: 400 }, { click: MORE }];
const checked = (name) => ({ expect: { role: "radio", name, exact: true, within: { role: "radiogroup", name: "GPUs" } }, state: "checked" });

/** Whether a target is partly under a pinned header or partly scrolled out of its pane, as in e2e/a11y-demo.mjs. */
const clipped = (page, selector) =>
  page.evaluate((sel) => {
    const el = document.querySelector(sel);
    if (!el) return false;
    const r = el.getBoundingClientRect();
    for (let p = el.parentElement; p; p = p.parentElement) {
      if (!/auto|scroll/.test(getComputedStyle(p).overflowY)) continue;
      const c = p.getBoundingClientRect();
      if (r.top < c.top || r.bottom > c.bottom) return true;
      break;
    }
    return [...document.querySelectorAll("main *")].some((s) => {
      if (getComputedStyle(s).position !== "sticky" || s.contains(el)) return false;
      const h = s.getBoundingClientRect();
      return r.top < h.bottom && r.bottom > h.top && r.left < h.right && r.right > h.left;
    });
  }, selector);

/**
 * axe on part of a scrolled page at the smallest window. axe calls a button that's partly under
 * the pinned header, or partly past the bottom of its pane, obscured; that's where the page is
 * scrolled to, not a small target, so those are left out, as the audit does. Toasts, such as an
 * engine's update notice, come and go on their own, so they're hidden first.
 */
const axeScrolled = (include) => ({
  title: `axe on "${include}"`,
  run: async ({ page }) => {
    await page.addStyleTag({ content: ".toast-region { display: none !important; }" });
    const { violations } = await axeFor(page).include(include).analyze();
    const problems = [];
    for (const v of violations) {
      for (const n of v.nodes) {
        if (v.id === "target-size" && /obscured/.test(n.failureSummary ?? "") && (await clipped(page, n.target[0]))) continue;
        problems.push(`- ${v.id} (${v.impact}): ${n.target.join(" ")}: ${(n.failureSummary ?? v.help).split("\n").slice(1, 2).join(" ").trim()}`);
      }
    }
    if (problems.length) throw new Error(`axe found ${problems.length} problem${problems.length === 1 ? "" : "s"}:\n${problems.join("\n")}`);
  },
});

/** Extra routes for e2e/a11y-demo.mjs. `--only settings-engines-gpus` runs the Settings ones. */
export const a11y = [
  { id: "settings-engines-gpus", route: ENGINES },
  { id: "settings-engines-gpus-checked", route: ENGINES, steps: [{ wait: 800 }, { click: { role: "button", name: "Check GPU" } }, { wait: 2600 }], probe: ".gpu-check" },
  { id: "settings-engines-gpus-nvidia", route: at("nvidia", ENGINES) },
  { id: "settings-engines-gpus-setup", route: at("setup", ENGINES) },
  { id: "settings-engines-gpus-none", route: at("none", ENGINES) },
  { id: "settings-engines-gpus-mac", route: `?os=mac${ENGINES}` },
  { id: "settings-engines-gpus-linux", route: `?os=linux&scenario=w1-gpu-nvidia${ENGINES}` },
  { id: "run-dialog-gpus", route: at("nvidia", IMAGE), steps: openRun, probe: "[data-section=gpus]" },
  { id: "run-dialog-gpus-choose", route: `?os=linux&scenario=w1-gpu-nvidia${IMAGE}`, steps: [...openRun, { click: { role: "radio", name: "Choose" } }, { wait: 300 }], probe: ".gpu-choices" },
  { id: "container-stats-gpu", route: at("nvidia", "#/containers/ollama?tab=stats"), steps: [{ wait: 2500 }], probe: ".gpu-stats" },
  { id: "container-stats-gpu-amd", route: at("amd", "#/containers/blender?tab=stats"), steps: [{ wait: 1500 }], probe: ".gpu-stats" },
  { id: "containers-gpu-chip", route: at("nvidia", "#/containers"), steps: [{ wait: 1500 }], probe: ".gpu-chip" },
];

export const flows = [
  {
    id: "gpus-run-with-every-gpu",
    title: "Give a new container every GPU on a PC without NVIDIA: WSL Containers says it's DirectX 12, then runs it with --gpus all",
    route: IMAGE,
    steps: [
      { click: { role: "button", name: /^Run/ } },
      { click: MORE },
      { waitFor: { within: dialog, text: "Containers get the AMD Radeon(TM) 860M Graphics through DirectX 12 with --gpus all. CUDA needs an NVIDIA GPU." } },
      checked("None"),
      { expect: { role: "radio", name: "Choose", within: { role: "radiogroup", name: "GPUs" } }, count: 0 },
      { expect: { within: dialog, text: "WSL Containers gives a container every GPU or none." } },
      { click: { role: "radio", name: "All", exact: true } },
      checked("All"),
      { shot: "run-dialog" },
      { click: { role: "button", name: "Run Container" } },
      { expectIpc: { cmd: "container_run", args: { engine: "wslc", spec: (s) => s.gpus === "all" && s.gpuDriver === null } } },
    ],
  },
  {
    id: "gpus-check-directx",
    title: "Check GPU on a PC without NVIDIA proves DirectX 12 where WSL Containers runs, and pulls nothing",
    route: ENGINES,
    steps: [
      { waitFor: { within: gpuRows, text: "Containers get the AMD Radeon(TM) 860M Graphics through DirectX 12" } },
      { expect: { role: "list", name: "This computer's GPUs", text: "AMD Radeon(TM) 860M Graphics · 7.9 GB memory · driver 32.0.31044.1004" } },
      { expect: { role: "button", name: /Pull and Check/ }, count: 0 },
      { expect: { within: gpuRows, text: "podman-machine-default is stopped. Start it to see what it can do with this computer's GPUs." } },
      { click: { role: "button", name: "Check GPU", nth: 0 } },
      { expectIpc: { cmd: "gpu_check", args: { engine: "wslc", allowPull: false } } },
      { expect: { role: "button", name: "Cancel" } },
      { waitFor: { within: gpuRows, text: "DirectX 12 works on WSL Containers: containers get the AMD Radeon(TM) 860M Graphics through /dev/dxg." } },
      { expect: { role: "listitem", within: { role: "list", name: "Steps checking GPUs on WSL Containers" } }, count: 3 },
      { expect: { within: gpuRows, text: "CUDA needs an NVIDIA GPU." } },
      { expect: { within: gpuRows, text: "wslc run --rm --gpus all ubuntu:24.04 ls -l /dev/dxg" } },
      { expectIpc: { cmd: "image_pull", count: 0 } },
      { shot: "checked" },
      { axe: { include: ".gpu-settings" } },
    ],
  },
  {
    id: "gpus-nvidia-pull-consent",
    title: "With an NVIDIA GPU, see the CUDA image's size first, then pull it and check CUDA on WSL Containers",
    route: ENGINES,
    scenario: "w1-gpu-nvidia",
    steps: [
      { waitFor: { within: gpuRows, text: "CUDA on the NVIDIA GeForce RTX 4090" } },
      { expect: { role: "list", name: "This computer's GPUs", text: "NVIDIA GeForce RTX 4090 · 24 GB memory · driver 581.57" } },
      { expect: { text: "NVIDIA's driver supports CUDA 13.0." } },
      { expect: { within: gpuRows, text: "Check GPU pulls nvidia/cuda:12.8.2-base-ubuntu24.04 (35 MB) from Docker Hub, then runs nvidia-smi in it." } },
      { expectIpc: { cmd: "gpu_check", count: 0 } },
      { click: { role: "button", name: "Pull and Check (35 MB)", nth: 0 } },
      { expectIpc: { cmd: "gpu_check", args: { engine: "wslc", allowPull: true } } },
      { waitFor: { within: gpuRows, text: "CUDA works on WSL Containers: NVIDIA GeForce RTX 4090, CUDA 13.0." } },
      { expect: { within: gpuRows, text: "Pulled nvidia/cuda:12.8.2-base-ubuntu24.04, pinned by its digest." } },
      { expect: { within: gpuRows, text: "NVIDIA driver 581.57" } },
      // Pulled once, it checks without asking again.
      { expect: { role: "button", name: "Check GPU", nth: 0 } },
      { shot: "cuda" },
    ],
  },
  {
    id: "gpus-container-stats",
    title: "See a container's GPU on its row and its facts, then its GPU use on Stats, sampled only while that tab is open",
    route: "#/containers",
    scenario: "w1-gpu-nvidia",
    steps: [
      { waitFor: ".gpu-chip" },
      { expect: ".gpu-chip", count: 1 },
      { expect: { css: ".gpu-chip", text: "Every GPU, with CUDA and DirectX 12." } },
      { click: { role: "link", name: "ollama" } },
      { expectUrl: /#\/containers\// },
      { waitFor: { text: "Every GPU · CUDA and DirectX 12" } },
      { click: { role: "tab", name: "Stats" } },
      { waitFor: { role: "region", name: "GPU use" } },
      { waitFor: { within: { role: "region", name: "GPU use" }, text: "GPU 0 use" } },
      { expect: { within: { role: "region", name: "GPU use" }, text: "of 24 GB" } },
      { expect: { within: { role: "region", name: "GPU use" }, text: "sampled every 2 seconds while this tab is open" } },
      { wait: 2500 },
      { expectIpc: { cmd: "gpu_sample" } },
      { shot: "stats" },
      { click: { role: "tab", name: "Logs" } },
      { wait: 600 },
      // From here on, with the Stats tab closed, nothing reads the GPU.
      { run: () => {}, title: "Let the Logs tab settle" },
      { wait: 4500 },
      { expectIpc: { cmd: "gpu_sample", count: 0 } },
    ],
  },
  {
    id: "gpus-stats-without-nvidia",
    title: "A container on this PC's AMD GPU: Stats says where to see GPU use and reads nothing",
    route: "#/containers/blender?tab=stats",
    scenario: "w1-gpu-amd",
    steps: [
      { waitFor: { role: "region", name: "GPU use" } },
      { expect: { within: { role: "region", name: "GPU use" }, text: "blender has every GPU, with DirectX 12." } },
      { expect: { within: { role: "region", name: "GPU use" }, text: "Task Manager shows it under Performance > GPU." } },
      { wait: 2500 },
      { expectIpc: { cmd: "gpu_sample", count: 0 } },
    ],
  },
  {
    id: "gpus-edit-keeps-or-removes",
    title: "Edit a container with GPUs: the GPUs field starts at All, and choosing None recreates it without them",
    route: "#/containers/ollama",
    scenario: "w1-gpu-nvidia",
    steps: [
      { waitFor: { text: "Every GPU · CUDA and DirectX 12" } },
      { click: { role: "button", name: "Edit GPUs" } },
      checked("All"),
      { click: { role: "radio", name: "None", exact: true } },
      { click: { role: "button", name: "Apply Changes" } },
      { expectIpc: { cmd: "container_recreate", args: { next: (n) => n.gpus === null, previous: (p) => p.gpus === "all" } } },
    ],
  },
  {
    id: "gpus-setup-checklist",
    title: "Docker Engine without NVIDIA's toolkit: its row lists the steps with commands to copy, and Check GPU stops before pulling",
    route: ENGINES,
    scenario: "w1-gpu-setup",
    steps: [
      { waitFor: { within: gpuRows, text: "Needs setup" } },
      { expect: { role: "list", name: "Set up GPUs for Docker Engine in Ubuntu-24.04" } },
      { expect: { role: "listitem", within: { role: "list", name: "Set up GPUs for Docker Engine in Ubuntu-24.04" } }, count: 4 },
      { expect: { within: gpuRows, text: "sudo nvidia-ctk runtime configure --runtime=docker" } },
      { expect: { role: "button", name: "Copy: Let Docker use it" } },
      { expect: { within: gpuRows, text: "Until then, All gives containers DirectX 12 through /dev/dxg." } },
      { shot: "setup" },
      // The row's refresh asks again with its own name, apart from the network row's "Check <engine> again".
      { click: { role: "button", name: "Check GPUs on Docker Engine in Ubuntu-24.04 again" } },
      { expectIpc: { cmd: "gpu_engine", args: { engine: "docker", refresh: true } } },
      { waitFor: { within: gpuRows, text: "Needs setup" } },
      { click: { role: "button", name: "Pull and Check (35 MB)", nth: 1 } },
      { expectIpc: { cmd: "gpu_check", args: { engine: "docker" } } },
      { waitFor: { within: gpuRows, text: "Docker Engine in Ubuntu-24.04 needs NVIDIA's container toolkit first." } },
      { expect: { within: gpuRows, text: "Settings > Engines > GPUs lists the steps." } },
      { expect: { within: gpuRows, text: "Pulled nvidia/cuda" }, count: 0 },
    ],
  },
  {
    id: "gpus-old-driver",
    title: "An NVIDIA driver older than the CUDA image's: Check GPU warns and says to update it",
    route: ENGINES,
    scenario: "w1-gpu-old-driver",
    steps: [
      { click: { role: "button", name: "Pull and Check (35 MB)", nth: 0 } },
      { waitFor: { within: gpuRows, text: "The driver supports CUDA 12.4, older than images built for CUDA 12.8 need." } },
      { expect: { within: gpuRows, text: "Update NVIDIA's driver to run current CUDA images." } },
    ],
  },
  {
    id: "gpus-cancel-check",
    title: "Cancel a running Check GPU",
    route: ENGINES,
    scenario: "w1-gpu-nvidia",
    steps: [
      { click: { role: "button", name: "Pull and Check (35 MB)", nth: 0 } },
      { click: { role: "button", name: "Cancel", exact: true } },
      { expectIpc: { cmd: "job_cancel" } },
      { waitFor: { within: gpuRows, text: "Check GPU was cancelled." } },
      { expect: { role: "button", name: "Pull and Check (35 MB)", nth: 0 } },
    ],
  },
  {
    id: "gpus-no-gpu",
    title: "A computer with no GPU: the Run dialog won't offer one and says why",
    route: IMAGE,
    scenario: "w1-gpu-none",
    steps: [
      { click: { role: "button", name: /^Run/ } },
      { click: MORE },
      { waitFor: { within: dialog, text: "WSL has no GPU to give containers on this PC." } },
      { expect: { role: "radio", name: "All", exact: true }, state: "disabled" },
      { go: ENGINES },
      { waitFor: { within: gpuRows, text: "No GPU" } },
      { expect: { text: "Quayside found no GPU on this computer." } },
    ],
  },
  {
    id: "gpus-mac-unsupported",
    title: "On a Mac, Apple's containers and Docker can't give containers a GPU, and say why",
    route: ENGINES,
    os: "mac",
    steps: [
      { waitFor: { within: gpuRows, text: "Apple's Virtualization framework gives Linux VMs no GPU." } },
      { expect: { within: gpuRows, text: "Docker runs containers in a Linux VM on a Mac, and the VM has no GPU." } },
      { expect: { within: gpuRows, text: "Not supported" } },
      { expect: { role: "list", name: "This computer's GPUs", text: "Apple M3 Pro GPU" } },
      { go: IMAGE },
      { click: { role: "button", name: /^Run/ } },
      { click: MORE },
      { waitFor: { within: dialog, text: "Apple containers each run in their own VM" } },
      { expect: { role: "radio", name: "All", exact: true }, state: "disabled" },
    ],
  },
  {
    id: "gpus-linux-choose",
    title: "On Linux with two NVIDIA GPUs, choose one for a new container",
    route: IMAGE,
    scenario: "w1-gpu-nvidia",
    os: "linux",
    steps: [
      { click: { role: "button", name: /^Run/ } },
      { click: MORE },
      { waitFor: { role: "radio", name: "Choose" } },
      { click: { role: "radio", name: "Choose" } },
      { expect: { role: "checkbox", within: { role: "group", name: "GPUs to give the container" } }, count: 2 },
      { expect: { within: { role: "group", name: "GPUs to give the container" }, text: "12 GB memory · driver 580.95.05" } },
      { click: { role: "button", name: "Run Container" } },
      { expect: { role: "alert", text: "Choose at least one GPU, or None." } },
      { expectIpc: { cmd: "container_run", count: 0 } },
      { click: { text: "NVIDIA GeForce RTX 3060 (GPU 1)" } },
      { expect: { role: "checkbox", name: /RTX 3060/ }, state: "checked" },
      { shot: "choose" },
      { click: { role: "button", name: "Run Container" } },
      { expectIpc: { cmd: "container_run", args: { engine: "docker", spec: (s) => JSON.stringify(s.gpus) === '["1"]' && s.gpuDriver === "nvidia" } } },
    ],
  },
  {
    id: "gpus-small-window-dark",
    title: "The GPUs row, the Run dialog's field and GPU charts fit the smallest window in dark mode",
    route: ENGINES,
    scenario: "w1-gpu-setup",
    theme: "dark",
    viewport: { width: 960, height: 640 },
    steps: [
      { waitFor: { within: gpuRows, text: "Needs setup" } },
      {
        run: ({ page }) =>
          page.evaluate(() => {
            const list = document.querySelector(".gpu-engine-list");
            let scroller = list.parentElement;
            while (scroller && !/auto|scroll/.test(getComputedStyle(scroller).overflowY)) scroller = scroller.parentElement;
            const head = document.querySelector(".page > .page-header")?.getBoundingClientRect().bottom ?? 0;
            scroller?.scrollBy(0, list.getBoundingClientRect().top - head - 8);
          }),
        title: "Scroll the GPUs to the top",
      },
      { shot: "small-dark-settings" },
      axeScrolled(".gpu-settings"),
      { go: "#/containers/ollama?tab=stats" },
      { waitFor: { within: { role: "region", name: "GPU use" }, text: "GPU 0 use" } },
      { run: ({ page }) => page.getByRole("region", { name: "GPU use" }).scrollIntoViewIfNeeded(), title: "Scroll to GPU use" },
      { shot: "small-dark-stats" },
      { go: IMAGE },
      { click: { role: "button", name: /^Run/ } },
      { click: MORE },
      { waitFor: { within: dialog, text: "Containers get every GPU with --gpus all" } },
      { run: ({ page }) => page.locator("[data-section=gpus]").scrollIntoViewIfNeeded(), title: "Scroll to GPUs" },
      { shot: "small-dark-run" },
      axeScrolled("[role=dialog]"),
    ],
  },
];
