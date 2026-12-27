// Reads website/shots.json, plus every website/shots/*.json, for the capture script
// (e2e/docs-shots.mjs) and site:sync. Each feature can keep its screenshots in a file of its own
// under website/shots/, so features don't all edit one list. An id used twice is an error.
// An entry with "mac": true or "linux": true also yields "<id>-mac" or "<id>-linux": the same view
// captured with the demo's ?os=mac or ?os=linux, which the site shows to visitors on that OS. Either
// can instead be an object of fields to override, like its alt.
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";

export const SHOT_OSES = ["mac", "linux"];

/** The route with ?os=<os> added to its query, which sits before the hash. */
export function osRoute(route, os) {
  return route.startsWith("?") ? `?os=${os}&${route.slice(1)}` : `?os=${os}${route}`;
}

/** The entries of `path` and of every JSON file in the shots/ folder beside it, in that order. */
export function readManifest(path) {
  const entries = JSON.parse(readFileSync(path, "utf8")).map((entry) => ({ entry, from: path }));
  const folder = join(dirname(path), "shots");
  if (existsSync(folder)) {
    for (const name of readdirSync(folder).filter((n) => n.endsWith(".json")).sort()) {
      const file = join(folder, name);
      for (const entry of JSON.parse(readFileSync(file, "utf8"))) entries.push({ entry, from: file });
    }
  }
  const seen = new Map();
  for (const { entry, from } of entries) {
    if (seen.has(entry.id)) throw new Error(`Screenshot id "${entry.id}" is in both ${seen.get(entry.id)} and ${from}.`);
    seen.set(entry.id, from);
  }
  return entries.map(({ entry }) => entry);
}

export function loadShots(path) {
  return readManifest(path).flatMap(({ mac, linux, ...shot }) => [
    shot,
    ...Object.entries({ mac, linux })
      .filter(([, v]) => v)
      .map(([os, v]) => ({ ...shot, id: `${shot.id}-${os}`, route: osRoute(shot.route, os), ...(typeof v === "object" ? v : {}) })),
  ]);
}
