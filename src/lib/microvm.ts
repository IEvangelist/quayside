import { Channel } from "@tauri-apps/api/core";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback } from "react";
import { useActivity, useJobs } from "./activity";
import { call, type EngineErrorPayload, type IsolationKind } from "./api";
import { useEngine } from "./engine";
import { formatBytes } from "./format";
import { onLanguageChange, t } from "./i18n";
import { useUi } from "./ui";

/** Windows Hypervisor Platform, as `sandbox/microvm/whp.rs` reads it. */
export type HypervisorState = "ready" | "off" | "restart" | "unsupported";

export interface MicrovmLicense {
  component: string;
  license: string;
  /** Where its source is offered, for the GPL parts. */
  source: string | null;
}

/** The pinned NVX release that runs microVM sandboxes (`sandbox/microvm/release.rs`). */
export interface MicrovmRuntime {
  installed: boolean;
  /** The image a microVM sandbox shows: the userland and the release it comes from. */
  image: string;
  tag: string;
  commit: string;
  openvmm: string;
  kernel: string;
  initramfs: string;
  userland: string;
  url: string;
  /** What the download takes: the parts of the release a sandbox uses. */
  downloadBytes: number;
  /** What the installed runtime takes on disk. */
  diskBytes: number;
  folder: string | null;
  installedMs: number | null;
  licenses: MicrovmLicense[];
}

export interface MicrovmSetup {
  /** The `microvm-sandboxes` flag is on. */
  enabled: boolean;
  /** This is Windows. */
  supported: boolean;
  /** Why microVM sandboxes can't run here, when they can't. */
  reason: string | null;
  hypervisor: { state: HypervisorState; detail: string | null };
  runtime: MicrovmRuntime;
  /** Everything's in place to start one. */
  ready: boolean;
  running: number;
}

export const MICROVM_SETUP_KEY = ["microvm-setup"];
export const MICROVM: IsolationKind = "microVm";

/** The Windows feature's name, as Windows Features lists it. */
// i18n-ignore: product name, a Windows feature
export const WHP = "Windows Hypervisor Platform";

export const microvmApi = {
  setup: () => call<MicrovmSetup>("microvm_setup"),
  /** Downloads and checks the runtime, each progress line to `onLine`; `jobId` cancels it. */
  install: (jobId: string, onLine: (line: string) => void) => {
    const channel = new Channel<string>();
    channel.onmessage = onLine;
    return call<MicrovmSetup>("microvm_install", { jobId, onOutput: channel });
  },
  removeRuntime: () => call<MicrovmSetup>("microvm_remove_runtime"),
  enableHypervisor: () => call<MicrovmSetup>("microvm_enable_hypervisor"),
};

/** Where microVM sandboxes stand here. Read when the page opens and after each change, never polled. */
export function useMicrovmSetup(enabled = true) {
  return useQuery({ queryKey: MICROVM_SETUP_KEY, queryFn: microvmApi.setup, staleTime: 60_000, enabled });
}

/** "Downloaded 12 of 69 MB", the backend's progress line, as bytes for a progress bar. */
export function downloadProgress(line: string): { bytes: number; total: number } | null {
  const m = /^Downloaded (\d+) of (\d+) MB/.exec(line);
  return m ? { bytes: Number(m[1]) * 1_000_000, total: Number(m[2]) * 1_000_000 } : null;
}

/** About 69 MB: a download size as the page says it. */
export function megabytesText(bytes: number): string {
  return t("microvm.megabytesText.size", "{{size}} MB", { size: Math.round(bytes / 1_000_000) });
}

/** The hypervisor's state as the setup list shows it: a word, and what to do. */
export function hypervisorText(state: HypervisorState): { label: string; tone: "ok" | "warn" | "idle" | "danger"; hint: string } {
  switch (state) {
    case "ready":
      return { label: t("microvm.hypervisorText.ready", "Ready"), tone: "ok", hint: t("microvm.hypervisorText.readyHint", "Running. microVMs start on it.") };
    case "off":
      return {
        label: t("microvm.hypervisorText.off", "Off"),
        tone: "warn",
        hint: t("microvm.hypervisorText.offHint", "An optional Windows feature. Turning it on takes administrator rights and a restart."),
      };
    case "restart":
      return {
        label: t("microvm.hypervisorText.restart", "Needs a restart"),
        tone: "warn",
        hint: t("microvm.hypervisorText.restartHint", "It's on, but no hypervisor runs yet. Restart Windows, or turn on virtualization in the PC's firmware settings."),
      };
    case "unsupported":
      return { label: t("microvm.hypervisorText.unsupported", "Not here"), tone: "idle", hint: t("microvm.hypervisorText.unsupportedHint", "microVM sandboxes run on Windows only.") };
  }
}

/** Whether a sandbox runs in a microVM Quayside starts, rather than on an engine. */
export function isMicrovm(s: { isolation: IsolationKind }): boolean {
  return s.isolation === MICROVM;
}

/** "2 CPUs, 1 GB memory, 16 GB disk": a microVM's machine in a few words. */
export function machineSummary(vm: { processors: number; memoryMb: number; diskGb: number }): string {
  const memory =
    vm.memoryMb >= 1024 && vm.memoryMb % 1024 === 0
      ? t("microvm.machineSummary.memoryGb", "{{size}} GB", { size: vm.memoryMb / 1024 })
      : t("microvm.machineSummary.memoryMb", "{{size}} MB", { size: vm.memoryMb });
  return t(
    "microvm.machineSummary.machine",
    { one: "{{count}} CPU, {{memory}} memory, {{disk}} GB disk", other: "{{count}} CPUs, {{memory}} memory, {{disk}} GB disk" },
    { count: vm.processors, memory, disk: vm.diskGb },
  );
}

