/**
 * Linux desktop integration (docs/specs/linux-desktop.md): in a Flatpak, Start Quayside when you
 * sign in asks the desktop's Background portal. Outside these scenarios a Flatpak's desktop has the
 * portal and agrees, as on GNOME and KDE.
 *
 *   ?scenario=linux-desktop-portal     the Flatpak on a desktop with the portal, which agrees
 *   ?scenario=linux-desktop-refused    the desktop refuses
 *   ?scenario=linux-desktop-no-portal  the desktop has no Background portal
 *   ?scenario=linux-desktop-failed     the portal ends the request some other way
 *
 * The portal itself is checked against a stand-in on a private bus (src-tauri/src/flatpak/portal.rs).
 */
import type { UpdateSource } from "../../../src/lib/api";
import type { FlatpakStartup } from "../../../src/lib/flatpakStartup";
import type { Handler } from "../plumbing";
import { scenario } from "../world";

const id = "linux-desktop";
export const scenarios = {
  [`${id}-portal`]: "Quayside in a Flatpak on a desktop with the Background portal, which agrees to start it when you sign in.",
  [`${id}-refused`]: "Quayside in a Flatpak on a desktop that refuses to start it when you sign in.",
  [`${id}-no-portal`]: "Quayside in a Flatpak on a desktop without the Background portal, so it can't start at sign-in.",
  [`${id}-failed`]: "Quayside in a Flatpak on a desktop whose Background portal ends the request without an answer.",
};
const ours = scenario.startsWith(`${id}-`);
const is = (name: string) => scenario === `${id}-${name}`;
const fail = (message: string, detail: string | null = null) => Promise.reject({ code: "command", message, detail });

let state: FlatpakStartup = { available: !is("no-portal"), signIn: "off" };

export const handlers: Record<string, Handler> = {
  flatpak_startup: () => state,
  flatpak_startup_set: (args) => {
    if (!state.available) return fail("Quayside couldn't reach your desktop's Background portal.");
    if (is("failed")) return fail("Your desktop couldn't change its startup applications.", "Its Background portal answered 2.");
    state = { ...state, signIn: is("refused") ? "refused" : args.enabled === true ? "on" : "off" };
    return state;
  },
};

/** This feature's scenarios are a Flatpak bundle from a release, as `w4-packaging.ts` answers for its own. */
export const wraps: Record<string, (base: Handler) => Handler> = {
  update_source: (base) => (args) => (ours ? ({ kind: "flatpak-bundle", selfUpdates: false, appId: "io.github.ievangelist.Quayside", arch: "x86_64" } satisfies UpdateSource) : base(args)),
};
