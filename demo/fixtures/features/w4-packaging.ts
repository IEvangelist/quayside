/**
 * More ways to install (docs/specs/w4-packaging.md): how this copy was installed. Quayside updates
 * its own installs; Flatpak and Scoop update theirs, so Settings and the update dialog say how.
 *
 *   ?scenario=w4-packaging-flatpak  a Flatpak bundle from a release (with ?os=linux)
 *   ?scenario=w4-packaging-flathub  a Flatpak from Flathub
 *   ?scenario=w4-packaging-scoop    a Scoop install
 */
import type { UpdateSource } from "../../../src/lib/api";
import type { Handler } from "../plumbing";
import { scenario } from "../world";

const APP_ID = "io.github.ievangelist.Quayside";

function updateSource(): UpdateSource {
  switch (scenario) {
    case "w4-packaging-flatpak":
      return { kind: "flatpak-bundle", selfUpdates: false, appId: APP_ID, arch: "x86_64" };
    case "w4-packaging-flathub":
      return { kind: "flatpak", selfUpdates: false, appId: APP_ID, arch: "x86_64" };
    case "w4-packaging-scoop":
      return { kind: "scoop", selfUpdates: false, appId: null, arch: null };
    default:
      return { kind: "installer", selfUpdates: true, appId: null, arch: null };
  }
}

export const handlers: Record<string, Handler> = {
  update_source: updateSource,
};
