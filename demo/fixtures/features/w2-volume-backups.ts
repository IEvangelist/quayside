/**
 * Save points and backups (docs/specs/w2-volume-backups.md). shop's volumes have save points from
 * Apply Changes, an image update, a restore and one taken by hand, a nightly encrypted backup to a
 * folder and one sent to a registry, so the Save Points and Backups tabs, Restore, Import, the
 * schedule and Settings all work in the demo. Every engine gets its own copy of the same history.
 */
import type { EngineErrorPayload, EngineKind } from "../../../src/lib/api";
import type {
  Backup,
  BackupFrom,
  BackupKey,
  BackupTo,
  Encrypt,
  Hold,
  ImportInto,
  Inspected,
  RestoreTarget,
  SavePoint,
  SavePointSettings,
  Schedule,
  ScheduleDraft,
  ScheduleRun,
  Taken,
  Transfer,
  Trigger,
} from "../../../src/lib/savepoints";
import { internals, job, sender, type Handler } from "../plumbing";
import { DAY, HOUR, MIN, hex, msAgo, sha } from "../util";
import { containerList, scenario, volumeSize, volumeUsers, volumes } from "../world";

export const scenarios = {
  "w2-volume-backups-empty": "No save points, backups, schedules or kept passphrases yet; automatic save points are on.",
  "w2-volume-backups-off": "Automatic save points turned off in Settings, with one save point taken by hand.",
  "w2-volume-backups-error": "The engine doesn't answer when Quayside lists save points and backups, and the registry refuses a push.",
  "w2-volume-backups-full": "The engine's disk is nearly full, so a new save point doesn't fit.",
};

const is = (name: string) => scenario === `w2-volume-backups-${name}`;
const NAMES: Record<EngineKind, string> = { wslc: "WSL Containers", docker: "Docker Engine", podman: "Podman", apple: "Apple Containers", windows: "Windows Containers" };
const GB = 1_000_000_000;
const FOLDER = "C:\\Users\\dev\\Backups";
const REGISTRY = "ghcr.io/dev/backups";
/** Save points Apply Changes to shop took together, restored as one. */
export const APPLY_GROUP = "7d2f0c9a41b83e56";
const KEY = "3c9e5a7f1b2d4e60";

const fail = (code: EngineErrorPayload["code"], message: string, detail: string | null = null): EngineErrorPayload => ({ code, message, detail });
const emit = (event: string, payload: unknown) => void internals().invoke("plugin:event|emit", { event, payload });
/** A fresh copy, as the backend's JSON is, so the UI's cache sees what changed in place here. */
const clone = <T,>(value: T): T => structuredClone(value);

function bytesText(n: number) {
  const units = ["B", "kB", "MB", "GB", "TB"];
  let value = n;
  let unit = 0;
  while (value >= 1000 && unit < units.length - 1) {
    value /= 1000;
    unit++;
  }
  return unit === 0 || value >= 100 ? `${value.toFixed(0)} ${units[unit]}` : `${value.toFixed(1)} ${units[unit]}`;
}

/** `20261221-160400`, in UTC, as the backend names save points and backups. */
function stamp(ms: number) {
  const d = new Date(ms);
  const two = (n: number) => String(n).padStart(2, "0");
  return `${d.getUTCFullYear()}${two(d.getUTCMonth() + 1)}${two(d.getUTCDate())}-${two(d.getUTCHours())}${two(d.getUTCMinutes())}${two(d.getUTCSeconds())}`;
}
/** On the minute, so names stay put between reloads within a minute. */
const minuteAgo = (seconds: number) => Math.floor(msAgo(seconds) / 60_000) * 60_000;
const idFor = (volume: string, at: number) => `quayside-sp-${volume}-${stamp(at)}`;

/** How big the volume was when each kind was taken, against its size now: older copies are a little smaller. */
const GREW: Record<Trigger["kind"], number> = { manual: 0.97, applyChanges: 0.99, imageUpdate: 0.94, agent: 0.98, restore: 1, import: 1, found: 0.9 };

