/**
 * Container output, already read the way Quayside's backend reads it: levels, formats, fields,
 * ANSI styles and continuation lines. Each container has a history and keeps writing while followed.
 */
import type { LogLine, LogStyle } from "../../src/lib/api";
import { defOf } from "./world";
import { HOUR, MIN, hex, pick, rng } from "./util";

type Gen = (t: number, next: () => number) => LogLine[];

const iso = (t: number) => new Date(t).toISOString().replace(/\.(\d{3})Z$/, (_, ms) => `.${ms}${String(Math.floor((t % 1) * 1e6)).padStart(6, "0")}Z`);

/** Builds text from styled pieces, recording where each style applies. */
function styled(parts: (string | [string, Omit<LogStyle, "s" | "e">])[]): { text: string; styles: LogStyle[] } {
  let text = "";
  const styles: LogStyle[] = [];
  for (const p of parts) {
    if (typeof p === "string") text += p;
    else {
      styles.push({ s: text.length, e: text.length + p[0].length, ...p[1] });
      text += p[0];
    }
  }
  return { text, styles };
}

// ───────────── api: pino JSON ─────────────

const HOST = "2f6a9c1d04b8";
const ROUTES: [string, string, number, number][] = [
  ["GET", "/products?page=1", 200, 14],
  ["GET", "/products?q=espresso", 200, 22],
  ["GET", "/products/7d1e", 200, 6],
  ["GET", "/products/c41a", 200, 5],
  ["GET", "/cart", 200, 9],
  ["POST", "/cart/items", 201, 18],
  ["DELETE", "/cart/items/2", 204, 11],
  ["POST", "/checkout", 200, 184],
  ["GET", "/orders/10423", 200, 12],
  ["GET", "/health", 200, 3],
  ["GET", "/products/0000", 404, 4],
];

function pino(t: number, level: number, msg: string, extra: Record<string, unknown>, fields: [string, string][]): LogLine {
  const obj = { level, time: Math.floor(t), pid: 1, hostname: HOST, ...extra, msg };
  return {
    stream: "stdout",
    timestamp: iso(t),
    text: JSON.stringify(obj),
    level: level >= 50 ? "error" : level >= 40 ? "warn" : level >= 30 ? "info" : "debug",
    format: "json",
    flavor: "pino",
    message: msg,
    fields: [...fields, ["pid", "1"], ["hostname", HOST]],
  };
}

const apiStart: Gen = (t) => [
  { stream: "stderr", timestamp: iso(t), text: "(node:1) [DEP0040] DeprecationWarning: The `punycode` module is deprecated. Please use a userland alternative instead.", level: "warn" },
  { stream: "stderr", timestamp: iso(t + 1), text: "(Use `node --trace-deprecation ...` to show where the warning was created)", cont: true },
  pino(t + 40, 30, "connected to postgres", { db: { host: "db", database: "shop", pool: 10 } }, [["db.host", "db"], ["db.database", "shop"], ["db.pool", "10"]]),
  pino(t + 52, 30, "connected to redis", { cache: { url: "redis://cache:6379/0" } }, [["cache.url", "redis://cache:6379/0"]]),
  pino(t + 61, 30, "shop-api listening", { port: 3000, env: "production", version: "2.4.0" }, [["port", "3000"], ["env", "production"], ["version", "2.4.0"]]),
];

const api: Gen = (t, next) => {
  const roll = next();
  if (roll < 0.06) {
    return [pino(t, 40, "slow query", { durationMs: 812, query: "select id, name, price_cents, stock from products where name ilike $1" }, [["durationMs", "812"], ["query", "select id, name, price_cents, stock from products where name ilike $1"]])];
  }
  if (roll < 0.1) {
    const id = hex(`req${t}`, 8);
    const stack = "PaymentDeclinedError: card_declined\n    at charge (/app/dist/lib/payments.js:41:15)\n    at async checkout (/app/dist/routes/checkout.js:63:24)\n    at async /app/dist/middleware/errors.js:7:9";
    return [
      pino(t, 50, "checkout failed", { reqId: id, orderId: 10424, err: { type: "PaymentDeclinedError", message: "card_declined", stack } }, [["reqId", id], ["orderId", "10424"], ["err.type", "PaymentDeclinedError"], ["err.message", "card_declined"], ["err.stack", stack]]),
      pino(t + 2, 40, "POST /checkout 402 in 141 ms", { req: { id, method: "POST", url: "/checkout" }, res: { statusCode: 402 }, responseTime: 141 }, [["req.id", id], ["req.method", "POST"], ["req.url", "/checkout"], ["res.statusCode", "402"], ["responseTime", "141"]]),
    ];
  }
  const [method, url, status, base] = pick(next, ROUTES);
  const id = hex(`req${t}`, 8);
  const ms = Math.round(base * (0.6 + next() * 1.2));
  const line = pino(t, status >= 500 ? 50 : status >= 400 ? 40 : 30, `${method} ${url.split("?")[0]} ${status} in ${ms} ms`, { req: { id, method, url, remoteAddress: "172.20.0.4" }, res: { statusCode: status }, responseTime: ms }, [["req.id", id], ["req.method", method], ["req.url", url], ["req.remoteAddress", "172.20.0.4"], ["res.statusCode", String(status)], ["responseTime", String(ms)]]);
  return [line];
};

