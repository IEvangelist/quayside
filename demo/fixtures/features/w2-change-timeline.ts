/**
 * The change timeline (docs/specs/w2-change-timeline.md): what happened to the shop app and its
 * containers, in the shape src-tauri/src/timeline records it.
 *
 * With `?flags=change-timeline` the timeline was on before the demo loaded, and it tells this story,
 * newest first: api became healthy after Apply Changes moved it to its new image and recreated
 * worker without a memory limit. Just before, GitHub Copilot CLI took that limit out of
 * compose.yaml and stopped shop-worker-1, which had run out of memory four times since you applied
 * the compose.yaml someone gave a 128 MB limit in their editor. Turned on in Labs instead, the
 * timeline records from that moment, so the tab starts empty.
 */
import type { DiffLine } from "../../../src/lib/ai";
import type { EngineErrorPayload } from "../../../src/lib/api";
import type { LogWindow, Period, TimelineActor, TimelineEntry, TimelineKind, TimelinePage, TimelineStatus, TimelineSubject } from "../../../src/lib/timeline";
import { flagOn } from "../params";
import type { Handler } from "../plumbing";
import { DAY, HOUR, MIN, hex, msAgo, rng, sha } from "../util";
import { containerId, scenario, SHOP_COMPOSE, SHOP_FILE } from "../world";
import type { DemoFlag } from "./w0-flags-policy";

export const flags: DemoFlag[] = [
  {
    id: "change-timeline",
    title: "Change timeline",
    summary: "Records engine events and Quayside's own actions, so apps and containers show what changed, when and who did it.",
    effects: [
      { kind: "writes", text: "Keeps up to 5 MB per app or container in Quayside's data folder, for 30 days" },
      { kind: "background", text: "Follows engine events in the background" },
    ],
    docs: "app-details#timeline",
  },
];

export const scenarios = {
  "w2-change-timeline-empty": "The change timeline on, with nothing recorded yet",
  "w2-change-timeline-error": "The change timeline on, and reading a timeline fails",
  "w2-change-timeline-many": "1,200 entries on shop-api-1, so the Timeline tab pages and virtualizes",
  "w2-change-timeline-kept": "The change timeline off, still keeping what it recorded while it was on",
};

const YOU: TimelineActor = { kind: "you" };
const ENGINE: TimelineActor = { kind: "engine" };
const WATCH: TimelineActor = { kind: "watch" };
const OUTSIDE: TimelineActor = { kind: "outside" };
const COPILOT: TimelineActor = { kind: "agent", name: "GitHub Copilot CLI" };

const SERVICES: Record<string, string> = { "shop-web-1": "web", "shop-api-1": "api", "shop-worker-1": "worker", "shop-db-1": "db", "shop-cache-1": "cache" };
const IMAGES: Record<string, string> = { "shop-web-1": "nginx:1.29-alpine", "shop-api-1": "shop-api:latest", "shop-worker-1": "shop-worker:latest", "shop-db-1": "postgres:17-alpine", "shop-cache-1": "redis:8-alpine" };

/** A container before Apply Changes replaced it: generation 1 is the oldest. */
const generation = (name: string, n: number) => hex(`container:${name}:${n}`);

/** An engine event on one of shop's containers, as the recorder writes it. */
function event(secondsAgo: number, container: string, kind: TimelineKind, title: string, by: TimelineActor, id: string, extra: Partial<TimelineEntry> = {}): TimelineEntry {
  return { at: msAgo(secondsAgo), kind, by, title, app: "shop", service: SERVICES[container], container, containerId: id.slice(0, 12), ...extra };
}

/** The four lines someone added to worker in their editor, and GitHub Copilot CLI took out. */
function limitDiff(added: boolean): DiffLine[] {
  const lines = SHOP_COMPOSE.split("\n");
  const at = lines.findIndex((l) => l.includes("WORKER_CONCURRENCY")) + 1;
  const block = ["    deploy:", "      resources:", "        limits:", "          memory: 128M"];
  const shift = added ? 0 : block.length;
  return [
    { kind: "context", old: at - 1 + shift, new: at - 1, text: "      REDIS_URL: [redacted]" },
    { kind: "context", old: at + shift, new: at, text: "      WORKER_CONCURRENCY: [redacted]" },
    ...block.map((text, i): DiffLine => (added ? { kind: "add", old: null, new: at + 1 + i, text } : { kind: "remove", old: at + 1 + i, new: null, text })),
    { kind: "context", old: at + 1 + shift, new: at + 1 + (added ? block.length : 0), text: "    networks: [backend]" },
    { kind: "context", old: at + 2 + shift, new: at + 2 + (added ? block.length : 0), text: "    depends_on:" },
  ];
}

const HASH = { before: "6f0d2a9c41b7e358", limited: "c21e8b07fa4d9163", after: "9a4c7e1f03b52d86" };