function point(engine: EngineKind, volume: string, at: number, trigger: Trigger, extra: Partial<SavePoint> = {}): SavePoint {
  return {
    id: idFor(volume, at),
    engine,
    volume,
    createdMs: at,
    sizeBytes: Math.round(volumeSize(volume) * GREW[trigger.kind]),
    trigger,
    hold: "stopped",
    held: volumeUsers(volume).map((u) => u.name),
    labels: {},
    xattrFiles: 0,
    tookMs: 1200 + (volumeSize(volume) / 40_000_000) * 1000,
    ...extra,
  };
}

interface World {
  points: SavePoint[];
  backups: Backup[];
}

const worlds = new Map<EngineKind, World>();
let settings: SavePointSettings = { automatic: !is("off"), keep: 3, maxTotalBytes: 10 * GB, maxVolumeBytes: GB };
let keys: BackupKey[] = is("empty") ? [] : [{ id: KEY, volume: "shop_pgdata", createdMs: msAgo(9 * DAY) }];
let schedules: Schedule[] | null = null;

function seed(engine: EngineKind): World {
  if (is("empty") || is("full") || is("error")) return { points: [], backups: [] };
  if (is("off")) return { points: [point(engine, "shop_pgdata", minuteAgo(2 * DAY), { kind: "manual" }, { note: "Before the orders migration" })], backups: [] };
  const applied = minuteAgo(26 * MIN);
  const restored = minuteAgo(20 * HOUR);
  const points: SavePoint[] = [
    point(engine, "shop_pgdata", applied, { kind: "applyChanges", app: "shop" }, { group: APPLY_GROUP, app: "shop" }),
    point(engine, "shop_redis-data", applied, { kind: "applyChanges", app: "shop" }, { group: APPLY_GROUP, app: "shop" }),
    point(engine, "shop_pgdata", restored, { kind: "restore", from: idFor("shop_pgdata", minuteAgo(DAY + 3 * HOUR)) }),
    point(engine, "shop_pgdata", minuteAgo(DAY + 3 * HOUR), { kind: "manual" }, { note: "Before the orders migration", restoredMs: restored }),
    point(engine, "shop_pgdata", minuteAgo(3 * DAY + 5 * HOUR), { kind: "imageUpdate", image: "postgres:17-alpine" }),
    point(engine, "scratch-home", minuteAgo(4 * DAY), { kind: "manual" }, { hold: "running", held: [], xattrFiles: 3 }),
  ];
  const nightly = (daysAgo: number): Backup => {
    const at = minuteAgo(daysAgo * DAY + 14 * HOUR + 30 * MIN);
    return {
      id: hex(`backup:${engine}:${daysAgo}`, 16),
      engine,
      volume: "shop_pgdata",
      createdMs: at,
      destination: { kind: "folder", file: `${FOLDER}\\shop_pgdata-${stamp(at)}.tar.zst.age` },
      bytes: 14_200_000 - daysAgo * 90_000,
      tarBytes: 63_100_000 - daysAgo * 400_000,
      encrypted: true,
      schedule: "e4b1c07d93a25f68",
      tookMs: 4800,
    };
  };
  const pushed = minuteAgo(2 * DAY + 3 * HOUR);
  const backups: Backup[] = [
    nightly(0),
    nightly(1),
    {
      id: hex(`backup:${engine}:registry`, 16),
      engine,
      volume: "shop_pgdata",
      createdMs: pushed,
      destination: { kind: "registry", reference: `${REGISTRY}:shop_pgdata-${stamp(pushed)}`, digest: sha(`backup:${engine}:registry`) },
      bytes: 13_800_000,
      tarBytes: 62_400_000,
      encrypted: false,
      tookMs: 7300,
    },
  ];
  return { points, backups };
}

const worldOf = (engine: EngineKind) => {
  let w = worlds.get(engine);
  if (!w) worlds.set(engine, (w = seed(engine)));
  return w;
};

