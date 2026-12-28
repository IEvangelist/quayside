import { useQuery } from "@tanstack/react-query";
import { CircleCheck, CircleSlash, TriangleExclamationPoint } from "lucide-react";
import type { LampSpec } from "../components/status";
import { call } from "./api";
import type { Platform } from "./platform";

/** `quayside` on the PATH (`src-tauri/src/cli/onpath.rs`, docs/specs/w1-cli.md). */
export interface CliPathStatus {
  /** `ready`: a new terminal runs this Quayside; `other`: it runs a different quayside first. */
  found: "ready" | "other" | "missing";
  /** What `quayside` runs in a new terminal. */
  command: string | null;
  addedBy: "installer" | "quayside" | "package" | null;
  /** What Add to PATH does here, when Quayside can do it. */
  add: { kind: "folder" | "link"; target: string; admin: boolean } | null;
  canRemove: boolean;
  /** What to type instead, when Quayside can't put itself on the PATH (a Flatpak). */
  manual: string | null;
}

export const CLI_PATH_KEY = ["cli-path"];

export const cliPathStatus = () => call<CliPathStatus>("cli_path_status");
export const cliPathSet = (add: boolean) => call<CliPathStatus>("cli_path_set", { add });

export function useCliPath() {
  return useQuery({ queryKey: CLI_PATH_KEY, queryFn: cliPathStatus, staleTime: 60_000 });
}

/** The row's state as a lamp. */
export function cliPathLamp(status: CliPathStatus): LampSpec {
  if (status.found === "ready") return { tone: "ok", label: "On your PATH", icon: CircleCheck };
  if (status.found === "other") return { tone: "warn", label: "Another quayside comes first", icon: TriangleExclamationPoint };
  if (status.manual) return { tone: "idle", label: "Runs through Flatpak", icon: CircleSlash };
  return { tone: "idle", label: "Not on your PATH", icon: CircleSlash };
}

/** What the row says about where `quayside` comes from and what to do. */
export function cliPathHint(status: CliPathStatus | undefined): string {
  const what = "Check on Quayside and its containers from a terminal with quayside status, quayside ps or quayside logs, and script them with --json.";
  if (!status) return what;
  if (status.manual) return `${what} From a terminal, run it through Flatpak: ${status.manual} status.`;
  switch (status.found) {
    case "ready":
      if (status.addedBy === "installer") return `${what} The installer put it on your PATH.`;
      if (status.addedBy === "package") return `${what} It's installed with Quayside's package, as ${status.command}.`;
      if (status.addedBy === "quayside") return `${what} Quayside put it on your PATH.`;
      return `${what} A new terminal finds it at ${status.command}.`;
    case "other":
      return `A new terminal runs a different quayside first, at ${status.command}. Remove that one, or move it after Quayside's on your PATH.`;
    default:
      return status.add?.admin
        ? `${what} Add it to your PATH, then open a new terminal. macOS asks for your password to add the link in /usr/local/bin.`
        : `${what} Add it to your PATH, then open a new terminal.`;
  }
}

/** The line that sets up Tab completion, for the shell each OS starts by default. */
export function completionLine(os: Platform): { shell: string; profile: string; line: string } {
  if (os === "windows") return { shell: "PowerShell", profile: "$PROFILE", line: "quayside completions powershell | Out-String | Invoke-Expression" };
  if (os === "macos") return { shell: "zsh", profile: "~/.zshrc", line: 'eval "$(quayside completions zsh)"' };
  return { shell: "bash", profile: "~/.bashrc", line: 'eval "$(quayside completions bash)"' };
}