/** Every entry of the story, each with the timelines it's in: the app's, and its container's. */
function story(): { entry: TimelineEntry; app: boolean; container?: string }[] {
  const out: { entry: TimelineEntry; app: boolean; container?: string }[] = [];
  const both = (entry: TimelineEntry) => out.push({ entry, app: true, container: entry.container });
  const appOnly = (entry: TimelineEntry) => out.push({ entry, app: true });
  const containerOnly = (entry: TimelineEntry) => out.push({ entry, app: false, container: entry.container });

  const api1 = generation("shop-api-1", 1);
  const worker1 = generation("shop-worker-1", 1);
  const worker2 = generation("shop-worker-1", 2);
  const api = containerId("shop-api-1");
  const worker = containerId("shop-worker-1");

  // Before recording stopped for a few days: the first Apply Changes created the app.
  const first = "18c3e4a1f20-1";
  const firstAt = 9 * DAY - 2 * HOUR;
  appOnly({
    at: msAgo(firstAt),
    kind: "apply",
    by: YOU,
    title: "Created web, api, worker and 2 more",
    id: first,
    app: "shop",
    outcome: "ok",
    tookMs: 41_800,
    detail: {
      services: Object.entries(SERVICES).map(([container, service]) => ({ service, container, change: "created" as const })),
      file: SHOP_FILE,
      hash: { to: HASH.before },
    },
  });
  for (const [i, name] of ["shop-db-1", "shop-cache-1", "shop-api-1", "shop-worker-1", "shop-web-1"].entries()) {
    const id = name === "shop-api-1" ? api1 : name === "shop-worker-1" ? worker1 : containerId(name);
    both(event(firstAt - 30 - i * 4, name, "create", `Created from ${IMAGES[name]}`, YOU, id, { cause: first }));
    both(event(firstAt - 32 - i * 4, name, "start", "Started", YOU, id, { cause: first, outcome: "ok" }));
  }

  // Yesterday: Watch synced api's source and restarted it.
  both(event(26 * HOUR + 4 * MIN, "shop-api-1", "die", "Stopped (exit code 143)", WATCH, api1, { outcome: "ok", detail: { exitCode: 143 } }));
  both(event(26 * HOUR + 4 * MIN - 2, "shop-api-1", "start", "Started", WATCH, api1, { outcome: "ok" }));

  // Someone gives worker 128 MB in their editor, and you apply it.
  appOnly({
    at: msAgo(3 * HOUR + 31 * MIN),
    kind: "compose",
    by: OUTSIDE,
    title: "compose.yaml changed",
    app: "shop",
    detail: { file: SHOP_FILE, hash: { from: HASH.before, to: HASH.limited }, diff: limitDiff(true) },
  });
  const apply1 = "18c3f0b7a52-4";
  const apply1At = 3 * HOUR + 29 * MIN;
  appOnly({
    at: msAgo(apply1At),
    kind: "apply",
    by: YOU,
    title: "Recreated worker",
    id: apply1,
    app: "shop",
    outcome: "ok",
    tookMs: 3_800,
    detail: {
      services: [{ service: "worker", container: "shop-worker-1", change: "recreated", why: "its settings changed" }],
      kept: 4,
      file: SHOP_FILE,
      hash: { from: HASH.before, to: HASH.limited },
      diff: limitDiff(true),
    },
  });
  containerOnly({ at: msAgo(apply1At), kind: "recreate", by: YOU, title: "Recreated because its settings changed", id: apply1, app: "shop", service: "worker", container: "shop-worker-1", outcome: "ok" });
  both(event(apply1At - 2, "shop-worker-1", "die", "Stopped (exit code 0)", YOU, worker1, { cause: apply1, outcome: "ok", detail: { exitCode: 0 } }));
  both(event(apply1At - 3, "shop-worker-1", "destroy", "Removed", YOU, worker1, { cause: apply1 }));
  both(event(apply1At - 3.5, "shop-worker-1", "create", "Created from shop-worker:latest", YOU, worker2, { cause: apply1 }));
  both(event(apply1At - 4, "shop-worker-1", "start", "Started", YOU, worker2, { cause: apply1, outcome: "ok" }));

  // Two minutes later it runs out of memory, and its restart policy brings it back, four times.
  const loop = [12_420, 12_300, 12_150, 11_970];
  for (const at of loop) {
    both(event(at, "shop-worker-1", "oom", "Ran out of memory", ENGINE, worker2, { outcome: "failed" }));
    both(event(at - 1, "shop-worker-1", "die", "Killed (exit code 137)", ENGINE, worker2, { outcome: "warn", detail: { exitCode: 137 } }));
    both(event(at - 15 - loop.indexOf(at) * 10, "shop-worker-1", "start", "Started", ENGINE, worker2, { outcome: "ok" }));
  }

  // GitHub Copilot CLI stops it, takes the limit out, and you apply that with api's new image.
  both(event(3 * HOUR + 16 * MIN, "shop-worker-1", "die", "Stopped (exit code 143)", COPILOT, worker2, { outcome: "ok", detail: { exitCode: 143 } }));
  appOnly({
    at: msAgo(3 * HOUR + 14 * MIN),
    kind: "edit",
    by: COPILOT,
    title: "Edited compose.yaml",
    app: "shop",
    detail: { file: SHOP_FILE, hash: { from: HASH.limited, to: HASH.after }, diff: limitDiff(false), tool: "edit_app_file" },
  });
  const apply2 = "18c3f1c90e8-9";
  const apply2At = 3 * HOUR + 12 * MIN;
  const newImage = { app: "shop", service: "api", container: "shop-api-1", reference: "shop-api:latest", from: sha("image:shop-api-prev"), to: sha("image:shop-api") };
  appOnly({
    at: msAgo(apply2At),
    kind: "apply",
    by: YOU,
    title: "Recreated api and worker",
    id: apply2,
    app: "shop",
    outcome: "ok",
    tookMs: 251_400,
    detail: {
      services: [
        { service: "api", container: "shop-api-1", change: "recreated", why: "its image changed" },
        { service: "worker", container: "shop-worker-1", change: "recreated", why: "its settings changed" },
      ],
      images: [newImage],
      kept: 3,
      file: SHOP_FILE,
      hash: { from: HASH.limited, to: HASH.after },
      diff: limitDiff(false),
    },
  });
  containerOnly({ at: msAgo(apply2At), kind: "image", by: YOU, title: "Recreated with a new image", id: apply2, app: "shop", service: "api", container: "shop-api-1", outcome: "ok", detail: { images: [newImage] } });
  containerOnly({ at: msAgo(apply2At), kind: "recreate", by: YOU, title: "Recreated because its settings changed", id: apply2, app: "shop", service: "worker", container: "shop-worker-1", outcome: "ok" });
  const swap = 3 * HOUR + 8 * MIN;
  both(event(swap + 6, "shop-api-1", "die", "Stopped (exit code 143)", YOU, api1, { cause: apply2, outcome: "ok", detail: { exitCode: 143 } }));
  both(event(swap + 5, "shop-api-1", "destroy", "Removed", YOU, api1, { cause: apply2 }));
  both(event(swap + 4, "shop-worker-1", "destroy", "Removed", YOU, worker2, { cause: apply2 }));
  both(event(swap + 2, "shop-api-1", "create", "Created from shop-api:latest", YOU, api, { cause: apply2 }));
  both(event(swap + 1.5, "shop-worker-1", "create", "Created from shop-worker:latest", YOU, worker, { cause: apply2 }));
  both(event(swap + 1, "shop-api-1", "start", "Started", YOU, api, { cause: apply2, outcome: "ok" }));
  both(event(swap, "shop-worker-1", "start", "Started", YOU, worker, { cause: apply2, outcome: "ok" }));
  both(event(3 * HOUR + 6 * MIN, "shop-api-1", "health", "Became healthy", ENGINE, api, { outcome: "ok", detail: { health: "healthy" } }));

  return out.sort((a, b) => b.entry.at - a.entry.at);
}

