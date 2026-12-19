/** Container and volume filesystems, and what their files contain. */
import type { FileEntry } from "../../src/lib/api";
import { modeString } from "../../src/lib/layers";
import { findImage, mergedFs } from "./images";
import { SHOP_COMPOSE, allDefs, defOf } from "./world";
import { DAY, HOUR, MIN, ago, encode, hex, rng } from "./util";

interface Node {
  kind: "file" | "dir" | "symlink";
  size: number;
  mode: number;
  mtime: number;
  link?: string;
}

type Fs = Map<string, Node>;

function add(fs: Fs, path: string, node: Partial<Node> & { kind?: Node["kind"] }) {
  const parts = path.split("/").filter(Boolean);
  for (let i = 1; i < parts.length; i++) {
    const p = `/${parts.slice(0, i).join("/")}`;
    if (!fs.has(p)) fs.set(p, { kind: "dir", size: 0, mode: 0o755, mtime: node.mtime ?? ago(HOUR) });
  }
  fs.set(path, { kind: node.kind ?? "file", size: node.size ?? 0, mode: node.mode ?? (node.kind === "dir" ? 0o755 : 0o644), mtime: node.mtime ?? ago(HOUR), link: node.link });
}

const KINDS = ["file", "dir", "symlink"] as const;

const containerCache = new Map<string, Fs>();

export function containerFs(id: string): Fs {
  const def = defOf(id);
  const key = def?.name ?? id;
  const cached = containerCache.get(key);
  if (cached) return cached;
  const fs: Fs = new Map();
  const image = findImage(def?.image);
  if (image) for (const [path, e] of mergedFs(image)) fs.set(path, { kind: KINDS[e.kind] ?? "file", size: e.size, mode: e.mode, mtime: e.mtime, link: e.link || undefined });
  const started = ago(def ? 3 * HOUR : DAY);
  for (const p of ["/proc", "/sys", "/dev", "/run", "/tmp"]) add(fs, p, { kind: "dir", mtime: started, mode: p === "/tmp" ? 0o1777 : 0o755 });
  add(fs, "/etc/hostname", { size: 13, mtime: started });
  add(fs, "/etc/hosts", { size: 174, mtime: started });
  add(fs, "/etc/resolv.conf", { size: 69, mtime: started });
  add(fs, "/.dockerenv", { size: 0, mtime: started });
  for (const p of ["null", "zero", "random", "urandom", "tty"]) add(fs, `/dev/${p}`, { size: 0, mode: 0o666, mtime: started });
  add(fs, "/dev/pts", { kind: "dir", mtime: started });
  add(fs, "/dev/shm", { kind: "dir", mode: 0o1777, mtime: started });
  for (const p of ["cpuinfo", "meminfo", "uptime", "version", "loadavg", "mounts"]) add(fs, `/proc/${p}`, { size: 0, mode: 0o444, mtime: started });
  add(fs, "/proc/1", { kind: "dir", mtime: started });

  switch (def?.service ?? def?.name) {
    case "api": {
      const next = rng("api-ts");
      for (const s of ["server.ts", "app.ts", "config.ts", "db.ts", "cache.ts", "routes/products.ts", "routes/cart.ts", "routes/checkout.ts", "routes/orders.ts", "routes/health.ts", "middleware/auth.ts", "middleware/errors.ts", "middleware/logging.ts", "lib/money.ts", "lib/pagination.ts"])
        add(fs, `/app/src/${s}`, { size: Math.round(1_200 + 6_000 * next()), mtime: ago(MIN * (2 + Math.round(40 * next()))) });
      add(fs, "/app/.env.example", { size: 212, mtime: ago(6 * DAY) });
      add(fs, "/app/README.md", { size: 2_410, mtime: ago(6 * DAY) });
      add(fs, "/app/tsconfig.json", { size: 488, mtime: ago(6 * DAY) });
      add(fs, "/tmp/v8-compile-cache-1000", { kind: "dir", mtime: started });
      break;
    }
    case "web":
      add(fs, "/usr/share/nginx/html/index.html", { size: 3_812, mtime: ago(25 * MIN) });
      add(fs, "/usr/share/nginx/html/favicon.svg", { size: 1_204, mtime: ago(6 * DAY) });
      add(fs, "/usr/share/nginx/html/robots.txt", { size: 68, mtime: ago(6 * DAY) });
      for (const [p, s] of [["assets/app-4f1c2b.js", 148_211], ["assets/app-9e02aa.css", 21_430], ["assets/logo.svg", 3_118], ["assets/hero.webp", 184_220], ["assets/products/espresso.webp", 41_870], ["assets/products/grinder.webp", 52_004], ["assets/products/kettle.webp", 38_331]] as const)
        add(fs, `/usr/share/nginx/html/${p}`, { size: s, mtime: ago(25 * MIN) });
      add(fs, "/etc/nginx/conf.d/default.conf", { size: 1_381, mtime: ago(6 * DAY) });
      add(fs, "/var/cache/nginx/client_temp", { kind: "dir", mtime: started });
      add(fs, "/var/cache/nginx/proxy_temp", { kind: "dir", mtime: started });
      add(fs, "/run/nginx.pid", { size: 2, mtime: started });
      break;
    case "db":
      for (const [path, node] of volumeFs("shop_pgdata")) fs.set(`/var/lib/postgresql/data${path === "/" ? "" : path}`, node);
      add(fs, "/run/postgresql/.s.PGSQL.5432.lock", { size: 64, mtime: started, mode: 0o600 });
      break;
    case "cache":
      for (const [path, node] of volumeFs("shop_redis-data")) fs.set(`/data${path === "/" ? "" : path}`, node);
      break;
    case "worker":
      add(fs, "/srv/worker/worker/__pycache__", { kind: "dir", mtime: started });
      add(fs, "/home/worker/.cache", { kind: "dir", mtime: started });
      break;
  }
  containerCache.set(key, fs);
  return fs;
}

