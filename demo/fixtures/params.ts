/**
 * The demo's URL switches, read once when it loads. Flows (`e2e/flows.mjs`), screenshots and the
 * accessibility audit set them; fixtures read them from here instead of parsing the URL.
 *
 * - `?scenario=<id>`: a prepared state, one of `BUILT_IN_SCENARIOS` or a feature's `scenarios`.
 * - `?os=mac` or `?os=linux`: the Mac or Linux app instead of the Windows one.
 * - `?flags=a,b` or `?flags=all`: Labs flags that start turned on.
 * - `?policy=<name>` or `?policy=<JSON>`: a managed policy in effect, by a fixture's name for it or
 *   spelled out.
 * - `?now=<ISO time or Unix ms>`: the clock starts at that moment (`clock.ts`).
 * - `?engine=<kind>`: the engine Quayside starts on (`wslc`, `docker`, `podman`, `apple` or, with
 *   `?flags=windows-containers`, `windows`), ready.
 * - `?ipclog=1`: every IPC call is kept on `window.__quaysideIpc` (`mock.ts`), for flows to check.
 * - `?pace=<n>`: simulated progress, such as a pull's steps, takes n times as long, so a flow on a
 *   busy machine can catch a step in between. Screenshots and the audit keep the usual pace.
 */
const params = new URLSearchParams(typeof location === "undefined" ? "" : location.search);

/** Switches the demo couldn't use, such as a policy no fixture defines. A flow fails on any of them (`e2e/flows.mjs`). */
export const problems: string[] = [];
/** Records a switch the demo couldn't use, and says so in the console. */
export function problem(text: string) {
  problems.push(text);
  console.warn(`[demo] ${text}`);
}

export const scenario = params.get("scenario") ?? "";

const os = params.get("os");
export const demoOs: "windows" | "mac" | "linux" = os === "mac" || os === "linux" ? os : "windows";

const flagList = (params.get("flags") ?? "")
  .split(",")
  .map((f) => f.trim())
  .filter(Boolean);
/** `?flags=all` turns every flag on. */
export const allFlags = flagList.includes("all");
/** The flags `?flags=` names, as given; see `flagOn` to ask about one. */
export const flags: ReadonlySet<string> = new Set(flagList.filter((f) => f !== "all"));
/** Whether `?flags=` turns flag `id` on. */
export const flagOn = (id: string) => allFlags || flags.has(id);

function readPolicy(raw: string | null): { name: string | null; value: Record<string, unknown> | null } {
  if (!raw) return { name: null, value: null };
  if (raw.trimStart().startsWith("{")) {
    try {
      return { name: null, value: JSON.parse(raw) as Record<string, unknown> };
    } catch {
      problem("?policy= isn't valid JSON, so no policy is in effect.");
      return { name: null, value: null };
    }
  }
  return { name: raw, value: null };
}
/** `?policy=locked` names a policy a fixture defines; `?policy={"features":{...}}` spells one out. */
export const policy = readPolicy(params.get("policy"));

/** `?now=`, in Unix milliseconds, or null when the demo runs on the real clock. */
export const fixedNow: number | null = (() => {
  const raw = params.get("now");
  if (!raw) return null;
  const at = /^\d+$/.test(raw) ? Number(raw) : Date.parse(raw);
  if (Number.isFinite(at)) return at;
  problem(`?now=${raw} isn't a time; use an ISO time such as 2026-12-21T16:30:00Z.`);
  return null;
})();

export const ipcLog = params.get("ipclog") === "1";

/** `?pace=`: how many times slower simulated progress runs; 1 when unset. */
export const pace: number = (() => {
  const raw = params.get("pace");
  if (!raw) return 1;
  const n = Number(raw);
  if (Number.isFinite(n) && n >= 1 && n <= 10) return n;
  problem(`?pace=${raw} isn't a number from 1 to 10.`);
  return 1;
})();

const KINDS = ["wslc", "docker", "podman", "apple", "windows"] as const;
/** `?engine=`: the engine the demo starts on, made ready; null keeps each OS's usual one. `windows` needs `?flags=windows-containers` too. */
export const demoEngine: (typeof KINDS)[number] | null = (() => {
  const raw = params.get("engine");
  if (!raw) return null;
  if ((KINDS as readonly string[]).includes(raw)) return raw as (typeof KINDS)[number];
  problem(`?engine=${raw} isn't an engine; use wslc, docker, podman, apple or windows.`);
  return null;
})();

/**
 * Scenarios the shared fixtures answer, by id. A feature's own go in `scenarios`, exported from its
 * file in `./features`, and start with the feature's id.
 */
export const BUILT_IN_SCENARIOS: Record<string, string> = {
  welcome: "No engine chosen yet: the welcome page",
  blocked: "WSL Containers stopped by a WSL plug-in that fails on the PC's name",
  sandboxes: "Docker Engine with sandboxes to review, start and hand to an agent",
  long: "Every name, path and version unusually long",
  "ai-preview": "AI assists show each request before sending it",
  approval: "An AI assist stops at an approval card with a diff",
  "mcp-confirm": "An agent waits for approval to restart shop-api-1",
  "kube-setup": "No Kubernetes cluster set up yet",
  update: "An update is offered without being asked for",
};