function scheduleList(): Schedule[] {
  if (schedules) return schedules;
  if (is("empty") || is("off") || is("full") || is("error")) return (schedules = []);
  const last = minuteAgo(14 * HOUR + 30 * MIN);
  return (schedules = [
    {
      id: "e4b1c07d93a25f68",
      engine: "wslc",
      volume: "shop_pgdata",
      folder: FOLDER,
      every: "day",
      keep: 7,
      key: KEY,
      stop: false,
      enabled: true,
      createdMs: msAgo(9 * DAY),
      nextMs: last + DAY * 1000,
      last: { atMs: last, status: "done", message: `Wrote shop_pgdata-${stamp(last)}.tar.zst.age (14.2 MB) in 4.8 s.`, file: `${FOLDER}\\shop_pgdata-${stamp(last)}.tar.zst.age`, bytes: 14_200_000 },
    },
  ]);
}

const changed = (engine: EngineKind) => emit("savepoint://changed", { engine });

/** Steps `gap` ms apart, then `finish`; the job is cancellable like the backend's. */
function steps<T>(jobId: string | undefined, gap: number, lines: (() => void)[], finish: () => T | EngineErrorPayload): Promise<T> {
  return job<T>(jobId, (resolve, reject) => {
    const timers = lines.map((line, i) => window.setTimeout(line, 80 + i * gap));
    timers.push(
      window.setTimeout(
        () => {
          const result = finish();
          if (result && typeof result === "object" && "code" in result && "message" in result) reject(result as EngineErrorPayload);
          else resolve(result as T);
        },
        80 + lines.length * gap,
      ),
    );
    return () => timers.forEach((t) => window.clearTimeout(t));
  });
}

function noSuchVolume(volume: string) {
  return !volumes.some((v) => v.name === volume) ? fail("invalidInput", `There's no volume named ${volume}.`) : null;
}

/** What the registry's 401 or 403 says, as the backend words it. */
function denied(reference: string) {
  const [registry, ...rest] = reference.split("/");
  return fail("invalidInput", `${registry} didn't let Quayside push to ${rest.join("/").replace(/:.*$/, "")}. Sign in with an account that can write to it, in Settings > Registries or with \`docker login\`.`);
}

function noRoom(volume: string) {
  return fail("invalidInput", `The engine's disk has 2.3 GB free, and a ${bytesText(volumeSize(volume))} copy would leave less than the 2.0 GB Quayside keeps free.`);
}

function holdProblem(engine: EngineKind, hold: Hold, running: string[]) {
  if (hold === "paused" && running.length && (engine === "wslc" || engine === "apple"))
    return fail("unsupported", engine === "wslc" ? "WSL Containers can't pause containers yet." : "Apple's containers can't pause containers.");
  return null;
}

/**
 * Copies `list` as the backend would: holding what runs (the whole app for an app's save point),
 * measuring, copying, releasing.
 */
function copying(engine: EngineKind, list: string[], hold: Hold, say: (line: string) => void, app?: string) {
  const running = app
    ? containerList()
        .filter((c) => c.composeProject === app && c.state === "running")
        .map((c) => c.name)
    : [...new Set(list.flatMap((v) => volumeUsers(v).filter((u) => u.running).map((u) => u.name)))];
  const held = hold === "running" ? [] : running;
  const verb = hold === "paused" ? ["Pausing", "Resuming"] : ["Stopping", "Starting"];
  return {
    held,
    lines: [
      ...held.map((c) => () => say(`${verb[0]} ${c}`)),
      ...list.flatMap((v) => [() => say(`Measuring ${v}`), () => say(`Copying ${bytesText(volumeSize(v))} from ${v}`)]),
      ...held.map((c) => () => say(`${verb[1]} ${c}`)),
    ],
    problem: holdProblem(engine, hold, running),
  };
}