// ───────────── worker: structlog console, with colors ─────────────

const LEVEL_COLOR: Record<string, number> = { info: 2, warning: 3, error: 1, debug: 4 };

function structlog(t: number, level: "info" | "warning" | "error" | "debug", event: string, kv: [string, string][]): LogLine {
  const parts: (string | [string, Omit<LogStyle, "s" | "e">])[] = [[new Date(t).toISOString().replace(/\d{3}Z$/, (m) => `${m.slice(0, 3)}Z`), { a: 2 }], " [", [level.padEnd(9), { fg: LEVEL_COLOR[level], a: 1 }], "] ", [event.padEnd(30), { a: 1 }], " "];
  kv.forEach(([k, v], i) => {
    parts.push([k, { fg: 6 }], "=", [v, { fg: 5 }]);
    if (i < kv.length - 1) parts.push(" ");
  });
  const { text, styles } = styled(parts);
  return { stream: "stdout", timestamp: iso(t), text, level: level === "warning" ? "warn" : level, flavor: "structlog", message: event, fields: kv, styles };
}

const workerStart: Gen = (t) => [
  structlog(t, "info", "worker started", [["concurrency", "4"], ["queues", "['orders.fulfil', 'emails.send', 'inventory.sync', 'reports.daily']"]]),
  structlog(t + 30, "info", "connected", [["redis", "redis://cache:6379/1"], ["db", "db:5432/shop"]]),
];

const TRACEBACK = [
  "Traceback (most recent call last):",
  '  File "/srv/worker/worker/queue.py", line 88, in consume',
  "    await handler(job)",
  '  File "/srv/worker/worker/jobs/inventory.py", line 41, in sync',
  "    resp.raise_for_status()",
  '  File "/usr/local/lib/python3.12/site-packages/httpx/_models.py", line 829, in raise_for_status',
  "    raise HTTPStatusError(message, request=request, response=self)",
  "httpx.HTTPStatusError: Server error '503 Service Unavailable' for url 'https://supplier.example.com/v2/stock'",
  "For more information check: https://developer.mozilla.org/en-US/docs/Web/HTTP/Status/503",
];

const worker: Gen = (t, next) => {
  const roll = next();
  if (roll < 0.08) {
    return [
      structlog(t, "error", "job failed", [["job", "inventory.sync"], ["attempt", "2"], ["retry_in", "30s"]]),
      ...TRACEBACK.map((text, i) => {
        const line: LogLine = { stream: "stdout", timestamp: iso(t + 1 + i * 0.01), text, cont: true };
        if (text.startsWith("  File")) {
          const m = /"([^"]+)", line (\d+), in (\w+)/.exec(text)!;
          line.styles = [
            { s: text.indexOf(m[1]), e: text.indexOf(m[1]) + m[1].length, fg: 5 },
            { s: text.indexOf(m[2], text.indexOf("line")), e: text.indexOf(m[2], text.indexOf("line")) + m[2].length, fg: 6 },
            { s: text.lastIndexOf(m[3]), e: text.lastIndexOf(m[3]) + m[3].length, fg: 2 },
          ];
        } else if (text.startsWith("httpx.")) line.styles = [{ s: 0, e: text.indexOf(":"), fg: 1, a: 1 }];
        return line;
      }),
    ];
  }
  if (roll < 0.15) return [structlog(t, "warning", "supplier slow", [["endpoint", "/v2/stock"], ["elapsed_ms", String(2_400 + Math.round(next() * 900))]])];
  if (roll < 0.5) {
    const order = 10_400 + Math.floor(next() * 90);
    return [structlog(t, "info", "order fulfilled", [["order_id", String(order)], ["total", (12 + next() * 140).toFixed(2)], ["took_ms", String(40 + Math.round(next() * 90))]])];
  }
  if (roll < 0.75) return [structlog(t, "info", "email sent", [["template", pick(next, ["order-confirmation", "shipping-update", "password-reset"])], ["to", `${pick(next, ["ana", "ben", "chen", "dara", "eli"])}@example.com`]])];
  if (roll < 0.9) return [structlog(t, "debug", "heartbeat", [["slots_busy", String(Math.floor(next() * 4))], ["queue_depth", String(Math.floor(next() * 12))]])];
  return [structlog(t, "info", "inventory synced", [["skus", String(380 + Math.floor(next() * 40))], ["changed", String(Math.floor(next() * 9))]])];
};

