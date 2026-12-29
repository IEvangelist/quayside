import { useQuery } from "@tanstack/react-query";
import { call } from "./api";

/**
 * Start at sign-in in the Flatpak (docs/specs/linux-desktop.md). A Flatpak can't write the desktop's
 * autostart entry itself, so it asks the desktop's Background portal, which may ask you first. The
 * portal can't be asked what it did before, so the backend keeps its last answer
 * (`src-tauri/src/flatpak/startup.rs`).
 */

/** What Quayside last asked the portal for, as the desktop answered. A refusal leaves it off. */
export type SignIn = "on" | "off" | "refused";

export interface FlatpakStartup {
  /** A Flatpak on a desktop with the Background portal, so the switch can ask it. */
  available: boolean;
  signIn: SignIn;
}

export const FLATPAK_STARTUP_KEY = ["flatpak-startup"] as const;

export const flatpakStartupApi = {
  status: () => call<FlatpakStartup>("flatpak_startup"),
  /** Asks the desktop to start Quayside when you sign in, or to stop. */
  set: (enabled: boolean) => call<FlatpakStartup>("flatpak_startup_set", { enabled }),
};

/** The portal's state, asked once a run and only inside a Flatpak. */
export function useFlatpakStartup(flatpak: boolean) {
  return useQuery({ queryKey: FLATPAK_STARTUP_KEY, queryFn: flatpakStartupApi.status, enabled: flatpak, staleTime: Infinity, retry: false });
}
