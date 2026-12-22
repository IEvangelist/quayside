// Reads website/shots.json for the capture script (e2e/docs-shots.mjs) and site:sync. An entry with
// "mac": true also yields "<id>-mac": the same view captured with the demo's ?os=mac, which the site
// shows to visitors on a Mac. "mac" can instead be an object of fields to override, like its alt.
import { readFileSync } from "node:fs";

/** The route with ?os=mac added to its query, which sits before the hash. */
export function macRoute(route) {
  return route.startsWith("?") ? `?os=mac&${route.slice(1)}` : `?os=mac${route}`;
}

export function loadShots(path) {
  const manifest = JSON.parse(readFileSync(path, "utf8"));
  return manifest.flatMap(({ mac, ...shot }) =>
    mac ? [shot, { ...shot, id: `${shot.id}-mac`, route: macRoute(shot.route), ...(typeof mac === "object" ? mac : {}) }] : [shot],
  );
}