/** shop-api-1's health flapping for a week: enough entries to page and virtualize. */
function many(): { entry: TimelineEntry; app: boolean; container?: string }[] {
  const next = rng("timeline-many");
  const api = containerId("shop-api-1");
  const out: { entry: TimelineEntry; app: boolean; container?: string }[] = [];
  for (let i = 0; i < 1_200; i++) {
    const secondsAgo = 4 * MIN + i * 8 * MIN + Math.floor(next() * 90);
    const healthy = i % 2 === 0;
    out.push({
      entry: event(secondsAgo, "shop-api-1", "health", healthy ? "Became healthy" : "Became unhealthy", ENGINE, api, { outcome: healthy ? "ok" : "failed", detail: { health: healthy ? "healthy" : "unhealthy" } }),
      app: true,
      container: "shop-api-1",
    });
  }
  return out;
}

const preset = flagOn("change-timeline");
const kept = scenario === "w2-change-timeline-kept";
let entries = preset && scenario !== "w2-change-timeline-empty" ? (scenario === "w2-change-timeline-many" ? many() : story()) : kept ? story() : [];
let periods: Period[] = kept
  ? [
      { from: msAgo(9 * DAY), to: msAgo(6 * DAY) },
      { from: msAgo(2 * DAY + HOUR), to: msAgo(10 * MIN) },
    ]
  : !preset
    ? []
    : scenario === "w2-change-timeline-empty"
      ? [{ from: msAgo(2 * MIN), to: null }]
      : [
          { from: msAgo(9 * DAY), to: msAgo(6 * DAY) },
          { from: msAgo(2 * DAY + HOUR), to: null },
        ];