const volumeCache = new Map<string, Fs>();

export function volumeFs(name: string): Fs {
  const cached = volumeCache.get(name);
  if (cached) return cached;
  const fs: Fs = new Map();
  const t = ago(6 * DAY);
  const next = rng(`vol:${name}`);
  switch (name) {
    case "shop_pgdata":
      add(fs, "/PG_VERSION", { size: 3, mtime: t, mode: 0o600 });
      for (const f of ["postgresql.conf", "postgresql.auto.conf", "pg_hba.conf", "pg_ident.conf", "postmaster.opts", "postmaster.pid"]) add(fs, `/${f}`, { size: f === "postgresql.conf" ? 30_712 : f === "pg_hba.conf" ? 5_743 : 88 + Math.round(next() * 1_500), mtime: f.startsWith("postmaster") ? ago(3 * HOUR) : t, mode: 0o600 });
      for (const oid of ["1", "4", "5", "16384"]) for (let i = 0; i < (oid === "16384" ? 28 : 9); i++) add(fs, `/base/${oid}/${16_384 + i * 7 + Number(oid)}`, { size: Math.round(8_192 * (1 + Math.floor(next() * 240))), mtime: ago(next() * 3 * HOUR), mode: 0o600 });
      for (let i = 0; i < 12; i++) add(fs, `/global/${1_213 + i * 47}`, { size: 8_192 * (1 + Math.floor(next() * 6)), mtime: t, mode: 0o600 });
      add(fs, "/global/pg_control", { size: 8_192, mtime: ago(4 * MIN), mode: 0o600 });
      add(fs, "/global/pg_filenode.map", { size: 524, mtime: t, mode: 0o600 });
      for (let i = 0; i < 3; i++) add(fs, `/pg_wal/00000001000000000000000${i + 4}`, { size: 16_777_216, mtime: ago((3 - i) * 40 * MIN), mode: 0o600 });
      add(fs, "/pg_wal/archive_status", { kind: "dir", mtime: t, mode: 0o700 });
      for (const d of ["pg_commit_ts", "pg_dynshmem", "pg_logical", "pg_multixact", "pg_notify", "pg_replslot", "pg_serial", "pg_snapshots", "pg_stat", "pg_stat_tmp", "pg_subtrans", "pg_tblspc", "pg_twophase", "pg_xact"]) add(fs, `/${d}`, { kind: "dir", mtime: t, mode: 0o700 });
      add(fs, "/pg_xact/0000", { size: 8_192, mtime: ago(MIN), mode: 0o600 });
      add(fs, "/pg_logical/replorigin_checkpoint", { size: 8, mtime: ago(4 * MIN), mode: 0o600 });
      break;
    case "shop_redis-data":
      add(fs, "/dump.rdb", { size: 1_208_331, mtime: ago(12 * MIN) });
      add(fs, "/appendonlydir/appendonly.aof.1.base.rdb", { size: 1_190_102, mtime: ago(3 * HOUR) });
      add(fs, "/appendonlydir/appendonly.aof.1.incr.aof", { size: 81_544, mtime: ago(8) });
      add(fs, "/appendonlydir/appendonly.aof.manifest", { size: 88, mtime: ago(3 * HOUR) });
      break;
    case "aspire-dashboard-keys":
      for (let i = 0; i < 3; i++) add(fs, `/key-${hex(`key${i}`, 8)}-${hex(`k${i}`, 4)}-${hex(`e${i}`, 4)}-${hex(`y${i}`, 4)}-${hex(`s${i}`, 12)}.xml`, { size: 1_168, mtime: ago((9 - i * 3) * DAY) });
      break;
    case "scratch-home":
      add(fs, "/.bashrc", { size: 3_106, mtime: ago(5 * DAY) });
      add(fs, "/.profile", { size: 161, mtime: ago(5 * DAY) });
      add(fs, "/.bash_history", { size: 1_842, mtime: ago(5 * DAY), mode: 0o600 });
      add(fs, "/notes/todo.md", { size: 612, mtime: ago(5 * DAY) });
      add(fs, "/notes/curl-tests.sh", { size: 1_204, mtime: ago(5 * DAY), mode: 0o755 });
      add(fs, "/downloads/openapi.json", { size: 48_220, mtime: ago(5 * DAY) });
      add(fs, "/downloads/seed-products.csv", { size: 1_871_004, mtime: ago(5 * DAY) });
      break;
    default:
      for (let i = 0; i < 6; i++) add(fs, `/cache-${hex(`${name}${i}`, 8)}.bin`, { size: Math.round(next() * 9_000_000), mtime: ago(21 * DAY) });
  }
  fs.set("/", { kind: "dir", size: 0, mode: 0o755, mtime: t });
  volumeCache.set(name, fs);
  return fs;
}

