import { useQuery } from "@tanstack/react-query";
import { CircleCheck, CircleSlash, TriangleExclamationPoint } from "lucide-react";
import type { LampSpec } from "../components/status";
import { call } from "./api";
import { t } from "./i18n";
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
  if (status.found === "ready") return { tone: "ok", label: t("cli.pathLamp.ready", "On your PATH"), icon: CircleCheck };
  if (status.found === "other") return { tone: "warn", label: t("cli.pathLamp.otherFirst", "Another quayside comes first"), icon: TriangleExclamationPoint };
  if (status.manual) return { tone: "idle", label: t("cli.pathLamp.flatpak", "Runs through Flatpak"), icon: CircleSlash };
  return { tone: "idle", label: t("cli.pathLamp.missing", "Not on your PATH"), icon: CircleSlash };
}

/** What the row says about where `quayside` comes from and what to do. */
export function cliPathHint(status: CliPathStatus | undefined): string {
  // i18n-ignore: commands
  const what = t("cli.pathHint.what", "Check on Quayside and its containers from a terminal with {{status}}, {{ps}} or {{logs}}, and script them with {{json}}.", { status: "quayside status", ps: "quayside ps", logs: "quayside logs", json: "--json" });
  if (!status) return what;
  if (status.manual) return `${what} ${t("cli.pathHint.flatpak", "From a terminal, run it through Flatpak: {{command}}.", { command: `${status.manual} status` })}`;
  const command = String(status.command);
  switch (status.found) {
    case "ready":
      if (status.addedBy === "installer") return `${what} ${t("cli.pathHint.installer", "The installer put it on your PATH.")}`;
      if (status.addedBy === "package") return `${what} ${t("cli.pathHint.package", "It's installed with Quayside's package, as {{command}}.", { command })}`;
      if (status.addedBy === "quayside") return `${what} ${t("cli.pathHint.quayside", "Quayside put it on your PATH.")}`;
      return `${what} ${t("cli.pathHint.found", "A new terminal finds it at {{command}}.", { command })}`;
    case "other":
      return t("cli.pathHint.otherFirst", "A new terminal runs a different quayside first, at {{command}}. Remove that one, or move it after Quayside's on your PATH.", { command });
    default:
      // The Store's package: its execution alias is off in Windows' settings.
      if (status.addedBy === "package")
        return `${what} ${t("cli.pathHint.aliasOff", "Turn on quayside.exe in Windows Settings > Apps > Advanced app settings > App execution aliases, then open a new terminal.")}`;
      return status.add?.admin
        ? `${what} ${t("cli.pathHint.addWithLink", "Add it to your PATH, then open a new terminal. macOS asks for your password to add the link in {{folder}}.", { folder: "/usr/local/bin" })}`
        : `${what} ${t("cli.pathHint.add", "Add it to your PATH, then open a new terminal.")}`;
  }
}

/** The line that sets up Tab completion, for the shell each OS starts by default. */
export function completionLine(os: Platform): { shell: string; profile: string; line: string } {
  if (os === "windows") return { shell: "PowerShell", profile: "$PROFILE", line: "quayside completions powershell | Out-String | Invoke-Expression" };
  if (os === "macos") return { shell: "zsh", profile: "~/.zshrc", line: 'eval "$(quayside completions zsh)"' };
  return { shell: "bash", profile: "~/.bashrc", line: 'eval "$(quayside completions bash)"' };
}