function restorePlan(engine: EngineKind, target: RestoreTarget) {
  const w = worldOf(engine);
  const chosen = target.kind === "one" ? w.points.filter((p) => p.id === target.id) : w.points.filter((p) => p.group === target.group);
  if (chosen.length === 0) throw fail("invalidInput", "That save point is gone. Someone may have deleted it from another window.");
  const vols = chosen.map((p) => p.volume);
  return {
    savePoints: chosen,
    missing: vols.filter((v) => !volumes.some((x) => x.name === v)),
    stops: [...new Set(vols.flatMap((v) => volumeUsers(v).filter((u) => u.running).map((u) => u.name)))],
  };
}

/** What a file looks like to `backup_inspect`, from its name and the history. */
function inspectFile(path: string): Inspected {
  const file = path.split(/[\\/]/).pop() ?? path;
  const known = [...worlds.values()].flatMap((w) => w.backups).find((b) => b.destination.kind === "folder" && (b.destination.file === path || b.destination.file === path.replace(/\.json$/, ".tar.zst.age") || b.destination.file === path.replace(/\.json$/, ".tar.zst")));
  const volume = known?.volume ?? /^(.+?)-\d{8}-\d{6}\.tar/.exec(file)?.[1] ?? null;
  if (file.endsWith(".tar")) return { kind: "file", archive: path, manifest: null, volume: file.replace(/\.tar$/, ""), bytes: 61_300_000, encrypted: false, keyKnown: false, format: "tar" };
  if (!/\.tar\.zst(\.age)?$|\.json$/.test(file)) throw fail("invalidInput", `${file} isn't a volume backup. Choose a .tar.zst or .tar.zst.age from Back Up, its .json manifest, or a .tar from Export.`);
  const encrypted = known?.encrypted ?? file.endsWith(".age");
  const createdMs = known?.createdMs ?? msAgo(5 * DAY);
  return {
    kind: "file",
    archive: known?.destination.kind === "folder" ? known.destination.file : path.replace(/\.json$/, encrypted ? ".tar.zst.age" : ".tar.zst"),
    manifest: {
      format: "quayside.volume-backup",
      version: 1,
      volume: volume ?? "data",
      engine: known?.engine ?? "wslc",
      createdMs,
      created: new Date(createdMs).toISOString(),
      labels: {},
      archive: file,
      mediaType: encrypted ? "application/vnd.quayside.volume.v1.tar+zstd+age" : "application/vnd.quayside.volume.v1.tar+zstd",
      bytes: known?.bytes ?? 14_000_000,
      sha256: hex(`sha:${path}`),
      tarBytes: known?.tarBytes ?? 62_000_000,
      encrypted,
      key: encrypted && volume === "shop_pgdata" ? KEY : undefined,
      quayside: "0.12.0",
    },
    volume,
    bytes: known?.bytes ?? 14_000_000,
    encrypted,
    keyKnown: encrypted && keys.some((k) => k.volume === volume),
    format: encrypted ? "age" : "zstd",
  };
}

function inspectRegistry(reference: string): Inspected {
  if (!/^[a-z0-9.-]+(:\d+)?\/[^\s:@]+[:@][^\s]+$/i.test(reference)) throw fail("invalidInput", `${reference} isn't a backup reference. Use one like ${REGISTRY}:shop_pgdata-20261219-173012.`);
  const known = [...worlds.values()].flatMap((w) => w.backups).find((b) => b.destination.kind === "registry" && b.destination.reference === reference);
  if (!known && !reference.startsWith(REGISTRY)) throw fail("command", `${reference.split("/")[0]} says ${reference} doesn't exist.`, "MANIFEST_UNKNOWN: manifest unknown");
  const volume = /:([^:]+?)-\d{8}-\d{6}$/.exec(reference)?.[1] ?? null;
  return {
    kind: "registry",
    reference,
    digest: known?.destination.kind === "registry" ? known.destination.digest : sha(`ref:${reference}`),
    volume,
    created: new Date(known?.createdMs ?? msAgo(2 * DAY)).toISOString(),
    bytes: known?.bytes ?? 13_800_000,
    tarBytes: known?.tarBytes ?? 62_400_000,
    encrypted: known?.encrypted ?? false,
    keyKnown: false,
  };
}

