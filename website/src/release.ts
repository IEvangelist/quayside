import { useSyncExternalStore } from "react";
import { release as built, type Release } from "./data";
import { isNewer, REPO, summarize } from "./release-summary.mjs";

// The site is built with the release that was latest at build time, and release.yml rebuilds it
// after each release. As a backstop, the browser asks GitHub for the latest release once a page has
// loaded and swaps in a newer one, so the download buttons never lag behind a missed rebuild.
const CACHE_KEY = "quayside-site.latest-release";
const CACHE_MS = 10 * 60 * 1000;

let current: Release = built;
let checked = false;
const listeners = new Set<() => void>();

function adopt(latest: Omit<Release, "source" | "preview">) {
  if (!isNewer(latest.version, current.version)) return;
  const preview = current.preview && isNewer(current.preview.version, latest.version) ? current.preview : null;
  current = { ...latest, source: "github", preview };
  listeners.forEach((l) => l());
}

function storage(): Storage | null {
  try {
    return window.localStorage;
  } catch {
    return null;
  }
}

/** Caches the answer, or the lack of one, so every tab waits out CACHE_MS before asking GitHub again. */
function remember(release: Omit<Release, "source" | "preview"> | null) {
  try {
    storage()?.setItem(CACHE_KEY, JSON.stringify({ at: Date.now(), release }));
  } catch {
    // Not caching only means the next page asks again.
  }
}

function check() {
  if (checked) return;
  checked = true;
  try {
    const cached = JSON.parse(storage()?.getItem(CACHE_KEY) ?? "null");
    if (cached && Date.now() - cached.at < CACHE_MS) return cached.release ? adopt(cached.release) : undefined;
  } catch {
    // Unreadable cache; just ask GitHub.
  }
  fetch(`https://api.github.com/repos/${REPO}/releases/latest`, { headers: { accept: "application/vnd.github+json" } })
    .then((res) => (res.ok ? res.json() : null))
    .then((json) => {
      const latest = json && !json.draft && !json.prerelease ? summarize(json) : null;
      remember(latest);
      if (latest) adopt(latest);
    })
    // Offline or rate-limited: the release the site was built with still works.
    .catch(() => remember(null));
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  check();
  return () => listeners.delete(listener);
}

/** The latest release: the one built into the page, replaced by a newer one from GitHub if there is one. */
export function useRelease(): Release {
  return useSyncExternalStore(
    subscribe,
    () => current,
    () => built,
  );
}
