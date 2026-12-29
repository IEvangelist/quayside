import type { EngineKind, IsolationKind } from "./api";
import { t } from "./i18n";

export const isolationLabels: Record<IsolationKind, string> = {
  gvisor: "gVisor",
  kata: "Kata Containers",
  krun: "libkrun microVM",
  appleVm: "Apple container VM",
  microVm: "OpenVMM microVM",
  // Words, not a product's name: read in the language shown now.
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
  if (engine === "apple") return "Its own VM's (every Apple container has one)";
  const kind = isolationOfRuntime(runtime);
  return kind ? `Its own, through ${runtimeLabel(kind, runtime)}` : `Shared with ${engine === "wslc" ? "the WSL VM" : "the engine"}${runtime ? ` (${runtime})` : ""}`;
}

/** The isolation dropdown in the Run dialog sends this name; keep it when recreating only if it isolates. */
export function isolatingRuntime(runtime: string | null | undefined): string | null {
  return isolationOfRuntime(runtime) ? runtime!.trim() : null;
}