// ───────────── web: nginx ─────────────

const AGENTS = ["Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36 Edg/143.0.0.0", "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:146.0) Gecko/20100101 Firefox/146.0", "curl/8.17.0"];
const PAGES: [string, number, number][] = [
  ["/", 200, 3_812],
  ["/assets/app-4f1c2b.js", 200, 148_211],
  ["/assets/app-9e02aa.css", 200, 21_430],
  ["/api/products?page=1", 200, 4_182],
  ["/api/cart", 200, 611],
  ["/assets/products/espresso.webp", 200, 41_870],
  ["/favicon.svg", 304, 0],
  ["/api/checkout", 200, 288],
  ["/wp-login.php", 404, 153],
];

function clf(t: number) {
  const d = new Date(t);
  const months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
  const p = (n: number) => String(n).padStart(2, "0");
  return `${p(d.getUTCDate())}/${months[d.getUTCMonth()]}/${d.getUTCFullYear()}:${p(d.getUTCHours())}:${p(d.getUTCMinutes())}:${p(d.getUTCSeconds())} +0000`;
}

const webStart: Gen = (t) =>
  [
    "2026/12/18 18:04:11 [notice] 1#1: using the \"epoll\" event method",
    "2026/12/18 18:04:11 [notice] 1#1: nginx/1.29.3",
    "2026/12/18 18:04:11 [notice] 1#1: built by gcc 14.2.0 (Alpine 14.2.0)",
    "2026/12/18 18:04:11 [notice] 1#1: OS: Linux 6.6.87.2-microsoft-standard-WSL2",
    "2026/12/18 18:04:11 [notice] 1#1: start worker processes",
  ].map((text, i) => ({ stream: "stderr", timestamp: iso(t + i), text, level: "info" as const }));

const web: Gen = (t, next) => {
  const [path, status, size] = pick(next, PAGES);
  const ua = path.startsWith("/wp") ? "Mozilla/5.0 zgrab/0.x" : pick(next, AGENTS);
  const method = path === "/api/checkout" ? "POST" : "GET";
  const text = `172.20.0.1 - - [${clf(t)}] "${method} ${path} HTTP/1.1" ${status} ${size} "http://localhost:8080/" "${ua}" "-"`;
  return [{ stream: "stdout", timestamp: iso(t), text, ...(status >= 400 ? { level: "warn" as const } : {}) }];
};

// ───────────── db: postgres ─────────────

const pg = (t: number, kind: "LOG" | "ERROR" | "DETAIL" | "STATEMENT" | "WARNING", msg: string, cont = false): LogLine => ({
  stream: "stderr",
  timestamp: iso(t),
  text: `${new Date(t).toISOString().replace("T", " ").replace("Z", " UTC")} [${kind === "LOG" ? 1 : 211}] ${kind}:  ${msg}`,
  ...(cont ? { cont: true } : { level: kind === "ERROR" ? ("error" as const) : kind === "WARNING" ? ("warn" as const) : ("info" as const) }),
});