/** The defaults `sandbox/microvm/mod.rs` gives a microVM that names none: a plain sandbox's 1 GB, which 2 GB or more can replace. */
export const MICROVM_DEFAULTS = { processors: 2, memoryMb: 1024, diskGb: 16 } as const;

/** The Activity title of the runtime's download, in the window's language, so every place that shows it finds the same job. */
const microvmJobTitle = () => t("microvm.download.jobTitle", "Download the microVM runtime");
export let MICROVM_JOB_TITLE = microvmJobTitle();
/** The title in each language the window has shown, so a download started before a language change is still found. */
const jobTitles = new Set([MICROVM_JOB_TITLE]);
onLanguageChange(() => jobTitles.add((MICROVM_JOB_TITLE = microvmJobTitle())));

/**
 * The runtime's download, removal and the hypervisor's switch, each asked first. The download runs
 * in Activity, so it keeps going when the page closes; its last failure stays to show both hashes.
 */
export function useMicrovmActions() {
  const { runTask, cancel, notify } = useActivity();
  const { confirm } = useUi();
  const { active } = useEngine();
  const client = useQueryClient();
  const setup = client.getQueryData<MicrovmSetup>(MICROVM_SETUP_KEY);
  const mine = useJobs((jobs) => jobs.filter((j) => j.kind === "task" && jobTitles.has(j.title)));
  const job = mine.find((j) => j.status === "running");
  const last = mine.reduce<(typeof mine)[number] | undefined>((a, j) => (!a || j.startedAt > a.startedAt ? j : a), undefined);
  const progress = job ? job.output.map(downloadProgress).filter(Boolean).at(-1) ?? null : null;

  const download = useCallback(async () => {
    if (job) return;
    const size = setup ? megabytesText(setup.runtime.downloadBytes) : t("microvm.download.sizeUnknown", "about 69 MB");
    const ok = await confirm({
      title: t("microvm.download.confirmTitle", "Download the microVM runtime?"),
      body: t(
        "microvm.download.confirmBody",
        "A one-time {{size}} download of NVX {{release}} from GitHub: OpenVMM, its Linux kernel and initramfs, and an Ubuntu image. Each file is checked against the SHA-256 Quayside pins before it's kept.",
        { size, release: setup?.runtime.tag ?? "" },
      ),
      confirmLabel: t("microvm.download.confirmAction", "Download"),
      tone: "primary",
    });
    if (!ok) return;
    runTask(
      active?.kind ?? "wslc",
      MICROVM_JOB_TITLE,
      (jobId, onOutput, onTransfer) =>
        microvmApi
          .install(jobId, (line) => {
            onOutput(line);
            const p = downloadProgress(line);
            if (p) onTransfer(p);
          })
          .then((next) => client.setQueryData(MICROVM_SETUP_KEY, next)),
      { title: t("microvm.download.ready", "The microVM runtime is ready"), invalidate: [] },
    );
  }, [job, setup, confirm, runTask, active, client]);

  const remove = useCallback(async () => {
    const ok = await confirm({
      title: t("microvm.remove.confirmTitle", "Remove the microVM runtime?"),
      body: setup?.runtime.diskBytes
        ? t("microvm.remove.confirmBodyFreeing", "Quayside deletes its copy, freeing {{size}}. microVM sandboxes keep their disks and start again once you download it.", {
            size: formatBytes(setup.runtime.diskBytes),
          })
        : t("microvm.remove.confirmBody", "Quayside deletes its copy. microVM sandboxes keep their disks and start again once you download it."),
      confirmLabel: t("microvm.remove.confirmAction", "Remove Runtime"),
    });
    if (!ok) return;
    try {
      client.setQueryData(MICROVM_SETUP_KEY, await microvmApi.removeRuntime());
    } catch (e) {
      notify({ tone: "danger", title: t("microvm.remove.failed", "Couldn't remove the microVM runtime"), description: (e as EngineErrorPayload).message }, "failure");
    }
  }, [setup, confirm, client, notify]);

  /** Turns the hypervisor on after saying what it takes. Resolves to whether Windows needs a restart now. */
  const enableHypervisor = useCallback(async (): Promise<boolean> => {
    const ok = await confirm({
      title: t("microvm.enableHypervisor.confirmTitle", "Turn on {{feature}}?", { feature: WHP }),
      body: t(
        "microvm.enableHypervisor.confirmBody",
        "Windows asks for administrator rights, then turns on the feature microVMs run on. It takes effect after Windows restarts; Quayside doesn't restart it for you.",
      ),
      confirmLabel: t("microvm.enableHypervisor.confirmAction", "Turn On"),
      tone: "primary",
    });
    if (!ok) return false;
    try {
      const next = await microvmApi.enableHypervisor();
      client.setQueryData(MICROVM_SETUP_KEY, next);
      return next.hypervisor.state === "restart";
    } catch (e) {
      const error = e as EngineErrorPayload;
      if (error.code !== "cancelled") notify({ tone: "danger", title: t("microvm.enableHypervisor.failed", "Couldn't turn on {{feature}}", { feature: WHP }), description: error.detail ?? error.message }, "failure");
      return false;
    }
  }, [confirm, client, notify]);

  return {
    downloading: !!job,
    progress,
    failure: !job && last?.status === "failed" ? (last.error ?? null) : null,
    download,
    remove,
    enableHypervisor,
    cancelDownload: () => job && cancel(job.id),
  };
}