function transfer(say: (p: Transfer) => void, step: string, total: number, parts = 4) {
  return Array.from({ length: parts }, (_, i) => () => say({ step, doneBytes: Math.round((total * (i + 1)) / parts), totalBytes: total }));
}

/** A scheduled run, as the runner does it: a job in Activity, a backup in the history. */
function runSchedule(s: Schedule, onDone: (run: ScheduleRun) => void) {
  const jobId = `schedule-${s.id}-${Date.now()}`;
  const title = `Back up ${s.volume} on its schedule`;
  emit("savepoint://job", { phase: "started", jobId, engine: s.engine, title });
  const total = volumeSize(s.volume);
  const lines = [`Measuring ${s.volume}`, `Reading ${s.volume} · ${bytesText(total / 2)} of ${bytesText(total)}`, `Reading ${s.volume} · ${bytesText(total)} of ${bytesText(total)}`];
  lines.forEach((line, i) => window.setTimeout(() => emit("savepoint://job", { phase: "progress", jobId, line }), 120 + i * 260));
  window.setTimeout(
    () => {
      const at = Date.now();
      const missing = s.folder.startsWith("E:");
      const file = `${s.folder}\\${s.volume}-${stamp(at)}.tar.zst${s.key ? ".age" : ""}`;
      const bytes = Math.round(total * 0.23);
      const run: ScheduleRun = missing
        ? { atMs: at, status: "skipped", message: `${s.folder} isn't there. Is the drive plugged in?` }
        : { atMs: at, status: "done", message: `Wrote ${file.split("\\").pop()} (${bytesText(bytes)}) in 2.4 s.`, file, bytes };
      if (!missing)
        worldOf(s.engine).backups.unshift({ id: hex(`backup:${at}`, 16), engine: s.engine, volume: s.volume, createdMs: at, destination: { kind: "folder", file }, bytes, tarBytes: total, encrypted: !!s.key, schedule: s.id, tookMs: 2400 });
      s.last = run;
      s.nextMs = at + (s.every === "hour" ? HOUR : s.every === "day" ? DAY : 7 * DAY) * 1000;
      emit("savepoint://job", { phase: "finished", jobId, engine: s.engine, title, status: run.status, message: run.message, schedule: s.id, volume: s.volume });
      changed(s.engine);
      onDone(run);
    },
    120 + lines.length * 260,
  );
}

export const dialogs: Record<string, () => unknown> = {
  "Back up shop_pgdata to…": () => FOLDER,
  "Back up shop_redis-data to…": () => FOLDER,
  "Back up scratch-home to…": () => FOLDER,
  "Import a backup": () => `${FOLDER}\\shop_pgdata-${stamp(minuteAgo(14 * HOUR + 30 * MIN))}.tar.zst.age`,
};

