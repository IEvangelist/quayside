import type { EngineKind, IsolationKind } from "./api";
import { t } from "./i18n";

export const isolationLabels: Record<IsolationKind, string> = {
  // i18n-ignore-start: products' names, the same in every language
  gvisor: "gVisor",
  kata: "Kata Containers",
  krun: "libkrun microVM",
  // i18n-ignore-end
  // Words around a name: read in the language shown now.
  get appleVm() {
    return t("isolation.appleVm", "Apple container VM");
  },
  // i18n-ignore: a product's name
  microVm: "OpenVMM microVM",
  get plain() {
    return t("isolation.plain", "Shared kernel");
  },
};

/** A runtime as the pickers show it: what it is, and the name the engine knows it by. */
export function runtimeLabel(kind: IsolationKind, name: string | null): string {
  return name ? `${isolationLabels[kind]} (${name})` : isolationLabels[kind];
}

/** The kind behind an OCI runtime name, when it gives containers their own kernel (as `isolation.rs` reads it). */
export function isolationOfRuntime(name: string | null | undefined): IsolationKind | null {
  const n = (name ?? "").trim().toLowerCase();
  const base = n.split(/[/\\]/).pop() ?? "";
  if (base === "runsc" || base.startsWith("runsc-") || n.includes("containerd.runsc")) return "gvisor";
  if (n.includes("kata")) return "kata";
  if (base === "krun" || base === "crun-krun") return "krun";
  return null;
}

/** Whose kernel a container runs on, from its runtime, as container details say it. */
export function kernelText(engine: EngineKind, runtime: string | null): string {
  if (engine === "apple") return t("isolation.kernel.apple", "Its own VM's (every Apple container has one)");
  const kind = isolationOfRuntime(runtime);
  if (kind) return t("isolation.kernel.own", "Its own, through {{runtime}}", { runtime: runtimeLabel(kind, runtime) });
  return runtime
    ? t("isolation.kernel.sharedRuntime", { wslc: "Shared with the WSL VM ({{runtime}})", other: "Shared with the engine ({{runtime}})" }, { select: engine, runtime })
    : t("isolation.kernel.shared", { wslc: "Shared with the WSL VM", other: "Shared with the engine" }, { select: engine });
}

/** The isolation dropdown in the Run dialog sends this name; keep it when recreating only if it isolates. */
export function isolatingRuntime(runtime: string | null | undefined): string | null {
  return isolationOfRuntime(runtime) ? runtime!.trim() : null;
}

