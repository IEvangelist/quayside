import type { DockerApiStatus, PipeHolder } from "./api";

/**
 * Docker pipes someone else holds (src-tauri/src/dockerapi/holder.rs). Every account on a Windows
 * computer shares one set of pipe names, and Docker clients can't check who answers a pipe, so
 * Settings > Docker API names the holder and warns when it's another account or a sandboxed program.
 */

/** Another account, or a program running as you in a sandbox: Docker clients reaching it hand it what they send. */
export function untrusted(holder: PipeHolder | null | undefined): boolean {
  return holder?.kind === "account" || holder?.kind === "sandboxed";
}

/** The lamp's word for a pipe someone else holds. */
export function holderLabel(holder: PipeHolder | null | undefined): string {
  switch (holder?.kind) {
    case "account":
      return "Another account holds it";
    case "sandboxed":
      return "A sandboxed program holds it";
    default:
      return "In use by another program";
  }
}

export interface PipeWarning {
  /** Quayside's own pipe's name, or Windows' default pipe. */
  pipe: "own" | "default";
  label: string;
  holder: PipeHolder;
  /** Who holds it, what Docker tools reach instead, and what to do. */
  text: string;
}

/** The pipes Settings warns about: Quayside's own name first, then Windows' default pipe. */
export function pipeWarnings(status: DockerApiStatus | undefined): PipeWarning[] {
  if (!status?.enabled) return [];
  return status.endpoints.flatMap((endpoint, i): PipeWarning[] => {
    if (!endpoint.warning || !untrusted(endpoint.holder) || !endpoint.holder) return [];
    const own = i === 0;
    return [{ pipe: own ? "own" : "default", label: own ? "Quayside's pipe" : "Windows' default Docker pipe", holder: endpoint.holder, text: endpoint.warning }];
  });
}