const dbStart: Gen = (t) => [
  pg(t, "LOG", "starting PostgreSQL 17.7 on x86_64-pc-linux-musl, compiled by gcc (Alpine 14.2.0) 14.2.0, 64-bit"),
  pg(t + 2, "LOG", 'listening on IPv4 address "0.0.0.0", port 5432'),
  pg(t + 3, "LOG", 'listening on IPv6 address "::", port 5432'),
  pg(t + 5, "LOG", 'listening on Unix socket "/var/run/postgresql/.s.PGSQL.5432"'),
  pg(t + 20, "LOG", "database system was shut down at 2026-12-18 17:58:40 UTC"),
  pg(t + 31, "LOG", "database system is ready to accept connections"),
];

const db: Gen = (t, next) => {
  const roll = next();
  if (roll < 0.15) return [pg(t, "ERROR", 'duplicate key value violates unique constraint "cart_items_pkey"'), pg(t + 1, "DETAIL", `Key (cart_id, product_id)=(${hex(`c${t}`, 8)}, 7d1e) already exists.`, true), pg(t + 2, "STATEMENT", "insert into cart_items (cart_id, product_id, qty) values ($1, $2, $3)", true)];
  if (roll < 0.6) return [pg(t, "LOG", "checkpoint starting: time")];
  return [pg(t, "LOG", `checkpoint complete: wrote ${10 + Math.floor(next() * 80)} buffers (0.${Math.floor(next() * 9)}%); 0 WAL file(s) added, 0 removed, 0 recycled; write=${(2 + next() * 6).toFixed(3)} s, sync=0.0${Math.floor(next() * 9)} s, total=${(3 + next() * 6).toFixed(3)} s`)];
};

// ───────────── cache: redis ─────────────

function redisTime(t: number) {
  const d = new Date(t);
  const months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
  return `${d.getUTCDate()} ${months[d.getUTCMonth()]} ${d.getUTCFullYear()} ${d.toISOString().slice(11, 23)}`;
}
const redis = (t: number, mark: string, msg: string, pid = "1:M"): LogLine => ({ stream: "stdout", timestamp: iso(t), text: `${pid} ${redisTime(t)} ${mark} ${msg}`, level: mark === "#" ? "warn" : "info" });

const cacheStart: Gen = (t) => [
  redis(t, "*", "oO0OoO0OoO0Oo Redis is starting oO0OoO0OoO0Oo", "1:C"),
  redis(t + 1, "*", "Redis version=8.2.3, bits=64, commit=00000000, modified=1, pid=1, just started", "1:C"),
  redis(t + 2, "*", "Configuration loaded", "1:C"),
  redis(t + 3, "#", "WARNING Memory overcommit must be enabled! Without it, a background save or replication may fail under low memory condition."),
  redis(t + 5, "*", "Running mode=standalone, port=6379."),
  redis(t + 8, "*", "<search> Redis version found by RedisSearch : 8.2.3 - oss"),
  redis(t + 12, "*", "Module 'search' loaded from /usr/local/lib/redis/modules//redisearch.so"),
  redis(t + 14, "*", "Server initialized"),
  redis(t + 20, "*", "Reading RDB base file on AOF loading..."),
  redis(t + 26, "*", "DB loaded from append only file: 0.012 seconds"),
  redis(t + 27, "*", "Ready to accept connections tcp"),
];

const cache: Gen = (t, next) => {
  const pid = 400 + Math.floor(next() * 200);
  return next() < 0.5
    ? [redis(t, "*", "100 changes in 300 seconds. Saving..."), redis(t + 1, "*", `Background saving started by pid ${pid}`), redis(t + 40, "*", "DB saved on disk", `${pid}:C`), redis(t + 60, "*", "Background saving terminated with success")]
    : [redis(t, "*", "Starting automatic rewriting of AOF on 100% growth"), redis(t + 2, "*", "Background append only file rewriting started by pid " + pid), redis(t + 50, "*", "Background AOF rewrite finished successfully")];
};

// ───────────── aspire-dashboard: .NET console ─────────────

function dotnet(t: number, level: "info" | "warn" | "fail", category: string, message: string): LogLine[] {
  const { text, styles } = styled([[level, { fg: level === "info" ? 2 : level === "warn" ? 3 : 1, a: level === "fail" ? 1 : 0 }], `: ${category}[0]`]);
  return [
    { stream: "stdout", timestamp: iso(t), text, styles, level: level === "fail" ? "error" : level, flavor: ".NET", message, fields: [["category", category]] },
    { stream: "stdout", timestamp: iso(t + 0.5), text: `      ${message}`, cont: true },
  ];
}

