/**
 * The Microsoft Store's MSIX package (src-tauri/src/msix.rs): the Store updates it, Windows starts
 * it at sign-in through the manifest's startup task, and `quayside` is its execution alias.
 *
 *   ?scenario=microsoft-store            the Store's copy, startup off
 *   ?scenario=microsoft-store-by-user    startup turned off in Task Manager
 *   ?scenario=microsoft-store-by-policy  startup set by an organization's policy
 *   ?scenario=microsoft-store-alias-off  the quayside.exe execution alias turned off in Windows
 */
import type { UpdateSource } from "../../../src/lib/api";
import type { CliPathStatus } from "../../../src/lib/cli";
import type { StoreSignIn } from "../../../src/lib/storeStartup";
import type { Handler } from "../plumbing";
import { scenario } from "../world";

const id = "microsoft-store";
export const scenarios = {
  [id]: "Quayside from the Microsoft Store, which updates it and starts it at sign-in through Windows' startup task.",
  [`${id}-by-user`]: "Quayside from the Microsoft Store, with starting at sign-in turned off in Task Manager.",
  [`${id}-by-policy`]: "Quayside from the Microsoft Store, with starting at sign-in set by an organization's policy.",
  [`${id}-alias-off`]: "Quayside from the Microsoft Store, with its quayside.exe execution alias turned off in Windows.",
};
const ours = scenario === id || scenario.startsWith(`${id}-`);
const ALIAS = "C:\\Users\\you\\AppData\\Local\\Microsoft\\WindowsApps\\quayside.exe";

let state: StoreSignIn = scenario === `${id}-by-user` ? "off-by-user" : scenario === `${id}-by-policy` ? "on-by-policy" : "off";

export const handlers: Record<string, Handler> = {
  msix_startup: () => state,
  msix_startup_set: (args) => {
    if (state === "off" || state === "on") state = args.enabled === true ? "on" : "off";
    return state;
  },
};

export const wraps: Record<string, (base: Handler) => Handler> = {
  update_source: (base) => (args) => (ours ? ({ kind: "store", selfUpdates: false, appId: null, arch: null } satisfies UpdateSource) : base(args)),
  cli_path_status: (base) => (args) => {
    if (!ours) return base(args);
    const on = scenario !== `${id}-alias-off`;
    return { found: on ? "ready" : "missing", command: on ? ALIAS : null, addedBy: "package", add: null, canRemove: false, manual: null } satisfies CliPathStatus;
  },
};
