/**
 * Settings > Command line (docs/specs/w1-cli.md): `quayside` on the PATH, answered from memory so
 * Add to PATH and Remove work in the demo.
 */
import type { CliPathStatus } from "../../../src/lib/cli";
import type { Handler } from "../plumbing";
import { onLinux, onMac, scenario } from "../world";

const id = "w1-cli";
export const scenarios = {
  [`${id}-missing`]: "quayside isn't on the PATH, as for a copy the MSI installed, so Settings offers Add to PATH.",
  [`${id}-other`]: "Another program called quayside comes first on the PATH.",
  [`${id}-error`]: "quayside isn't on the PATH, and Windows refuses to change it.",
  [`${id}-flatpak`]: "The Flatpak on Linux, which can't put quayside on the PATH outside its sandbox.",
};
const is = (name: string) => scenario === `${id}-${name}`;

const fail = (code: string, message: string) => Promise.reject({ code, message, detail: null });

/** Where Add to PATH puts quayside on each OS. */
const plan: CliPathStatus["add"] = onMac
  ? { kind: "link", target: "/usr/local/bin/quayside", admin: true }
  : onLinux
    ? { kind: "link", target: "/home/dev/.local/bin/quayside", admin: false }
    : { kind: "folder", target: is("missing") || is("error") ? "C:\\Program Files\\Quayside\\bin" : "C:\\Users\\dev\\AppData\\Local\\Quayside\\bin", admin: false };

const added = (): CliPathStatus => ({
  found: "ready",
  command: plan?.kind === "folder" ? `${plan.target}\\quayside.cmd` : (plan?.target ?? null),
  addedBy: "quayside",
  add: null,
  canRemove: true,
  manual: null,
});

const missing = (): CliPathStatus => ({ found: "missing", command: null, addedBy: null, add: plan, canRemove: false, manual: null });

function initial(): CliPathStatus {
  if (is("flatpak")) return { found: "missing", command: null, addedBy: null, add: null, canRemove: false, manual: "flatpak run io.github.ievangelist.Quayside" };
  if (is("other")) {
    const command = onMac || onLinux ? "/opt/homebrew/bin/quayside" : "C:\\Users\\dev\\scoop\\shims\\quayside.exe";
    return { found: "other", command, addedBy: null, add: null, canRemove: false, manual: null };
  }
  if (onMac || is("missing") || is("error")) return missing();
  if (onLinux) return { found: "ready", command: "/usr/bin/quayside", addedBy: "package", add: null, canRemove: false, manual: null };
  return { found: "ready", command: "C:\\Users\\dev\\AppData\\Local\\Quayside\\bin\\quayside.cmd", addedBy: "installer", add: null, canRemove: true, manual: null };
}

let state = initial();

export const handlers: Record<string, Handler> = {
  cli_path_status: () => state,
  cli_path_set: (args) => {
    if (is("error")) return fail("io", "Couldn't update your PATH: Access is denied. (os error 5)");
    if (args.add === true && !state.add) return fail("invalidInput", "Quayside can't put quayside on the PATH here.");
    state = args.add === true ? added() : missing();
    return state;
  },
};