const dashboardStart: Gen = (t) => [
  ...dotnet(t, "info", "Aspire.Dashboard.DashboardWebApplication", "Aspire version: 9.5.2+0e5d2b8d6a0b1d5e3b7c9f1a2e4d6c8b0a1f3e5d"),
  ...dotnet(t + 300, "info", "Aspire.Dashboard.DashboardWebApplication", "Now listening on: http://[::]:18888"),
  ...dotnet(t + 310, "info", "Aspire.Dashboard.DashboardWebApplication", "OTLP/gRPC listening on: http://[::]:18889"),
  ...dotnet(t + 320, "info", "Aspire.Dashboard.DashboardWebApplication", "OTLP/HTTP listening on: http://[::]:18890"),
  ...dotnet(t + 330, "warn", "Aspire.Dashboard.DashboardWebApplication", "OTLP server is unsecured. Untrusted apps can send telemetry to the dashboard. For more information, visit https://go.microsoft.com/fwlink/?linkid=2267030"),
  ...dotnet(t + 340, "warn", "Aspire.Dashboard.DashboardWebApplication", "Dashboard is unsecured. Untrusted apps can view sensitive information."),
];

const dashboard: Gen = (t, next) =>
  next() < 0.7
    ? dotnet(t, "info", "Aspire.Dashboard.Otlp.Grpc.OtlpGrpcTraceService", `Received ${1 + Math.floor(next() * 40)} spans from shop-api`)
    : dotnet(t, "info", "Aspire.Dashboard.Otlp.Grpc.OtlpGrpcMetricsService", `Received ${4 + Math.floor(next() * 30)} metrics from shop-api`);

// ───────────── scratchpad: an old shell session ─────────────

const scratchStart: Gen = (t) =>
  ["root@4b1c9e70a2f3:/# apt-get update -qq", "root@4b1c9e70a2f3:/# apt-get install -y -qq curl jq postgresql-client", "Setting up curl (8.5.0-2ubuntu10.6) ...", "Setting up jq (1.7.1-3build1) ...", "root@4b1c9e70a2f3:/# curl -s http://host.docker.internal:3000/health | jq .", "{", '  "status": "ok"', "}", "root@4b1c9e70a2f3:/# exit", "exit"].map((text, i) => ({ stream: "stdout" as const, timestamp: iso(t + i * 4000), text }));

// ───────────── Sources ─────────────

interface Source {
  start: Gen;
  live: Gen | null;
  /** Average milliseconds between live writes. */
  every: number;
  startedAgo: number;
}

const SOURCES: Record<string, Source> = {
  "shop-api-1": { start: apiStart, live: api, every: 1_300, startedAgo: 3 * HOUR + 7 * MIN },
  "shop-worker-1": { start: workerStart, live: worker, every: 2_000, startedAgo: 3 * HOUR + 6 * MIN },
  "shop-web-1": { start: webStart, live: web, every: 1_100, startedAgo: 3 * HOUR + 6 * MIN },
  "shop-db-1": { start: dbStart, live: db, every: 6_000, startedAgo: 3 * HOUR + 8 * MIN },
  "shop-cache-1": { start: cacheStart, live: cache, every: 9_000, startedAgo: 3 * HOUR + 8 * MIN },
  "aspire-dashboard": { start: dashboardStart, live: dashboard, every: 3_500, startedAgo: 52 * HOUR },
  scratchpad: { start: scratchStart, live: null, every: 0, startedAgo: 5 * 24 * HOUR },
};

export function logSource(id: string) {
  const def = defOf(id);
  const source = def ? SOURCES[def.name] : undefined;
  if (!def || !source) return null;
  const next = rng(`logs:${def.name}`);
  const history = (tail: number): LogLine[] => {
    const now = Date.now();
    const lines = source.start(now - source.startedAgo * 1000, next);
    if (source.live) {
      // A steady stretch of recent output, ending now.
      const recent: LogLine[] = [];
      let t = now - Math.min(source.startedAgo * 1000 - MIN * 1000, 140 * source.every);
      while (t < now - 200) {
        recent.push(...source.live(t, next));
        t += source.every * (0.4 + next() * 1.2);
      }
      lines.push(...recent);
    }
    return tail > 0 ? lines.slice(-tail) : [];
  };
  const live = source.live ? () => source.live!(Date.now(), next) : null;
  return { history, live, every: source.every };
}