export function listDir(fs: Fs, path: string): FileEntry[] | null {
  const dir = path.replace(/\/+$/, "") || "/";
  const prefix = dir === "/" ? "/" : `${dir}/`;
  if (dir !== "/" && fs.get(dir)?.kind !== "dir") return null;
  const out: FileEntry[] = [];
  for (const [p, n] of fs) {
    if (!p.startsWith(prefix) || p === prefix) continue;
    const name = p.slice(prefix.length);
    if (!name || name.includes("/")) continue;
    const isDir = n.kind === "dir";
    const hasKids = isDir && [...fs.keys()].some((k) => k.startsWith(`${p}/`));
    out.push({
      name,
      kind: isDir ? "directory" : n.kind === "symlink" ? "link" : "file",
      isDir,
      contents: isDir ? (p === "/proc" || p === "/sys" ? "some" : hasKids ? "some" : "empty") : "some",
      size: n.size,
      modified: n.mtime,
      mode: modeString(isDir ? 1 : n.kind === "symlink" ? 2 : 0, n.mode),
    });
  }
  return out;
}

export const findDef = defOf;
export const anyDefs = allDefs;

// ───────────── Contents ─────────────

const MIT = `MIT License

Copyright (c) Contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
`;

const KNOWN: Record<string, string> = {
  "/app/package.json": `{
  "name": "shop-api",
  "version": "2.4.0",
  "private": true,
  "type": "module",
  "main": "dist/server.js",
  "scripts": {
    "build": "tsc -p tsconfig.json",
    "dev": "tsx watch src/server.ts",
    "start": "node dist/server.js",
    "test": "vitest run"
  },
  "dependencies": {
    "cors": "^2.8.5",
    "dotenv": "^17.2.3",
    "express": "^5.1.0",
    "helmet": "^8.1.0",
    "ioredis": "^5.8.2",
    "jsonwebtoken": "^9.0.2",
    "pg": "^8.16.3",
    "pino": "^10.1.0",
    "pino-http": "^11.0.0",
    "uuid": "^13.0.0",
    "zod": "^4.1.12"
  },
  "devDependencies": {
    "@types/express": "^5.0.5",
    "@types/node": "^22.19.1",
    "tsx": "^4.20.6",
    "typescript": "^5.9.3",
    "vitest": "^4.0.10"
  },
  "engines": {
    "node": ">=22"
  }
}
`,
  "/app/src/server.ts": `import { createServer } from "node:http";
import { app } from "./app.js";
import { config } from "./config.js";
import { db } from "./db.js";
import { cache } from "./cache.js";
import { logger } from "./middleware/logging.js";

const server = createServer(app);

async function main() {
  await db.connect();
  await cache.ping();
  server.listen(config.port, () => {
    logger.info({ port: config.port, env: config.env }, "shop-api listening");
  });
}

for (const signal of ["SIGINT", "SIGTERM"] as const) {
  process.on(signal, async () => {
    logger.info({ signal }, "shutting down");
    server.close();
    await Promise.allSettled([db.end(), cache.quit()]);
    process.exit(0);
  });
}

main().catch((err) => {
  logger.fatal({ err }, "failed to start");
  process.exit(1);
});
`,
  "/app/dist/server.js": `import { createServer } from "node:http";
import { app } from "./app.js";
import { config } from "./config.js";
import { db } from "./db.js";
import { cache } from "./cache.js";
import { logger } from "./middleware/logging.js";
const server = createServer(app);
async function main() {
    await db.connect();
    await cache.ping();
    server.listen(config.port, () => {
        logger.info({ port: config.port, env: config.env }, "shop-api listening");
    });
}
for (const signal of ["SIGINT", "SIGTERM"]) {
    process.on(signal, async () => {
        logger.info({ signal }, "shutting down");
        server.close();
        await Promise.allSettled([db.end(), cache.quit()]);
        process.exit(0);
    });
}
main().catch((err) => {
    logger.fatal({ err }, "failed to start");
    process.exit(1);
});
//${"#"} sourceMappingURL=server.js.map
`,
  "/app/src/routes/products.ts": `import { Router } from "express";
import { z } from "zod";
import { db } from "../db.js";
import { cache } from "../cache.js";
import { paginate } from "../lib/pagination.js";

export const products = Router();

const Query = z.object({
  q: z.string().trim().optional(),
  category: z.string().optional(),
  page: z.coerce.number().int().min(1).default(1),
});

products.get("/", async (req, res) => {
  const { q, category, page } = Query.parse(req.query);
  const key = \`products:\${q ?? ""}:\${category ?? ""}:\${page}\`;
  const hit = await cache.get(key);
  if (hit) return res.type("json").send(hit);

  const { rows } = await db.query(
    "select id, name, price_cents, stock from products where ($1::text is null or name ilike '%' || $1 || '%') and ($2::text is null or category = $2) order by name",
    [q ?? null, category ?? null],
  );
  const body = JSON.stringify(paginate(rows, page));
  await cache.set(key, body, "EX", 30);
  res.type("json").send(body);
});

products.get("/:id", async (req, res) => {
  const { rows } = await db.query("select * from products where id = $1", [req.params.id]);
  if (!rows.length) return res.status(404).json({ error: "not_found" });
  res.json(rows[0]);
});
`,
  "/etc/nginx/nginx.conf": `user  nginx;
worker_processes  auto;

error_log  /var/log/nginx/error.log notice;
pid        /run/nginx.pid;

events {
    worker_connections  1024;
}

http {
    include       /etc/nginx/mime.types;
    default_type  application/octet-stream;

    log_format  main  '$remote_addr - $remote_user [$time_local] "$request" '
                      '$status $body_bytes_sent "$http_referer" '
                      '"$http_user_agent" "$http_x_forwarded_for"';

    access_log  /var/log/nginx/access.log  main;

    sendfile        on;
    keepalive_timeout  65;
    gzip  on;

    include /etc/nginx/conf.d/*.conf;
}
`,
  "/etc/nginx/conf.d/default.conf": `upstream api {
    server api:3000;
    keepalive 16;
}

server {
    listen       80;
    listen  [::]:80;
    server_name  localhost;

    root   /usr/share/nginx/html;
    index  index.html;

    location /api/ {
        proxy_pass         http://api/;
        proxy_http_version 1.1;
        proxy_set_header   Connection "";
        proxy_set_header   Host $host;
        proxy_set_header   X-Request-Id $request_id;
        proxy_set_header   X-Forwarded-For $proxy_add_x_forwarded_for;
    }

    location /assets/ {
        expires 30d;
        add_header Cache-Control "public, immutable";
    }

    location / {
        try_files $uri $uri/ /index.html;
    }

    error_page   500 502 503 504  /50x.html;
}
`,
  "/usr/share/nginx/html/index.html": `<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1" />
    <title>Contoso Coffee · Shop</title>
    <link rel="icon" href="/favicon.svg" />
    <link rel="stylesheet" href="/assets/app-9e02aa.css" />
    <script type="module" src="/assets/app-4f1c2b.js"></script>
  </head>
  <body>
    <header class="site-header">
      <img src="/assets/logo.svg" alt="Contoso Coffee" width="140" height="32" />
      <nav><a href="/">Shop</a> <a href="/cart">Cart</a></nav>
    </header>
    <main id="app"></main>
  </body>
</html>
`,
  "/etc/os-release": `NAME="Alpine Linux"
ID=alpine
VERSION_ID=3.22.2
PRETTY_NAME="Alpine Linux v3.22"
HOME_URL="https://alpinelinux.org/"
BUG_REPORT_URL="https://gitlab.alpinelinux.org/alpine/aports/-/issues"
`,
  "/etc/hosts": `127.0.0.1\tlocalhost
::1\tlocalhost ip6-localhost ip6-loopback
fe00::\tip6-localnet
ff00::\tip6-mcastprefix
ff02::1\tip6-allnodes
ff02::2\tip6-allrouters
172.21.0.5\t2f6a9c1d04b8
`,
  "/etc/resolv.conf": `nameserver 127.0.0.11
search .
options edns0 trust-ad ndots:0
`,
  "/srv/worker/requirements.txt": `httpx==0.28.1
psycopg[binary,pool]==3.2.12
pydantic==2.12.4
redis==7.0.1
structlog==25.5.0
tenacity==9.1.2
`,
  "/srv/worker/worker/__main__.py": `import asyncio
import signal

import structlog

from .queue import Queue
from .jobs import orders, emails, inventory, reports
from .settings import settings

log = structlog.get_logger("worker")


async def main() -> None:
    queue = await Queue.connect(settings.redis_url)
    handlers = {
        "orders.fulfil": orders.fulfil,
        "emails.send": emails.send,
        "inventory.sync": inventory.sync,
        "reports.daily": reports.daily,
    }
    stop = asyncio.Event()
    asyncio.get_running_loop().add_signal_handler(signal.SIGTERM, stop.set)
    log.info("worker started", concurrency=settings.concurrency, queues=list(handlers))
    async with asyncio.TaskGroup() as tg:
        for n in range(settings.concurrency):
            tg.create_task(queue.consume(handlers, stop, slot=n))


if __name__ == "__main__":
    asyncio.run(main())
`,
  "/srv/worker/worker/jobs/orders.py": `from decimal import Decimal

import structlog

from ..db import pool

log = structlog.get_logger(__name__)


async def fulfil(job: dict) -> None:
    order_id = job["order_id"]
    async with pool.connection() as conn:
        order = await conn.execute("select id, total_cents, status from orders where id = %s for update", (order_id,))
        row = await order.fetchone()
        if row is None:
            log.warning("order vanished", order_id=order_id)
            return
        await conn.execute("update orders set status = 'fulfilled' where id = %s", (order_id,))
    log.info("order fulfilled", order_id=order_id, total=str(Decimal(row[1]) / 100))
`,
  "/usr/local/bin/docker-entrypoint.sh": `#!/bin/sh
set -e

# Run command with node if the first argument contains a "-" or is not a system command.
if [ "\${1#-}" != "\${1}" ] || [ -z "$(command -v "\${1}")" ] || { [ -f "\${1}" ] && ! [ -x "\${1}" ]; }; then
  set -- node "$@"
fi

exec "$@"
`,
  "/PG_VERSION": "17\n",
  "/var/lib/postgresql/data/PG_VERSION": "17\n",
  "/notes/todo.md": `# Scratchpad

- [x] Check the seed data imports cleanly
- [x] Try the checkout flow against the staging API
- [ ] Reproduce the slow /products?q= query with EXPLAIN ANALYZE
- [ ] Ask about rotating the JWT secret before launch
`,
  "/app/dist/routes/health.js": `import { Router } from "express";
import { db } from "../db.js";
import { cache } from "../cache.js";
export const health = Router();
health.get("/", async (_req, res) => {
    const [pg, redis] = await Promise.allSettled([db.query("select 1"), cache.ping()]);
    const ok = pg.status === "fulfilled" && redis.status === "fulfilled";
    res.status(ok ? 200 : 503).json({ status: ok ? "ok" : "degraded", db: pg.status, cache: redis.status });
});
//${"#"} sourceMappingURL=health.js.map
`,
};
KNOWN["/app/compose.yaml"] = SHOP_COMPOSE;