const cleared = new Set<string>();

const subjectKey = (s: TimelineSubject) => `${s.kind}:${s.name}`;
const bytesOf = (list: TimelineEntry[]) => list.reduce((n, e) => n + JSON.stringify(e).length + 1, 0);

function timelineOf(subject: TimelineSubject): TimelineEntry[] {
  if (cleared.has(subjectKey(subject))) return [];
  return entries.filter((x) => (subject.kind === "app" ? x.app && x.entry.app === subject.name : x.container === subject.name)).map((x) => x.entry);
}

function status(): TimelineStatus {
  const subjects = new Set<string>();
  let bytes = 0;
  for (const x of entries) {
    if (x.app && x.entry.app && !cleared.has(`app:${x.entry.app}`)) {
      subjects.add(`app:${x.entry.app}`);
      bytes += JSON.stringify(x.entry).length + 1;
    }
    if (x.container && !cleared.has(`container:${x.container}`)) {
      subjects.add(`container:${x.container}`);
      bytes += JSON.stringify(x.entry).length + 1;
    }
  }
  return { on: periods.some((p) => p.to == null), bytes, files: subjects.size, periods };
}

const failure = (message: string): EngineErrorPayload => ({ code: "io", message, detail: null });

// ───────────── Logs Around This ─────────────

const NAMES = Object.keys(SERVICES);

/** What each container writes, as a line at a moment; `near` is how close it is to the entry. */
const SAYS: Record<string, (n: number, near: number) => { text: string; stderr?: boolean }> = {
  "shop-web-1": (n) => ({ text: `172.20.0.1 - - "GET /${["", "cart", "products/41", "assets/app.js"][n % 4]} HTTP/1.1" 200 ${612 + ((n * 37) % 900)} "-" "Mozilla/5.0"` }),
  "shop-api-1": (n, near) =>
    near < 2_500 ? { text: "GET /health 200 3 ms" } : { text: `${["GET /health 200 2 ms", "GET /api/products 200 18 ms", "POST /api/cart 201 31 ms", "GET /api/cart 200 9 ms"][n % 4]}` },
  "shop-worker-1": (n, near) =>
    near < 5_000
      ? { text: n % 2 ? "WARNING worker: memory at 126 MB of 128 MB" : "ERROR worker: MemoryError while loading batch 4183", stderr: true }
      : { text: `INFO worker: ${n % 2 ? `picked up batch ${4100 + n} (16 jobs)` : `job ${88_000 + n * 7} done in ${300 + ((n * 53) % 400)} ms`}` },
  "shop-db-1": (n) => ({ text: `LOG:  checkpoint ${n % 2 ? "starting: time" : `complete: wrote ${12 + (n % 30)} buffers`}` }),
  "shop-cache-1": (n) => ({ text: `1:M ${n % 2 ? "Background append only file rewriting started" : "DB saved on disk"}` }),
};

function logsAround(container: string, at: number): LogWindow {
  const name = NAMES.find((n) => containerId(n).startsWith(container) || container.startsWith(containerId(n).slice(0, 12))) ?? "shop-web-1";
  const from = at - 60_000;
  const to = at + 60_000;
  const lines: LogWindow["lines"] = [];
  for (let t = from + 1_700, n = 0; t <= to; t += 2_300, n++) {
    const said = SAYS[name](n, Math.abs(t - at));
    lines.push({ at: t, text: said.text, stderr: said.stderr ?? false });
  }
  return { from, to, lines, cut: 0 };
}

export const handlers: Record<string, Handler> = {
  timeline_list: (a) => {
    if (scenario === "w2-change-timeline-error") {
      return Promise.reject(failure("The timeline file is in use by another program. Close the program that has it open, then try again."));
    }
    // Turned on in Labs: it records from now, so there's nothing yet.
    if (!periods.some((p) => p.to == null)) periods = [...periods, { from: Date.now(), to: null }];
    const all = timelineOf(a.subject as TimelineSubject);
    const older = a.before == null ? all : all.filter((e) => e.at < a.before);
    const limit = Math.max(1, Math.min(Number(a.limit) || 200, 500));
    return { entries: older.slice(0, limit), more: older.length > limit, bytes: bytesOf(all), periods } satisfies TimelinePage;
  },
  timeline_status: () => status(),
  timeline_clear: (a) => {
    if (a.subject) cleared.add(subjectKey(a.subject as TimelineSubject));
    else {
      entries = [];
      cleared.clear();
      periods = periods.some((p) => p.to == null) ? [{ from: Date.now(), to: null }] : [];
    }
    return status();
  },
  timeline_logs: (a) => logsAround(String(a.container), Number(a.at)),
};
