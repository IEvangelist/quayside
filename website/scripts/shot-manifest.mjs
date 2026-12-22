// Reads website/shots.json for the capture script (e2e/docs-shots.mjs) and site:sync. An entry with
// "mac": true or "linux": true also yields "<id>-mac" or "<id>-linux": the same view captured with
// the demo's ?os=mac or ?os=linux, which the site shows to visitors on that OS. Either can instead
// be an object of fields to override, like its alt.
import { readFileSync } from "node:fs";

export const SHOT_OSES = ["mac", "linux"];

/** The route with ?os=<os> added to its query, which sits before the hash. */
export function osRoute(route, os) {
  return route.startsWith("?") ? `?os=${os}&${route.slice(1)}` : `?os=${os}${route}`;
}

export function loadShots(path) {
  const manifest = JSON.parse(readFileSync(path, "utf8"));
  return manifest.flatMap(({ mac, linux, ...shot }) => [
    shot,
    ...Object.entries({ mac, linux })
      .filter(([, v]) => v)
      .map(([os, v]) => ({ ...shot, id: `${shot.id}-${os}`, route: osRoute(shot.route, os), ...(typeof v === "object" ? v : {}) })),
  ]);
}