function generic(path: string): string {
  const name = path.split("/").pop() ?? "";
  const ext = name.includes(".") ? name.split(".").pop()!.toLowerCase() : "";
  if (name === "LICENSE" || name === "LICENSE.txt") return MIT;
  if (name === "README.md") return `# ${path.split("/").slice(-2, -1)[0]}\n\nA dependency installed into this image.\n\n## Install\n\n\`\`\`sh\nnpm install ${path.split("/").slice(-2, -1)[0]}\n\`\`\`\n\n## Usage\n\nSee the project's documentation for the full API.\n`;
  switch (ext) {
    case "js":
    case "cjs":
    case "mjs":
      return `'use strict'\n\n/**\n * ${name}\n */\nconst { inherits } = require('node:util')\n\nfunction create (options = {}) {\n  const opts = Object.assign({ strict: true }, options)\n  return function handle (input) {\n    if (opts.strict && input == null) throw new TypeError('input is required')\n    return String(input).trim()\n  }\n}\n\nmodule.exports = create\nmodule.exports.create = create\n`;
    case "ts":
      return `import type { Request, Response, NextFunction } from "express";\n\nexport function handler(req: Request, res: Response, next: NextFunction) {\n  try {\n    res.json({ ok: true, path: req.path });\n  } catch (err) {\n    next(err);\n  }\n}\n`;
    case "py":
      return `"""${name}"""\nfrom __future__ import annotations\n\nimport structlog\n\nlog = structlog.get_logger(__name__)\n\n\nasync def run(job: dict) -> None:\n    log.info("job started", job_id=job.get("id"))\n`;
    case "json":
      return `{\n  "name": "${path.split("/").slice(-2, -1)[0]}",\n  "version": "1.4.2",\n  "license": "MIT",\n  "main": "lib/index.js"\n}\n`;
    case "md":
      return `# ${name.replace(/\.md$/, "")}\n\nDocumentation installed with this package.\n`;
    case "conf":
    case "cnf":
      return `# ${name}\n# See the documentation for every option.\n\nlisten_addresses = '*'\nmax_connections = 100\nshared_buffers = 128MB\n`;
    case "sh":
    case "envsh":
      return `#!/bin/sh\n# ${name}\nset -eu\n\nentrypoint_log() {\n    if [ -z "\${NGINX_ENTRYPOINT_QUIET_LOGS:-}" ]; then\n        echo "$@"\n    fi\n}\n\nentrypoint_log "$0: done"\n`;
    case "xml":
      return `<?xml version="1.0" encoding="utf-8"?>\n<key id="${hex(path, 8)}" version="1">\n  <creationDate>2026-12-09T14:02:11Z</creationDate>\n  <activationDate>2026-12-09T14:02:11Z</activationDate>\n  <expirationDate>2027-03-09T14:02:11Z</expirationDate>\n</key>\n`;
    case "csv":
      return `sku,name,price_cents,stock\nESP-001,Espresso Roast 1kg,2400,182\nGRD-010,Burr Grinder,14900,23\nKTL-200,Gooseneck Kettle,6900,57\n`;
    case "txt":
      return `${name}\n`;
    case "html":
      return `<!doctype html>\n<html><head><title>${name}</title></head><body><h1>${name}</h1></body></html>\n`;
    default:
      return "";
  }
}

const TEXT_EXT = /\.(js|cjs|mjs|ts|py|json|md|conf|cnf|sh|envsh|xml|csv|txt|html|yaml|yml|map|sql|pub|crt|list|d\.ts)$/i;

/** A file's bytes: known text, plausible text by type, or a binary header for anything else. */
export function fileBytes(path: string, size: number, limit: number): ArrayBuffer {
  const known = KNOWN[path] ?? KNOWN[path.replace(/^\/var\/lib\/postgresql\/data/, "")];
  if (known !== undefined) return encode(known.slice(0, limit));
  const text = generic(path);
  if (text || TEXT_EXT.test(path) || /\/etc\//.test(path)) return encode((text || `# ${path}\n`).slice(0, limit));
  const n = Math.min(limit, Math.max(64, Math.min(size, 4096)));
  const bytes = new Uint8Array(n);
  const next = rng(path);
  for (let i = 0; i < n; i++) bytes[i] = Math.floor(next() * 256);
  bytes.set([0x7f, 0x45, 0x4c, 0x46, 2, 1, 1, 0], 0);
  return bytes.buffer;
}