export const handlers: Record<string, Handler> = {
  savepoints_list: (a) => {
    if (is("error")) return Promise.reject(fail("command", `${NAMES[a.engine as EngineKind]} didn't answer in 30 s.`, "wslc volume ls --format json: timed out"));
    const w = worldOf(a.engine as EngineKind);
    const list = [...w.points].filter((p) => !a.volume || p.volume === a.volume).sort((x, y) => y.createdMs - x.createdMs);
    return clone({ savePoints: list, usedBytes: w.points.reduce((n, p) => n + (p.sizeBytes ?? 0), 0), count: w.points.length, settings });
  },
  savepoint_take: (a) => {
    const engine = a.engine as EngineKind;
    const volume = String(a.volume);
    const say = sender<string>(a.onOutput);
    const missing = noSuchVolume(volume);
    if (missing) return Promise.reject(missing);
    const { held, lines, problem } = copying(engine, [volume], a.hold as Hold, say);
    if (problem) return Promise.reject(problem);
    if (is("full")) return steps<SavePoint>(a.jobId, 300, [() => say(`Measuring ${volume}`)], () => noRoom(volume));
    return steps<SavePoint>(a.jobId, 300, lines, () => {
      const p = point(engine, volume, Date.now(), { kind: "manual" }, { hold: held.length ? (a.hold as Hold) : "running", held, note: a.note ? String(a.note) : undefined, tookMs: 1600 });
      worldOf(engine).points.unshift(p);
      return p;
    });
  },
  savepoint_take_app: (a) => {
    const engine = a.engine as EngineKind;
    const app = String(a.app);
    const say = sender<string>(a.onOutput);
    const list = app === "shop" ? ["shop_pgdata", "shop_redis-data"] : app === "blog" ? ["blog_content", "blog_db"] : [];
    if (list.length === 0) return Promise.reject(fail("invalidInput", `${app}'s containers don't mount any named volumes, so there's nothing to save.`));
    const { held, lines, problem } = copying(engine, list, a.hold as Hold, say, app);
    if (problem) return Promise.reject(problem);
    if (is("full")) return steps<Taken>(a.jobId, 300, [() => say(`Measuring ${list[0]}`)], () => fail("command", `Quayside couldn't take a save point of ${app}.`, list.map((v) => `${v}: ${noRoom(v).message}`).join("\n")));
    return steps<Taken>(a.jobId, 260, lines, () => {
      const at = Date.now();
      const group = hex(`group:${at}`, 16);
      const taken = list.map((v) => point(engine, v, at, { kind: "manual" }, { group, app, hold: held.length ? (a.hold as Hold) : "running", held }));
      worldOf(engine).points.unshift(...taken);
      return { taken, skipped: [] };
    });
  },
  savepoint_restore_plan: (a) => clone(restorePlan(a.engine as EngineKind, a.target as RestoreTarget)),
  savepoint_restore: (a) => {
    const engine = a.engine as EngineKind;
    const target = a.target as RestoreTarget;
    const say = sender<string>(a.onOutput);
    let plan: ReturnType<typeof restorePlan>;
    try {
      plan = restorePlan(engine, target);
    } catch (e) {
      return Promise.reject(e);
    }
    const lines = [
      ...plan.stops.map((c) => () => say(`Stopping ${c}`)),
      ...(a.keep ? plan.savePoints.flatMap((p) => [() => say(`Measuring ${p.volume}`), () => say(`Copying ${bytesText(volumeSize(p.volume))} from ${p.volume}`)]) : []),
      ...plan.savePoints.map((p) => () => say(`Restoring ${p.volume} from ${p.id}`)),
      ...plan.stops.map((c) => () => say(`Starting ${c}`)),
    ];
    return steps(a.jobId, 280, lines, () => {
      const at = Date.now();
      const w = worldOf(engine);
      const kept = a.keep ? plan.savePoints.map((p) => point(engine, p.volume, at, { kind: "restore", from: p.id }, { group: plan.savePoints.length > 1 ? hex(`undo:${at}`, 16) : undefined })) : [];
      for (const p of plan.savePoints) p.restoredMs = at;
      w.points.unshift(...kept);
      return { volumes: plan.savePoints.map((p) => p.volume), kept, restarted: plan.stops };
    });
  },
  savepoint_delete: (a) => {
    const w = worldOf(a.engine as EngineKind);
    const ids = new Set(a.ids as string[]);
    w.points = w.points.filter((p) => !ids.has(p.id));
    return null;
  },
  savepoint_settings: () => clone(settings),
  savepoint_settings_save: (a) => {
    const s = a.settings as SavePointSettings;
    settings = { automatic: s.automatic, keep: Math.min(50, Math.max(1, s.keep)), maxTotalBytes: Math.max(GB, s.maxTotalBytes), maxVolumeBytes: Math.max(GB / 10, s.maxVolumeBytes) };
    return settings;
  },
  backup_run: (a) => {
    const engine = a.engine as EngineKind;
    const volume = String(a.volume);
    const to = a.to as BackupTo;
    const encrypt = a.encrypt as Encrypt | null;
    const report = sender<Transfer>(a.onProgress);
    const missing = noSuchVolume(volume);
    if (missing) return Promise.reject(missing);
    if (to.kind === "folder" && to.folder.startsWith("E:")) return Promise.reject(fail("invalidInput", `${to.folder} isn't there. Is the drive plugged in?`));
    if (to.kind === "registry" && is("error")) return Promise.reject(denied(to.reference));
    const total = volumeSize(volume);
    const registry = to.kind === "registry" ? to.reference.split("/")[0] : "";
    const step = to.kind === "folder" ? `Reading ${volume}` : `Sending ${volume} to ${registry}`;
    const running = volumeUsers(volume).filter((u) => u.running).map((u) => u.name);
    const stops = a.stop ? running : [];
    const lines = [
      ...stops.map((c) => () => report({ step: `Stopping ${c}`, doneBytes: 0, totalBytes: null })),
      () => report({ step: `Measuring ${volume}`, doneBytes: 0, totalBytes: null }),
      ...transfer(report, step, total),
      ...stops.map((c) => () => report({ step: `Starting ${c}`, doneBytes: 0, totalBytes: null })),
    ];
    return steps<Backup>(a.jobId, 320, lines, () => {
      const at = Date.now();
      const encrypted = !!encrypt;
      if (encrypt?.passphrase && encrypt.remember) keys = [{ id: hex(`key:${at}`, 16), volume, createdMs: at }, ...keys];
      const tag = `${volume}-${stamp(at)}`;
      const b: Backup = {
        id: hex(`backup:${at}`, 16),
        engine,
        volume,
        createdMs: at,
        destination:
          to.kind === "folder"
            ? { kind: "folder", file: `${to.folder.replace(/[\\/]+$/, "")}\\${tag}.tar.zst${encrypted ? ".age" : ""}` }
            : { kind: "registry", reference: to.reference.includes(":", to.reference.indexOf("/")) ? to.reference : `${to.reference}:${tag}`, digest: sha(`push:${at}`) },
        bytes: Math.round(total * 0.23),
        tarBytes: total,
        encrypted,
        tookMs: 2600,
      };
      worldOf(engine).backups.unshift(b);
      return b;
    });
  },
  backup_probe: (a) => {
    const reference = String(a.reference);
    const registry = reference.split("/")[0];
    if (is("error")) return Promise.reject(denied(reference));
    if (!reference.includes("/")) return Promise.reject(fail("invalidInput", `${reference} isn't a repository. Use one like ${REGISTRY}.`));
    return Promise.resolve(`${registry} lets Quayside write to ${reference.slice(registry.length + 1).replace(/:.*$/, "")}.`);
  },
  backup_inspect: (a) => {
    const from = a.from as BackupFrom;
    try {
      return Promise.resolve(from.kind === "file" ? inspectFile(from.path) : inspectRegistry(from.reference));
    } catch (e) {
      return Promise.reject(e);
    }
  },
  backup_import: (a) => {
    const engine = a.engine as EngineKind;
    const from = a.from as BackupFrom;
    const into = a.into as ImportInto;
    const report = sender<Transfer>(a.onProgress);
    let found: Inspected;
    try {
      found = from.kind === "file" ? inspectFile(from.path) : inspectRegistry(from.reference);
    } catch (e) {
      return Promise.reject(e);
    }
    const passphrase = a.passphrase ? String(a.passphrase) : null;
    if (found.encrypted && !found.keyKnown && (!passphrase || passphrase.includes("wrong"))) return Promise.reject(fail("invalidInput", "The passphrase doesn't open this backup."));
    const target = into.kind === "new" ? into.name : into.volume;
    if (into.kind === "new" && volumes.some((v) => v.name === target)) return Promise.reject(fail("invalidInput", `A volume named ${target} already exists. Choose another name, or replace what's in it.`));
    const total = found.kind === "file" ? (found.manifest?.tarBytes ?? found.bytes) : (found.tarBytes ?? found.bytes);
    const name = from.kind === "file" ? (from.path.split(/[\\/]/).pop() ?? from.path) : from.reference;
    const keep = into.kind === "replace" && into.keep;
    const stops = into.kind === "replace" ? volumeUsers(target).filter((u) => u.running).map((u) => u.name) : [];
    const lines = [
      ...stops.map((c) => () => report({ step: `Stopping ${c}`, doneBytes: 0, totalBytes: null })),
      ...(keep ? [() => report({ step: `Copying ${bytesText(volumeSize(target))} from ${target}`, doneBytes: 0, totalBytes: null })] : []),
      ...transfer(report, `Reading ${name} into ${target}`, total),
      ...stops.map((c) => () => report({ step: `Starting ${c}`, doneBytes: 0, totalBytes: null })),
    ];
    return steps(a.jobId, 320, lines, () => {
      const at = Date.now();
      if (into.kind === "new") volumes.push({ name: target, driver: "local", mountpoint: `/var/lib/docker/volumes/${target}/_data`, createdAt: Math.floor(at / 1000) });
      const kept = keep ? point(engine, target, at, { kind: "import", from: name }) : null;
      if (kept) worldOf(engine).points.unshift(kept);
      return { volume: target, tarBytes: total, verified: found.kind === "registry" || !!(found.kind === "file" && found.manifest), kept };
    });
  },
  backups_list: (a) => {
    if (is("error")) return Promise.reject(fail("command", `${NAMES[a.engine as EngineKind]} didn't answer in 30 s.`, "wslc volume ls --format json: timed out"));
    return clone(
      worldOf(a.engine as EngineKind)
        .backups.filter((b) => !a.volume || b.volume === a.volume)
        .sort((x, y) => y.createdMs - x.createdMs),
    );
  },
  backup_schedules: () => clone(scheduleList()),
  backup_schedule_save: (a) => {
    const d = a.draft as ScheduleDraft;
    const list = scheduleList();
    if (!d.folder.trim()) return Promise.reject(fail("invalidInput", "Choose a folder to back up to."));
    let key = d.encrypt ? d.key : undefined;
    if (d.encrypt && d.passphrase) {
      if (d.passphrase.length < 8) return Promise.reject(fail("invalidInput", "Use a passphrase of at least 8 characters."));
      key = hex(`key:${Date.now()}`, 16);
      keys = [{ id: key, volume: d.volume, createdMs: Date.now() }, ...keys];
    }
    const existing = d.id ? list.find((s) => s.id === d.id) : undefined;
    const s: Schedule = existing
      ? Object.assign(existing, { folder: d.folder, every: d.every, keep: d.keep, key, stop: d.stop, enabled: d.enabled })
      : { id: hex(`schedule:${Date.now()}`, 16), engine: d.engine, volume: d.volume, folder: d.folder, every: d.every, keep: d.keep, key, stop: d.stop, enabled: d.enabled, createdMs: Date.now(), nextMs: Date.now() };
    if (!existing) {
      list.push(s);
      runSchedule(s, () => undefined);
    }
    return clone(s);
  },
  backup_schedule_remove: (a) => {
    schedules = scheduleList().filter((s) => s.id !== a.id);
    return null;
  },
  backup_schedule_run: (a) => {
    const s = scheduleList().find((x) => x.id === a.id);
    if (!s) return Promise.reject(fail("invalidInput", "That schedule is gone."));
    return new Promise<ScheduleRun>((resolve) => runSchedule(s, resolve));
  },
  backup_keys: () => clone(keys),
  backup_key_forget: (a) => {
    const used = scheduleList().find((s) => s.key === a.id);
    if (used) return Promise.reject(fail("invalidInput", `The schedule backing up ${used.volume} uses this passphrase. Remove the schedule or turn off its encryption first.`));
    keys = keys.filter((k) => k.id !== a.id);
    return null;
  },
};
