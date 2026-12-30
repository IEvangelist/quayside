/**
 * Following a flood (docs/specs/retro-0.12.md, retro-logs) in the demo.
 *
 * The backend sends a Logs tab at most 5,000 lines a tick from its follows; past that it holds the
 * newest 5,000, drops the rest and sends a marker saying how many it skipped
 * (src-tauri/src/logquery/outbox.rs). These scenarios do the same to shop-api-1's Logs tab, so the
 * marker, a tab at its 50,000-line cap, and following past the cap can be seen, tested, measured
 * and captured:
 *
 * - `retro-logs-flood`: a health check starts logging in a loop and writes 22,345 lines in one
 *   tick. The tab gets the first 5,000, then "Skipped 12,345 lines to keep up" and the newest
 *   5,000, then a line a second again. The query `-health` hides the noise and keeps the gap.
 * - `retro-logs-full`: a burst of 50,000 lines, within the allowance each tick, fills the tab past
 *   its 50,000-line cap; then it follows a line a second, dropping the oldest for each.
 */
import type { LogLine } from "../../../src/lib/api";
import { logSource } from "../logs";
import { job, sender, type Args, type Handler } from "../plumbing";
import { defOf, scenario } from "../world";
import { feedLogView } from "./w2-log-queries";

export const scenarios = {
  "retro-logs-flood": "shop-api-1's health check logs in a loop: its Logs tab skips 12,345 lines to keep up, then follows a line a second",
  "retro-logs-full": "shop-api-1 writes 50,000 lines at once: its Logs tab fills to its 50,000-line cap, then follows a line a second",
};

const flood = scenario === "retro-logs-flood";
const full = scenario === "retro-logs-full";

/** As the backend's outbox: lines sent as they're read, and the most a view takes in a tick. */
const BATCH = 500;
const TICK_LINES = 5_000;
const TICK_MS = 100;

const HOST = "2f6a9c1d04b8";

/** A health check's request log, as shop-api-1's pino writes it. */
function health(t: number, n: number): LogLine {
  const id = (0x5000_0000 + n).toString(16);
  const ms = 1 + (n % 3);
  const msg = `GET /health 200 in ${ms} ms`;
  return {
    stream: "stdout",
    timestamp: new Date(t).toISOString(),
    text: JSON.stringify({ level: 30, time: Math.floor(t), pid: 1, hostname: HOST, req: { id, method: "GET", url: "/health" }, res: { statusCode: 200 }, responseTime: ms, msg }),
    level: "info",
    format: "json",
    flavor: "pino",
    message: msg,
    fields: [
      ["req.id", id],
      ["req.method", "GET"],
      ["req.url", "/health"],
      ["res.statusCode", "200"],
      ["responseTime", String(ms)],
      ["pid", "1"],
      ["hostname", HOST],
    ],
  };
}

const chunks = <T,>(list: T[], size: number) => Array.from({ length: Math.ceil(list.length / size) }, (_, i) => list.slice(i * size, (i + 1) * size));

/**
 * What the backend sends of `lines` read within one tick: the first `TICK_LINES` as they're read,
 * in batches, and at the next tick a marker for what it dropped and the newest `TICK_LINES`.
 */
function capped(lines: LogLine[]): { now: LogLine[][]; next: LogLine[] } {
  const rest = lines.slice(TICK_LINES);
  const kept = rest.slice(-TICK_LINES).map((l) => ({ ...l }));
  const dropped = rest.length - kept.length;
  if (!dropped) return { now: chunks(lines.slice(0, TICK_LINES), BATCH), next: kept };
  // A stack frame whose entry was dropped starts an entry of its own.
  const started = new Set<string>();
  for (const line of kept) {
    if (!started.has(line.stream)) line.cont = false;
    started.add(line.stream);
  }
  const marker: LogLine = { stream: "stdout", timestamp: rest[dropped - 1].timestamp, text: "", skipped: dropped };
  return { now: chunks(lines.slice(0, TICK_LINES), BATCH), next: [marker, ...kept] };
}

/** shop-api-1's follow in these scenarios: its history, the flood or the fill, then a line every second or so. */
function follow(args: Args): Promise<void> {
  const source = logSource(args.id)!;
  const out = sender<LogLine[]>(args.onLines);
  // Through the Logs tab's view, numbered and marked as the backend's are; a marker isn't a line.
  const send = (batch: LogLine[]) => out(batch[0]?.skipped ? [batch[0], ...feedLogView(args.view, batch.slice(1))] : feedLogView(args.view, batch));
  return job<void>(args.jobId, () => {
    const timers: number[] = [];
    const after = (ms: number, then: () => void) => void timers.push(window.setTimeout(then, ms));
    const live = () => {
      send(source.live!());
      after(source.every * (0.5 + Math.random()), live);
    };
    after(60, () => {
      const history = source.history(Number(args.tail ?? 1000));
      if (history.length) send(history);
      if (flood) {
        after(900, () => {
          const start = Date.now();
          const lines = Array.from({ length: TICK_LINES + 17_345 }, (_, n) => health(start + (n * TICK_MS) / 22_345, n));
          const { now, next } = capped(lines);
          now.forEach(send);
          after(TICK_MS, () => {
            send(next);
            after(source.every, live);
          });
        });
      } else if (full) {
        // 50,000 lines in ten ticks of 5,000, each within the allowance, so none are skipped.
        const start = Date.now() - 10 * TICK_LINES;
        for (let tick = 0; tick < 10; tick++) {
          after(300 + tick * TICK_MS, () => chunks(Array.from({ length: TICK_LINES }, (_, i) => health(start + tick * TICK_LINES + i, tick * TICK_LINES + i)), BATCH).forEach(send));
        }
        after(300 + 10 * TICK_MS + source.every, live);
      }
    });
    return () => timers.forEach((t) => window.clearTimeout(t));
  });
}

export const wraps: Record<string, (base: Handler) => Handler> = {
  logs_follow: (base) => (args) => ((flood || full) && defOf(String(args.id))?.name === "shop-api-1" && logSource(String(args.id))?.live ? follow(args) : base(args)),
};
